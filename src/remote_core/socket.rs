/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::BTreeSet;
use std::ffi::CString;
use std::fs;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{chown, FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;

use crate::file_handler;
pub use crate::file_handler::DATA_DIR_MODE;

pub const SOCKET_FILE_MODE: u32 = 0o600;
pub const MCP_SOCKET_FILE_MODE: u32 = 0o660;

pub fn prepare_socket_path(socket_path: &Path) -> io::Result<()> {
    if let Some(parent_dir) = socket_path.parent() {
        fs::create_dir_all(parent_dir)?;
        verify_dir_owned_by_us(parent_dir)?;
        fs::set_permissions(parent_dir, fs::Permissions::from_mode(DATA_DIR_MODE))?;
    }

    remove_stale_socket(socket_path)?;
    Ok(())
}

/// Binds a Unix listener so the socket is created with `file_mode` (no bind-then-chmod race).
/// `SOCKET_FILE_MODE` is owner-only, `MCP_SOCKET_FILE_MODE` is group-writable after `chown` to `socket_group`.
pub fn bind_listener(socket_path: &Path, file_mode: u32) -> io::Result<UnixListener> {
    // Tighten umask only for bind (avoid a world-open socket before chmod). Restores the process
    // umask afterward (normally `utils::restrict_file_creation_umask`, 0007).
    let old_umask = unsafe { libc::umask(!file_mode as libc::mode_t & 0o777) };
    let bind_result = UnixListener::bind(socket_path);
    unsafe { libc::umask(old_umask) };

    let listener = bind_result?;
    // Exact mode (0600 / 0660) regardless of how the platform applies umask to sockets.
    fs::set_permissions(socket_path, fs::Permissions::from_mode(file_mode))?;
    Ok(listener)
}

pub fn bind_core(socket_path: &Path) -> io::Result<UnixListener> {
    prepare_socket_path(socket_path)?;
    bind_listener(socket_path, SOCKET_FILE_MODE)
}

/// Binds the MCP socket and hands its directory and the socket to `socket_group`.
/// The directory stays `DATA_DIR_MODE`, so members can traverse to the socket but not list the directory.
pub fn bind_mcp(socket_path: &Path, group_name: &str) -> io::Result<UnixListener> {
    let gid = validate_socket_group(group_name)?;
    prepare_socket_path(socket_path)?;
    let listener = bind_listener(socket_path, MCP_SOCKET_FILE_MODE)?;

    if let Some(parent_dir) = socket_path.parent() {
        chown(parent_dir, None, Some(gid))?;
    }
    chown(socket_path, None, Some(gid))?;
    Ok(listener)
}

/// Validates MCP `socket_group` and returns its GID. The group must not be the core user's primary group:
/// the data dir is group-owned by `socket_group`, and its files (e.g. secrets) are created with group
/// permissions for the primary group, so the two must differ for the MCP account to be kept out.
pub fn validate_socket_group(group_name: &str) -> io::Result<u32> {
    let group = lookup_group(group_name)?;
    if group.gid == unsafe { libc::getegid() } {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "MCP socket_group '{}' is the core user's primary group; use a dedicated group",
                group_name
            ),
        ));
    }
    Ok(group.gid)
}

struct GroupInfo {
    gid: u32,
}

/// Accepts a group name or a numeric GID (containers often lack a matching `/etc/group` entry).
fn lookup_group(group_name: &str) -> io::Result<GroupInfo> {
    if let Ok(gid) = group_name.parse::<u32>() {
        return Ok(GroupInfo { gid });
    }
    let c_name = CString::new(group_name).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "socket_group contains NUL"))?;
    let group = unsafe { libc::getgrnam(c_name.as_ptr()) };
    if group.is_null() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("MCP socket_group '{}' not found", group_name),
        ));
    }
    Ok(GroupInfo { gid: unsafe { (*group).gr_gid } })
}

/// Kernel-attested Unix peer, plus best-effort process name and SSH client IP.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PeerIdentity {
    pub uid: Option<u32>,
    pub pid: Option<i32>,
    pub peer: Option<String>,
    pub ssh_client: Option<String>,
}

impl PeerIdentity {
    pub fn log_suffix(&self) -> String {
        let mut parts = Vec::new();
        if let Some(uid) = self.uid {
            parts.push(format!("uid={uid}"));
        }
        if let Some(pid) = self.pid {
            parts.push(format!("pid={pid}"));
        }
        if let Some(peer) = &self.peer {
            parts.push(format!("peer={peer}"));
        }
        if let Some(ssh_client) = &self.ssh_client {
            parts.push(format!("ssh_client={ssh_client}"));
        }
        parts.join(" ")
    }
}

