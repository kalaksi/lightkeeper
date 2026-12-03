/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::ffi::CString;
use std::fs;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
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
        chown_gid(parent_dir, gid)?;
    }
    chown_gid(socket_path, gid)?;
    Ok(listener)
}

/// Validates MCP `socket_group` and returns its GID. The group must not be the core user's primary group:
/// the data dir is group-owned by `socket_group`, and its files (e.g. secrets) are created with group
/// permissions for the primary group, so the two must differ for the MCP account to be kept out.
pub fn validate_socket_group(group_name: &str) -> io::Result<u32> {
    let group = lookup_group(group_name)?;
    let our_uid = file_handler::effective_uid()?;
    let primary_gid = primary_gid(our_uid)?;
    if group.gid == primary_gid {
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

fn primary_gid(uid: u32) -> io::Result<u32> {
    let passwd = unsafe { libc::getpwuid(uid) };
    if passwd.is_null() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("passwd entry for uid {} not found", uid),
        ));
    }
    Ok(unsafe { (*passwd).pw_gid })
}

fn chown_gid(path: &Path, gid: u32) -> io::Result<()> {
    let c_path = CString::new(path.as_os_str().as_encoded_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains NUL"))?;
    let result = unsafe { libc::chown(c_path.as_ptr(), u32::MAX, gid) };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Rejects peers whose kernel-attested UID differs from this process (Linux `SO_PEERCRED`).
#[cfg(target_os = "linux")]
pub fn verify_peer_uid(stream: &UnixStream) -> io::Result<()> {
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