/// Reads Linux `SO_PEERCRED` and, when the peer is `sshd`, the SSH client IP from that process.
pub fn read_peer_identity(stream: &UnixStream) -> PeerIdentity {
    #[cfg(target_os = "linux")]
    {
        let Ok(cred) = peer_credentials(stream) else {
            return PeerIdentity::default();
        };
        // pid 0 means the peer is outside this PID namespace, so /proc lookups cannot work.
        let pid = (cred.pid > 0).then_some(cred.pid);
        let peer = pid.and_then(read_proc_comm);
        let ssh_client = match (pid, peer.as_deref()) {
            (Some(pid), Some("sshd" | "sshd-session")) => read_ssh_client_ip(pid),
            _ => None,
        };
        PeerIdentity {
            uid: Some(cred.uid),
            pid,
            peer,
            ssh_client,
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = stream;
        PeerIdentity::default()
    }
}

/// Rejects peers whose kernel-attested UID differs from this process (Linux `SO_PEERCRED`).
#[cfg(target_os = "linux")]
pub fn verify_peer_uid(stream: &UnixStream) -> io::Result<()> {
    let cred = peer_credentials(stream)?;
    let our_uid = file_handler::effective_uid()?;
    if cred.uid != our_uid {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("peer uid {} does not match effective uid {}", cred.uid, our_uid),
        ));
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub fn verify_peer_uid(_stream: &UnixStream) -> io::Result<()> {
    Ok(())
}

#[cfg(target_os = "linux")]
fn peer_credentials(stream: &UnixStream) -> io::Result<libc::ucred> {
    let mut cred = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut length = std::mem::size_of_val(&cred) as libc::socklen_t;
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            &mut cred as *mut _ as *mut libc::c_void,
            &mut length,
        )
    };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(cred)
}

#[cfg(target_os = "linux")]
fn read_proc_comm(pid: libc::pid_t) -> Option<String> {
    let comm = fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    let comm = comm.trim();
    if comm.is_empty()
        || comm.len() > 16
        || !comm.chars().all(|character| character.is_ascii_alphanumeric() || character == '-' || character == '_')
    {
        return None;
    }
    Some(comm.to_string())
}

/// Remote IP of established TCP sockets owned by a same-UID `sshd` process.
#[cfg(target_os = "linux")]
fn read_ssh_client_ip(pid: libc::pid_t) -> Option<String> {
    let inodes = socket_inodes_for_pid(pid)?;
    if inodes.is_empty() {
        return None;
    }

    let mut addresses = BTreeSet::new();
    collect_tcp_remote_ips(pid, "tcp", &inodes, &mut addresses);
    collect_tcp_remote_ips(pid, "tcp6", &inodes, &mut addresses);
    if addresses.is_empty() {
        None
    }
    else {
        Some(addresses.into_iter().map(|address| address.to_string()).collect::<Vec<_>>().join(","))
    }
}

#[cfg(target_os = "linux")]
fn socket_inodes_for_pid(pid: libc::pid_t) -> Option<BTreeSet<u64>> {
    let mut inodes = BTreeSet::new();
    for entry in fs::read_dir(format!("/proc/{pid}/fd")).ok()? {
        let Ok(entry) = entry else {
            continue;
        };
        let Ok(target) = fs::read_link(entry.path()) else {
            continue;
        };
        let Some(inode) = target.to_str().and_then(|path| path.strip_prefix("socket:[")).and_then(|path| path.strip_suffix(']'))
        else {
            continue;
        };
        if let Ok(inode) = inode.parse::<u64>() {
            inodes.insert(inode);
        }
    }
    Some(inodes)
}

#[cfg(target_os = "linux")]
fn collect_tcp_remote_ips(pid: libc::pid_t, table: &str, inodes: &BTreeSet<u64>, addresses: &mut BTreeSet<IpAddr>) {
    let Ok(contents) = fs::read_to_string(format!("/proc/{pid}/net/{table}")) else {
        return;
    };
    for line in contents.lines().skip(1) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 10 || fields[3] != "01" {
            continue;
        }
        let Ok(inode) = fields[9].parse::<u64>() else {
            continue;
        };
        if !inodes.contains(&inode) {
            continue;
        }
        if let Some(address) = parse_proc_net_ip(fields[2]) {
            if !address.is_unspecified() {
                addresses.insert(address);
            }
        }
    }
}

/// `/proc/net/tcp` stores IPv4/IPv6 as host-endian hex, then `:port`.
#[cfg(target_os = "linux")]
fn parse_proc_net_ip(address_port: &str) -> Option<IpAddr> {
    let (hex_ip, _port) = address_port.split_once(':')?;
    match hex_ip.len() {
        8 => {
            let raw = u32::from_str_radix(hex_ip, 16).ok()?;
            Some(IpAddr::V4(Ipv4Addr::from(raw.to_ne_bytes())))
        }
        32 => {
            let mut octets = [0u8; 16];
            for (word_index, chunk) in hex_ip.as_bytes().chunks(8).enumerate() {
                let word = std::str::from_utf8(chunk).ok()?;
                let raw = u32::from_str_radix(word, 16).ok()?;
                octets[word_index * 4..word_index * 4 + 4].copy_from_slice(&raw.to_ne_bytes());
            }
            Some(IpAddr::V6(Ipv6Addr::from(octets)))
        }
        _ => None,
    }
}

pub fn remove_stale_socket(socket_path: &Path) -> io::Result<()> {
    let metadata = match fs::symlink_metadata(socket_path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };

    if !metadata.file_type().is_socket() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("refusing to remove stale path {}: not a unix socket", socket_path.display(),),
        ));
    }

    let our_uid = file_handler::effective_uid()?;
    if metadata.uid() != our_uid {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "refusing to remove stale socket {}: owned by uid {}, expected {}",
                socket_path.display(),
                metadata.uid(),
                our_uid,
            ),
        ));
    }

    fs::remove_file(socket_path)
}

fn verify_dir_owned_by_us(path: &Path) -> io::Result<()> {
    let metadata = fs::metadata(path)?;
    if !metadata.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not a directory", path.display()),
        ));
    }

    let our_uid = file_handler::effective_uid()?;
    if metadata.uid() != our_uid {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "socket directory {} owned by uid {}, expected {}",
                path.display(),
                metadata.uid(),
                our_uid,
            ),
        ));
    }

    Ok(())
}
