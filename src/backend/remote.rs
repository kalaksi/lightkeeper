/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use ssh2;

use super::api::{CommandBackend, ConfigBackend, LocalBackendApi, MetricsBackend};
use super::core_connection::{CoreConnectionState, CoreConnectionStatus};
use super::docker_path_maps::{docker_mounts_shell, rewrite_path_value, select_bind_maps_for_socket, BindPathMap};
use super::remote_config::RemoteConfigBackend;
use super::ssh_auth::{self, HostKeyChallenge, SshAuthError};
use super::ssh_transport::Ssh2DirectStreamLocalTransport;
use crate::command_handler::{shell_command_from_plan, CommandButtonData};
use crate::configuration;
use crate::error::{ErrorKind, LkError};
use crate::frontend;
use crate::module::command::internal::filebrowser::download::{
    process_rsync_final_response,
    process_rsync_partial_response,
    rsync_remote_shell,
    RSYNC_OUT_FORMAT,
};
use crate::module::command::internal::{FileBrowserDownload, FileBrowserUpload};
use crate::module::command::CommandResult;
use crate::module::connection::{ConnectionModule, LocalCommand, ResponseMessage, MAX_RESPONSE_SIZE};
use crate::module::{MetadataSupport, Module};
use crate::remote_core::protocol::*;
use crate::secrets_manager::{Secret, SecretStore, SecretStoreStatus, SECRETSFILE_PREFIX};
use crate::utils::{sh_single_quoted, sha256, ShellCommand};

enum CoreClientStream {
    Unix(UnixStream),
    Ssh(ssh2::Channel),
}

impl CoreClientStream {
    fn try_clone(&self) -> Result<Self, String> {
        match self {
            CoreClientStream::Unix(stream) => stream.try_clone().map(CoreClientStream::Unix).map_err(|error| error.to_string()),
            CoreClientStream::Ssh(channel) => Ok(CoreClientStream::Ssh(channel.clone())),
        }
    }

    fn set_unix_read_timeout(&self, timeout: Option<Duration>) -> Result<(), String> {
        if let CoreClientStream::Unix(stream) = self {
            stream.set_read_timeout(timeout).map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}

impl Read for CoreClientStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            CoreClientStream::Unix(stream) => stream.read(buf),
            CoreClientStream::Ssh(channel) => channel.read(buf),
        }
    }
}

impl Write for CoreClientStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            CoreClientStream::Unix(stream) => stream.write(buf),
            CoreClientStream::Ssh(channel) => channel.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            CoreClientStream::Unix(stream) => stream.flush(),
            // libssh2 channel flush discards unread incoming data. Blocking writes are already sent.
            CoreClientStream::Ssh(_) => Ok(()),
        }
    }
}

//
// CommandBackend client for lightkeeper-core (unix socket).
//

const REMOTE_READ_TIMEOUT: Duration = Duration::from_millis(100);
const REMOTE_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const REMOTE_COMMAND_TIMEOUT: Duration = Duration::from_secs(20);
/// While auto-refresh timers run, the core pushes Timers at least every 5s. Longer silence means a dead link.
const REMOTE_STALE_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, PartialEq, Eq)]
enum PendingRpcKind {
    ExecuteCommand,
    CommandsForHost,
    CommandForHost,
    CustomCommandsForHost,
    AllHostCategories,
    RefreshInvocationIds,
    InitializeHosts,
    ResolveTextEditorPath,
    DownloadEditable,
    WriteCachedFile,
    RemoveCachedFile,
    HasCachedFileChanged,
    UploadFromCache,
    Config,
    WriteConfig,
    ApplyConfig,
    StoreSecret,
    RemoveSecret,
    SecretStoreAction,
    Ack,
    ShellPlan,
    FileTransfer,
    MetricsQuery,
}

#[allow(clippy::large_enum_variant)]
enum PendingRpcReply {
    ExecuteCommand(u64),
    CommandsForHost(HashMap<String, CommandButtonData>),
    CommandForHost(Option<CommandButtonData>),
    CustomCommandsForHost(HashMap<String, configuration::CustomCommandConfig>),
    AllHostCategories(Vec<String>),
    RefreshInvocationIds(Vec<u64>),
    InitializeHosts(Vec<String>),
    ResolveTextEditorPath(Option<String>),
    DownloadEditable(u64),
    FileOpDone,
    FileChanged(bool),
    UploadFromCache(u64),
    Config {
        main_yml: String,
        hosts_yml: String,
        groups_yml: String,
        config_errors: Vec<String>,
    },
    WriteConfigOk,
    ApplyConfig(Vec<String>),
    StoreSecret(String),
    RemoveSecretOk,
    SecretStoreAction(SecretStoreStatus),
    Ack,
    ShellPlan(RemoteShellPlan),
    FileTransfer(FileTransferPlan),
    MetricsQuery(u64),
    Error {
        message: String,
    },
}

struct PendingRpc {
    kind: PendingRpcKind,
    sender: mpsc::Sender<PendingRpcReply>,
}

fn reply_matches(kind: &PendingRpcKind, reply: &PendingRpcReply) -> bool {
    matches!(
        (kind, reply),
        (PendingRpcKind::ExecuteCommand, PendingRpcReply::ExecuteCommand(_))
            | (PendingRpcKind::CommandsForHost, PendingRpcReply::CommandsForHost(_))
            | (PendingRpcKind::CommandForHost, PendingRpcReply::CommandForHost(_))
            | (PendingRpcKind::CustomCommandsForHost, PendingRpcReply::CustomCommandsForHost(_))
            | (PendingRpcKind::AllHostCategories, PendingRpcReply::AllHostCategories(_))
            | (PendingRpcKind::RefreshInvocationIds, PendingRpcReply::RefreshInvocationIds(_))
            | (PendingRpcKind::InitializeHosts, PendingRpcReply::InitializeHosts(_))
            | (PendingRpcKind::ResolveTextEditorPath, PendingRpcReply::ResolveTextEditorPath(_))
            | (PendingRpcKind::DownloadEditable, PendingRpcReply::DownloadEditable(_))
            | (PendingRpcKind::WriteCachedFile, PendingRpcReply::FileOpDone)
            | (PendingRpcKind::RemoveCachedFile, PendingRpcReply::FileOpDone)
            | (PendingRpcKind::HasCachedFileChanged, PendingRpcReply::FileChanged(_))
            | (PendingRpcKind::UploadFromCache, PendingRpcReply::UploadFromCache(_))
            | (PendingRpcKind::Config, PendingRpcReply::Config { .. })
            | (PendingRpcKind::WriteConfig, PendingRpcReply::WriteConfigOk)
            | (PendingRpcKind::ApplyConfig, PendingRpcReply::ApplyConfig(_))
            | (PendingRpcKind::StoreSecret, PendingRpcReply::StoreSecret(_))
            | (PendingRpcKind::RemoveSecret, PendingRpcReply::RemoveSecretOk)
            | (PendingRpcKind::SecretStoreAction, PendingRpcReply::SecretStoreAction(_))
            | (PendingRpcKind::Ack, PendingRpcReply::Ack)
            | (PendingRpcKind::ShellPlan, PendingRpcReply::ShellPlan(_))
            | (PendingRpcKind::FileTransfer, PendingRpcReply::FileTransfer(_))
            | (PendingRpcKind::MetricsQuery, PendingRpcReply::MetricsQuery(_))
    )
}

fn internal_error_reply(message: impl ToString) -> PendingRpcReply {
    PendingRpcReply::Error { message: message.to_string() }
}

fn fail_all_pending_rpcs(pending_rpc: &Arc<Mutex<HashMap<u64, PendingRpc>>>, message: &str) {
    let pending = match pending_rpc.lock() {
        Ok(mut map) => map.drain().map(|(_, pending)| pending).collect::<Vec<_>>(),
        Err(error) => {
            ::log::error!("Failed to lock pending RPCs: {}", error);
            return;
        }
    };
    for pending in pending {
        let _ = pending.sender.send(PendingRpcReply::Error { message: message.to_string() });
    }
}

fn deliver_response(
    pending_rpc: &Arc<Mutex<HashMap<u64, PendingRpc>>>,
    request_id: u64,
    expected: PendingRpcKind,
    on_match: impl FnOnce() -> PendingRpcReply,
) {
    let pending = match pending_rpc.lock() {
        Ok(mut map) => map.remove(&request_id),
        Err(error) => {
            ::log::error!("Request failed: {}", error);
            return;
        }
    };
    match pending {
        None => {
            ::log::error!("Received response for unknown request id {}", request_id);
        }
        Some(p) if p.kind == expected => {
            if p.sender.send(on_match()).is_err() {
                ::log::error!("Receiver dropped");
            }
        }
        Some(p) => {
            ::log::error!("RPC type mismatch for request id {}", request_id);
            let _ = p.sender.send(internal_error_reply("RPC response type mismatch"));
        }
    }
}

struct HandshakeError {
    message: String,
    core_outdated: bool,
    /// Core reported a newer protocol major than this desktop.
    gui_outdated: bool,
}

impl From<String> for HandshakeError {
    fn from(message: String) -> Self {
        HandshakeError {
            message,
            core_outdated: false,
            gui_outdated: false,
        }
    }
}

fn desktop_protocol_versions() -> Vec<u16> {
    let mut versions = vec![PROTOCOL_VERSION];
    let min_version = protocol_version(PROTOCOL_MAJOR, PROTOCOL_MINOR_MIN);
    if min_version != PROTOCOL_VERSION {
        versions.push(min_version);
    }
    versions
}

fn protocol_major_newer_than_desktop(core_version: u16) -> bool {
    protocol_major(core_version) > PROTOCOL_MAJOR
}

fn unsupported_config_field_message(field: &str) -> String {
    format!(
        "Remote core does not support configuration field '{}'. Update lightkeeper-core and try again.",
        field
    )
}

/// Turns serde `unknown field` parse errors from WriteConfig into an upgrade hint.
fn map_remote_config_write_error(error: LkError) -> LkError {
    let message = error.to_string();
    let Some(field_start) = message.find("unknown field `").map(|index| index + "unknown field `".len())
    else {
        return error;
    };
    let Some(field_len) = message[field_start..].find('`')
    else {
        return error;
    };
    LkError::other(unsupported_config_field_message(&message[field_start..field_start + field_len]))
}

/// Parses `uses <u16> (major.minor)` from core `UnsupportedVersion` error text.
fn parse_core_protocol_from_unsupported_message(message: &str) -> Option<u16> {
    let marker = " uses ";
    let start = message.rfind(marker)?;
    let after = &message[start + marker.len()..];
    let token = after.split_whitespace().next()?;
    token.trim_end_matches('.').parse().ok()
}

fn perform_handshake(
    writer: &mut CoreClientStream,
    reader: &mut CoreClientStream,
    requested_version: u16,
) -> Result<(SecretStoreStatus, u16, bool), HandshakeError> {
    write_message(writer, &ClientMessage::Connect { protocol_version: requested_version }).map_err(|error| error.to_string())?;

    loop {
        match read_message::<ServerMessage, _>(reader) {
            Ok(ServerMessage::Connect {
                protocol_version: server_version,
                secret_store_status,
                writable,
            }) => {
                if !is_compatible_server(server_version, PROTOCOL_VERSION, PROTOCOL_MINOR_MIN) {
                    let gui_outdated = protocol_major_newer_than_desktop(server_version);
                    return Err(HandshakeError {
                        message: format!(
                            "Protocol mismatch: desktop supports {}-{}, core replied {} ({}.{})",
                            protocol_version(PROTOCOL_MAJOR, PROTOCOL_MINOR_MIN),
                            PROTOCOL_VERSION,
                            server_version,
                            protocol_major(server_version),
                            protocol_minor(server_version),
                        ),
                        core_outdated: !gui_outdated,
                        gui_outdated,
                    });
                }
                return Ok((secret_store_status, server_version, writable));
            }
            Ok(ServerMessage::Error { code, message, .. }) => {
                let gui_outdated = code == RemoteErrorCode::UnsupportedVersion
                    && parse_core_protocol_from_unsupported_message(&message).is_some_and(protocol_major_newer_than_desktop);
                return Err(HandshakeError {
                    message: format!("{}: {}", code, message),
                    core_outdated: code == RemoteErrorCode::UnsupportedVersion && !gui_outdated,
                    gui_outdated,
                });
            }
            Ok(_) => {
                return Err(String::from("Unexpected message during remote core handshake").into());
            }
            Err(error) if error.kind() == io::ErrorKind::TimedOut || error.kind() == io::ErrorKind::WouldBlock => {
                return Err(String::from("Remote core handshake timed out").into());
            }
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
                return Err(String::from("Connection closed during remote core handshake").into());
            }
            // Older cores may reject with a wire format the desktop can no longer decode
            // (e.g. Error without RemoteErrorCode, or shifted enum indexes). Treat as mismatch.
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                return Err(HandshakeError {
                    message: format!(
                        "Protocol mismatch: incompatible core response (desktop expects protocol {}.{})",
                        PROTOCOL_MAJOR, PROTOCOL_MINOR,
                    ),
                    core_outdated: true,
                    gui_outdated: false,
                });
            }
            Err(error) => return Err(error.to_string().into()),
        }
    }
}

fn open_transport_stream(
    profile: &configuration::CoreConnectionProfile,
    socket_path: &PathBuf,
    stopping: &AtomicBool,
) -> Result<(Option<Ssh2DirectStreamLocalTransport>, CoreClientStream), SshAuthError> {
    if profile.is_configured() {
        let transport = Ssh2DirectStreamLocalTransport::start(profile, stopping)?;
        let stream = CoreClientStream::Ssh(transport.channel());
        Ok((Some(transport), stream))
    }
    else {
        let stream = UnixStream::connect(socket_path).map_err(|error| SshAuthError::other(error.to_string()))?;
        Ok((None, CoreClientStream::Unix(stream)))
    }
}

/// Wraps a command that should run on the remote core host so the desktop OpenSSH client
/// executes it over an SSH login to the core (bastion). Uses a shell-quoted remote
/// command so host connector key paths resolve on the core, not the desktop.
///
/// When the core profile has no SSH host (local unix socket), returns `remote_command` as-is.
fn wrap_command_via_core_ssh(
    profile: &configuration::CoreConnectionProfile,
    remote_command: Vec<String>,
) -> Result<ShellCommand, String> {
    if remote_command.is_empty() {
        return Err(String::from("Empty remote shell command"));
    }
    if !profile.is_configured() {
        return Ok(ShellCommand::new_from(remote_command));
    }

    let remote_command = remote_command.iter().map(|arg| sh_single_quoted(arg)).collect::<Vec<_>>().join(" ");

    let mut command = ShellCommand::new();
    command.arguments(vec!["ssh", "-t"]);
    command.arguments(core_ssh_arguments(profile)?);
    command.argument(remote_command);
    Ok(command)
}

/// OpenSSH arguments (after `ssh`) for the desktop -> core host hop, ending with the destination.
/// Used by terminal wrap, rsync's outer ssh, and docker bind-mount lookup for path remapping.
/// Rejects a password profile because those callers invoke non-interactive OpenSSH and cannot
/// supply a password (key or agent only).
fn core_ssh_arguments(profile: &configuration::CoreConnectionProfile) -> Result<Vec<String>, String> {
    if profile.password.as_ref().is_some_and(|password| !password.is_empty()) {
        return Err(String::from(concat!(
            "Password authentication while using remote core is not yet supported for terminal, file transfer, or ",
            "related actions. Prefer a private key or SSH agent",
        )));
    }

    let username = profile
        .username
        .clone()
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| std::env::var("USER").unwrap_or_else(|_| String::from("root")));

    let mut arguments = vec![String::from("-p"), profile.port.unwrap_or(22).to_string()];
    if let Some(private_key_path) = profile.private_key_path.as_ref().filter(|path| !path.is_empty()) {
        arguments.extend([
            String::from("-o"),
            String::from("IdentitiesOnly=yes"),
            String::from("-i"),
            private_key_path.clone(),
        ]);
    }
    arguments.push(format!("{}@{}", username, profile.host));
    Ok(arguments)
}

/// Builds the desktop rsync command from a core-provided transfer plan. The plan only contains data, so a
/// compromised core can't inject desktop-side commands. When the core is reached over SSH, rsync's remote
/// shell first logs in to the core (key or agent auth only, no prompts) and then runs the inner ssh there,
/// so managed-host credentials never leave the core.
pub fn build_desktop_rsync_command(
    profile: &configuration::CoreConnectionProfile,
    plan: &FileTransferPlan,
    local_path: &str,
) -> Result<ShellCommand, LkError> {
    build_desktop_rsync_command_with_maps(profile, plan, local_path, &BindPathMap::new())
}

fn build_desktop_rsync_command_with_maps(
    profile: &configuration::CoreConnectionProfile,
    plan: &FileTransferPlan,
    local_path: &str,
    host_path_maps: &BindPathMap,
) -> Result<ShellCommand, LkError> {
    if local_path.is_empty() {
        return Err(LkError::other("Local path is empty"));
    }
    if plan.remote_path.is_empty() {
        return Err(LkError::other("Remote path is empty"));
    }

    let is_upload = plan.direction == FileTransferDirection::Upload;
    let remote_spec = plan.ssh.remote_spec(&plan.address, &plan.remote_path, is_upload)?;

    // Local socket: OpenSSH runs on the desktop, so ignore core-local known_hosts paths (e.g. Docker /config).
    // Nested SSH: rewrite container paths to login-host paths when maps are available.
    let inner_ssh = if profile.is_configured() {
        let mut ssh = plan.ssh.clone();
        if let Some(key_path) = ssh.private_key_path.as_mut() {
            *key_path = rewrite_path_value(key_path, host_path_maps);
        }
        if let Some(known_hosts) = ssh.custom_known_hosts_path.as_mut() {
            *known_hosts = PathBuf::from(rewrite_path_value(&known_hosts.to_string_lossy(), host_path_maps));
        }
        ssh.ssh_arguments()?
    }
    else {
        let mut ssh = plan.ssh.clone();
        ssh.custom_known_hosts_path = Some(ssh_auth::known_hosts_path(None).map_err(|error| LkError::other(error.to_ui_message()))?);
        ssh.ssh_arguments()?
    };

    let remote_shell = if profile.is_configured() {
        let known_hosts_path = ssh_auth::known_hosts_path(None).map_err(|error| LkError::other(error.to_ui_message()))?;
        let mut arguments = vec![
            String::from("ssh"),
            String::from("-o"),
            String::from("BatchMode=yes"),
            String::from("-o"),
            format!("UserKnownHostsFile={}", known_hosts_path.to_string_lossy()),
        ];
        arguments.extend(core_ssh_arguments(profile).map_err(LkError::other)?);
        // Inner ssh is run by the core's shell. Quoting also keeps outer ssh from parsing it as options.
        arguments.push(
            inner_ssh
                .iter()
                .map(|argument| sh_single_quoted(argument))
                .collect::<Vec<_>>()
                .join(" "),
        );
        rsync_remote_shell(&arguments)?
    }
    else {
        rsync_remote_shell(&inner_ssh)?
    };

    let mut command = ShellCommand::new();
    // --protect-args keeps file names off the remote command line, which is parsed by a shell on both hops.
    command.arguments(vec![
        "env",
        "LANG=C",
        "LC_ALL=C",
        "rsync",
        "-avz",
        "--protect-args",
        "--info=progress2",
        "--stats",
        RSYNC_OUT_FORMAT,
    ]);
    command.arguments(vec![String::from("-e"), remote_shell]);
    if plan.use_sudo_rsync {
        command.argument("--rsync-path=sudo rsync");
    }

    if is_upload {
        command.arguments(vec![local_path.to_string(), remote_spec]);
    }
    else {
        command.arguments(vec![remote_spec, local_path.to_string()]);
    }
    Ok(command)
}

struct RemoteConnection {
    frontend_update_sender: Option<mpsc::Sender<frontend::UIUpdate>>,
    writer: Option<Arc<Mutex<CoreClientStream>>>,
    stop_sender: Option<mpsc::Sender<()>>,
    response_thread: Option<thread::JoinHandle<()>>,
    transport: Option<Ssh2DirectStreamLocalTransport>,
}

pub struct RemoteCoreClient {
    socket_path: PathBuf,
    connection: Arc<Mutex<RemoteConnection>>,
    pending_rpc: Arc<Mutex<HashMap<u64, PendingRpc>>>,
    next_request_id: Arc<AtomicU64>,
    stopping: Arc<AtomicBool>,
    profile: Mutex<configuration::CoreConnectionProfile>,
    status: Arc<Mutex<CoreConnectionStatus>>,
    host_key_challenge: Mutex<Option<HostKeyChallenge>>,
    host_path_maps: Mutex<Option<BindPathMap>>,
}

impl RemoteCoreClient {
    pub fn new(socket_path: PathBuf) -> Self {
        RemoteCoreClient {
            socket_path,
            connection: Arc::new(Mutex::new(RemoteConnection {
                frontend_update_sender: None,
                writer: None,
                stop_sender: None,
                response_thread: None,
                transport: None,
            })),
            pending_rpc: Arc::new(Mutex::new(HashMap::new())),
            next_request_id: Arc::new(AtomicU64::new(1)),
            stopping: Arc::new(AtomicBool::new(false)),
            profile: Mutex::new(configuration::CoreConnectionProfile::default()),
            status: Arc::new(Mutex::new(CoreConnectionStatus::default())),
            host_key_challenge: Mutex::new(None),
            host_path_maps: Mutex::new(None),
        }
    }

    pub fn set_frontend_update_sender(&self, sender: mpsc::Sender<frontend::UIUpdate>) {
        self.connection.lock().unwrap().frontend_update_sender = Some(sender);
    }

    pub fn profile(&self) -> configuration::CoreConnectionProfile {
        self.profile.lock().unwrap().clone()
    }

    pub fn set_profile(&self, profile: configuration::CoreConnectionProfile) {
        *self.profile.lock().unwrap() = profile;
        *self.host_path_maps.lock().unwrap() = None;
    }

    fn cached_host_path_maps(&self) -> BindPathMap {
        if let Some(maps) = self.host_path_maps.lock().unwrap().clone() {
            return maps;
        }
        let maps = resolve_host_path_maps(&self.profile());
        *self.host_path_maps.lock().unwrap() = Some(maps.clone());
        maps
    }

    pub fn host_key_challenge(&self) -> Option<HostKeyChallenge> {
        self.host_key_challenge.lock().unwrap().clone()
    }

    pub fn clear_host_key_challenge(&self) {
        *self.host_key_challenge.lock().unwrap() = None;
    }

    fn record_ssh_error(&self, error: SshAuthError) -> String {
        match error {
            SshAuthError::HostKeyUnverified(challenge) => {
                let message = challenge.message.clone();
                *self.host_key_challenge.lock().unwrap() = Some(challenge);
                message
            }
            other => {
                self.clear_host_key_challenge();
                other.to_ui_message()
            }
        }
    }

    pub fn status(&self) -> CoreConnectionStatus {
        self.status.lock().unwrap().clone()
    }

    pub fn connection_state(&self) -> CoreConnectionState {
        self.status.lock().unwrap().state
    }

    pub fn last_error(&self) -> Option<String> {
        self.status.lock().unwrap().last_error.clone()
    }

    pub fn secret_store_status(&self) -> Option<SecretStoreStatus> {
        self.status.lock().unwrap().secret_store_status
    }

    pub fn is_writable(&self) -> bool {
        self.status.lock().unwrap().writable
    }

    fn secret_store_action(&self, action: SecretStoreAction) -> Result<(), LkError> {
        match self.send_message_result(PendingRpcKind::SecretStoreAction, |request_id| ClientMessage::SecretStoreAction {
            request_id,
            action,
        })? {
            PendingRpcReply::SecretStoreAction(status) => {
                self.status.lock().unwrap().secret_store_status = Some(status);
                Ok(())
            }
            _ => Err(LkError::unexpected()),
        }
    }

    pub fn set_connection_state(&self, state: CoreConnectionState) {
        self.status.lock().unwrap().set_state(state);
    }

    pub fn set_connection_failed(&self, message: impl Into<String>) {
        self.status.lock().unwrap().set_failed(message);
    }

    fn set_handshake_failed(&self, error: HandshakeError) -> String {
        let mut status = self.status.lock().unwrap();
        status.set_failed(error.message.clone());
        status.core_outdated = error.core_outdated;
        status.gui_outdated = error.gui_outdated;
        error.message
    }

    fn next_request_id(&self) -> u64 {
        self.next_request_id.fetch_add(1, Ordering::SeqCst)
    }

    pub fn connect(&self) -> Result<(), String> {
        if self.connection.lock().unwrap().writer.is_some() {
            return Ok(());
        }

        // Do not clear a cancel already requested on this in-flight attempt (ConnectingSsh /
        // Handshaking). Reset stopping only when starting a fresh attempt after stop/disconnect.
        match self.connection_state() {
            CoreConnectionState::ConnectingSsh | CoreConnectionState::Handshaking => {
                if self.stopping.load(Ordering::SeqCst) {
                    let message = String::from("SSH core connection cancelled");
                    self.set_connection_failed(message.clone());
                    return Err(message);
                }
            }
            _ => {
                self.stopping.store(false, Ordering::SeqCst);
            }
        }

        let versions = desktop_protocol_versions();
        let mut last_error = None;
        for (index, &protocol_version) in versions.iter().enumerate() {
            let profile = self.profile();
            if profile.is_configured() {
                self.set_connection_state(CoreConnectionState::ConnectingSsh);
            }
            else {
                self.set_connection_state(CoreConnectionState::Handshaking);
            }

            let (transport, stream) = match open_transport_stream(&profile, &self.socket_path, &self.stopping) {
                Ok(result) => {
                    self.clear_host_key_challenge();
                    result
                }
                Err(error) => {
                    let error = self.record_ssh_error(error);
                    self.set_connection_failed(error.clone());
                    return Err(error);
                }
            };
            if let Some(ref transport_ref) = transport {
                transport_ref.set_timeout_ms(REMOTE_HANDSHAKE_TIMEOUT.as_millis() as u32);
            }
            self.connection.lock().unwrap().transport = transport;

            match self.connect_core_stream(stream, protocol_version) {
                Ok(()) => return Ok(()),
                Err(error) => {
                    if let Some(mut transport) = self.connection.lock().unwrap().transport.take() {
                        transport.stop();
                    }
                    let retry = self.status().core_outdated && index + 1 < versions.len();
                    if retry {
                        ::log::info!("Core rejected protocol {}; retrying with {}", protocol_version, versions[index + 1],);
                        last_error = Some(error);
                        continue;
                    }
                    return Err(error);
                }
            }
        }
        Err(last_error.unwrap_or_else(|| String::from("Remote core handshake failed")))
    }

    /// Probes the core handshake and returns the negotiated protocol version on success.
    /// A value below `PROTOCOL_VERSION` means the desktop had to speak an older dialect.
    pub fn probe(&self) -> Result<u16, String> {
        if self.is_connected() {
            return Ok(PROTOCOL_VERSION);
        }

        self.stopping.store(false, Ordering::SeqCst);
        let versions = desktop_protocol_versions();
        let mut last_error = None;
        for (index, &protocol_version) in versions.iter().enumerate() {
            let profile = self.profile();
            if profile.is_configured() {
                self.set_connection_state(CoreConnectionState::ConnectingSsh);
            }
            else {
                self.set_connection_state(CoreConnectionState::Handshaking);
            }

            let (mut transport, mut stream) = match open_transport_stream(&profile, &self.socket_path, &self.stopping) {
                Ok(result) => {
                    self.clear_host_key_challenge();
                    result
                }
                Err(error) => {
                    let error = self.record_ssh_error(error);
                    self.set_connection_failed(error.clone());
                    return Err(error);
                }
            };
            if let Some(ref transport_ref) = transport {
                transport_ref.set_timeout_ms(REMOTE_HANDSHAKE_TIMEOUT.as_millis() as u32);
            }

            let mut reader = match stream.try_clone() {
                Ok(reader) => reader,
                Err(error) => {
                    if let Some(transport) = transport.as_mut() {
                        transport.stop();
                    }
                    self.set_connection_failed(error.clone());
                    return Err(error);
                }
            };
            let _ = reader.set_unix_read_timeout(Some(REMOTE_HANDSHAKE_TIMEOUT));

            let handshake_result = perform_handshake(&mut stream, &mut reader, protocol_version);
            let _ = write_message(&mut stream, &ClientMessage::Disconnect);
            if let Some(transport) = transport.as_mut() {
                transport.stop();
            }

            match handshake_result {
                Ok((_secret_store_status, negotiated_version, _writable)) => {
                    self.set_connection_state(CoreConnectionState::Disconnected);
                    return Ok(negotiated_version);
                }
                Err(error) => {
                    let retry = error.core_outdated && index + 1 < versions.len();
                    let message = self.set_handshake_failed(error);
                    if retry {
                        ::log::info!(
                            "Core rejected protocol {} during probe; retrying with {}",
                            protocol_version,
                            versions[index + 1],
                        );
                        last_error = Some(message);
                        continue;
                    }
                    return Err(message);
                }
            }
        }
        Err(last_error.unwrap_or_else(|| String::from("Remote core handshake failed")))
    }

    pub fn cancel_connect(&self) {
        self.stopping.store(true, Ordering::SeqCst);
    }

    pub fn is_cancel_requested(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }

    pub fn connect_stream(&self, stream: UnixStream) -> Result<(), String> {
        self.connect_core_stream(CoreClientStream::Unix(stream), PROTOCOL_VERSION)
    }

    fn connect_core_stream(&self, mut stream: CoreClientStream, protocol_version: u16) -> Result<(), String> {
        let frontend_update_sender = {
            let connection = match self.connection.lock() {
                Ok(connection) => connection,
                Err(error) => {
                    let message = error.to_string();
                    self.set_connection_failed(message.clone());
                    return Err(message);
                }
            };
            if connection.writer.is_some() {
                return Ok(());
            }
            match connection.frontend_update_sender.clone() {
                Some(sender) => sender,
                None => {
                    let message = String::from("Missing UI update sender");
                    self.set_connection_failed(message.clone());
                    return Err(message);
                }
            }
        };

        self.set_connection_state(CoreConnectionState::Handshaking);
        if self.stopping.load(Ordering::SeqCst) {
            let message = String::from("SSH core connection cancelled");
            self.set_connection_failed(message.clone());
            return Err(message);
        }

        if let Some(transport) = self.connection.lock().unwrap().transport.as_ref() {
            transport.set_timeout_ms(REMOTE_HANDSHAKE_TIMEOUT.as_millis() as u32);
        }

        let mut reader = match stream.try_clone() {
            Ok(reader) => reader,
            Err(error) => {
                let message = error.to_string();
                self.set_connection_failed(message.clone());
                return Err(message);
            }
        };
        if let Err(error) = reader.set_unix_read_timeout(Some(REMOTE_HANDSHAKE_TIMEOUT)) {
            self.set_connection_failed(error.clone());
            return Err(error);
        }

        match perform_handshake(&mut stream, &mut reader, protocol_version) {
            Ok((secret_store_status, _negotiated_version, writable)) => {
                let mut status = self.status.lock().unwrap();
                status.secret_store_status = Some(secret_store_status);
                status.writable = writable;
            }
            Err(error) => return Err(self.set_handshake_failed(error)),
        }
        if self.stopping.load(Ordering::SeqCst) {
            let message = String::from("SSH core connection cancelled");
            self.set_connection_failed(message.clone());
            return Err(message);
        }

        if let Some(transport) = self.connection.lock().unwrap().transport.as_ref() {
            transport.set_timeout_ms(REMOTE_READ_TIMEOUT.as_millis() as u32);
        }
        if let Err(error) = reader.set_unix_read_timeout(Some(REMOTE_READ_TIMEOUT)) {
            let message = error;
            self.set_connection_failed(message.clone());
            return Err(message);
        }

        let writer = Arc::new(Mutex::new(stream));
        let pending_rpc = self.pending_rpc.clone();
        let connection = self.connection.clone();
        let stopping = self.stopping.clone();
        let status = self.status.clone();
        let (stop_sender, stop_receiver) = mpsc::channel();

        self.stopping.store(false, Ordering::SeqCst);

        let response_thread = thread::spawn(move || {
            let disconnect = |message: &str, fatal: bool| {
                ::log::error!("{}", message);
                fail_all_pending_rpcs(&pending_rpc, message);
                let transport = if let Ok(mut conn) = connection.lock() {
                    conn.writer = None;
                    conn.stop_sender = None;
                    conn.transport.take()
                }
                else {
                    None
                };
                drop(transport);
                if !stopping.load(Ordering::SeqCst) {
                    if let Ok(mut status) = status.lock() {
                        status.set_failed(message);
                    }
                    let update = if fatal {
                        frontend::UIUpdate::FatalError()
                    }
                    else {
                        frontend::UIUpdate::CoreConnectionChanged()
                    };
                    let _ = frontend_update_sender.send(update);
                }
            };

            // Read timeouts can interrupt a frame, so partial frames are buffered to keep framing in sync.
            let mut buffer = Vec::new();
            let mut chunk = [0_u8; 64 * 1024];
            let mut last_activity_at = Instant::now();
            // Set once Timers show a positive countdown (auto-refresh is running).
            let mut expect_keepalive = false;
            loop {
                match stop_receiver.try_recv() {
                    Ok(()) | Err(mpsc::TryRecvError::Disconnected) => return,
                    Err(mpsc::TryRecvError::Empty) => {}
                }

                let frame_length = match buffer.get(..4) {
                    Some(length_bytes) => Some(u32::from_be_bytes(length_bytes.try_into().unwrap()) as usize),
                    None => None,
                };
                if frame_length.is_some_and(|length| length == 0 || length > MAX_FRAME_SIZE) {
                    disconnect("Receive failed: Invalid frame length", false);
                    return;
                }

                let message = match frame_length {
                    Some(length) if buffer.len() >= 4 + length => {
                        let result = read_message::<ServerMessage, _>(&mut &buffer[..4 + length]);
                        buffer.drain(..4 + length);
                        match result {
                            Ok(message) => {
                                last_activity_at = Instant::now();
                                message
                            }
                            Err(error) => {
                                disconnect(&format!("Receive failed: {}", error), false);
                                return;
                            }
                        }
                    }
                    _ => {
                        match reader.read(&mut chunk) {
                            Ok(0) => disconnect("Receive failed: Connection closed", false),
                            Ok(count) => {
                                buffer.extend_from_slice(&chunk[..count]);
                                last_activity_at = Instant::now();
                                continue;
                            }
                            Err(error)
                                if matches!(
                                    error.kind(),
                                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                                ) =>
                            {
                                if expect_keepalive && last_activity_at.elapsed() >= REMOTE_STALE_TIMEOUT {
                                    disconnect("Receive failed: Remote core connection timed out (no data)", false);
                                    return;
                                }
                                continue;
                            }
                            Err(error) => disconnect(&format!("Receive failed: {}", error), false),
                        }
                        return;
                    }
                };

                match message {
                    ServerMessage::Connect { protocol_version, .. } => {
                        ::log::warn!("Ignoring unexpected Connect after handshake (protocol {})", protocol_version,);
                    }
                    ServerMessage::ExecuteCommand { request_id, invocation_id } => {
                        deliver_response(&pending_rpc, request_id, PendingRpcKind::ExecuteCommand, || {
                            PendingRpcReply::ExecuteCommand(invocation_id)
                        });
                    }
                    ServerMessage::CommandsForHost { request_id, host_id: _, commands } => {
                        deliver_response(&pending_rpc, request_id, PendingRpcKind::CommandsForHost, || {
                            PendingRpcReply::CommandsForHost(commands)
                        });
                    }
                    ServerMessage::CommandForHost {
                        request_id,
                        host_id: _,
                        command_id: _,
                        command,
                    } => {
                        deliver_response(&pending_rpc, request_id, PendingRpcKind::CommandForHost, || {
                            PendingRpcReply::CommandForHost(command)
                        });
                    }
                    ServerMessage::CustomCommandsForHost { request_id, host_id: _, commands } => {
                        deliver_response(&pending_rpc, request_id, PendingRpcKind::CustomCommandsForHost, || {
                            PendingRpcReply::CustomCommandsForHost(commands)
                        });
                    }
                    ServerMessage::AllHostCategories { request_id, host_id: _, categories } => {
                        deliver_response(&pending_rpc, request_id, PendingRpcKind::AllHostCategories, || {
                            PendingRpcReply::AllHostCategories(categories)
                        });
                    }
                    ServerMessage::InitialState(display_data) => {
                        if frontend_update_sender.send(frontend::UIUpdate::ReplaceHosts(display_data)).is_err() {
                            disconnect("Failed to deliver initial state update", false);
                            return;
                        }
                    }
                    ServerMessage::HostUpdate(host_display_data) => {
                        if frontend_update_sender.send(frontend::UIUpdate::Host(host_display_data)).is_err() {
                            disconnect("Failed to deliver host update", false);
                            return;
                        }
                    }
                    ServerMessage::Notification { title, body } => {
                        if frontend_update_sender
                            .send(frontend::UIUpdate::Notification { title, body })
                            .is_err()
                        {
                            disconnect("Failed to deliver notification", false);
                            return;
                        }
                    }
                    ServerMessage::NotificationDeliveryFailures { failures } => {
                        if frontend_update_sender
                            .send(frontend::UIUpdate::NotificationDeliveryFailures { failures })
                            .is_err()
                        {
                            disconnect("Failed to deliver notification status", false);
                            return;
                        }
                    }
                    ServerMessage::Timers { hosts_secs_left, certs_secs_left } => {
                        // Positive countdown means the timer loop is alive; (0, 0) is due or disabled.
                        expect_keepalive = hosts_secs_left > 0 || certs_secs_left > 0;
                        if frontend_update_sender
                            .send(frontend::UIUpdate::Timers { hosts_secs_left, certs_secs_left })
                            .is_err()
                        {
                            disconnect("Failed to deliver timers update", false);
                            return;
                        }
                    }
                    ServerMessage::Chart(response) => {
                        if frontend_update_sender.send(frontend::UIUpdate::Chart(response)).is_err() {
                            disconnect("Failed to deliver chart update", false);
                            return;
                        }
                    }
                    ServerMessage::LicenseStatus { status, expiry } => {
                        if frontend_update_sender
                            .send(frontend::UIUpdate::LicenseStatus(status, expiry))
                            .is_err()
                        {
                            disconnect("Failed to deliver license status update", false);
                            return;
                        }
                    }
                    ServerMessage::MetricsQuery { request_id, invocation_id } => {
                        deliver_response(&pending_rpc, request_id, PendingRpcKind::MetricsQuery, || {
                            PendingRpcReply::MetricsQuery(invocation_id)
                        });
                    }
                    ServerMessage::RefreshInvocationIds { request_id, invocation_ids } => {
                        deliver_response(&pending_rpc, request_id, PendingRpcKind::RefreshInvocationIds, || {
                            PendingRpcReply::RefreshInvocationIds(invocation_ids)
                        });
                    }
                    ServerMessage::InitializeHostsResult { request_id, host_ids } => {
                        deliver_response(&pending_rpc, request_id, PendingRpcKind::InitializeHosts, || {
                            PendingRpcReply::InitializeHosts(host_ids)
                        });
                    }
                    ServerMessage::ResolveTextEditorPath { request_id, path } => {
                        deliver_response(&pending_rpc, request_id, PendingRpcKind::ResolveTextEditorPath, || {
                            PendingRpcReply::ResolveTextEditorPath(path)
                        });
                    }
                    ServerMessage::DownloadEditableFileResult { request_id, invocation_id } => {
                        deliver_response(&pending_rpc, request_id, PendingRpcKind::DownloadEditable, || {
                            PendingRpcReply::DownloadEditable(invocation_id)
                        });
                    }
                    ServerMessage::WriteCachedFileResult { request_id } => {
                        deliver_response(&pending_rpc, request_id, PendingRpcKind::WriteCachedFile, || {
                            PendingRpcReply::FileOpDone
                        });
                    }
                    ServerMessage::RemoveCachedFileResult { request_id } => {
                        deliver_response(&pending_rpc, request_id, PendingRpcKind::RemoveCachedFile, || {
                            PendingRpcReply::FileOpDone
                        });
                    }
                    ServerMessage::HasCachedFileChangedResult { request_id, changed } => {
                        deliver_response(&pending_rpc, request_id, PendingRpcKind::HasCachedFileChanged, || {
                            PendingRpcReply::FileChanged(changed)
                        });
                    }
                    ServerMessage::UploadFileFromCacheResult { request_id, invocation_id } => {
                        deliver_response(&pending_rpc, request_id, PendingRpcKind::UploadFromCache, || {
                            PendingRpcReply::UploadFromCache(invocation_id)
                        });
                    }
                    ServerMessage::Config {
                        request_id,
                        main_yml,
                        hosts_yml,
                        groups_yml,
                        config_errors,
                    } => {
                        deliver_response(&pending_rpc, request_id, PendingRpcKind::Config, || PendingRpcReply::Config {
                            main_yml,
                            hosts_yml,
                            groups_yml,
                            config_errors,
                        });
                    }
                    ServerMessage::WriteConfigOk { request_id } => {
                        deliver_response(&pending_rpc, request_id, PendingRpcKind::WriteConfig, || {
                            PendingRpcReply::WriteConfigOk
                        });
                    }
                    ServerMessage::ApplyConfigResult { request_id, reset_hosts } => {
                        deliver_response(&pending_rpc, request_id, PendingRpcKind::ApplyConfig, || {
                            PendingRpcReply::ApplyConfig(reset_hosts)
                        });
                    }
                    ServerMessage::StoreSecretResult { request_id, placeholder } => {
                        deliver_response(&pending_rpc, request_id, PendingRpcKind::StoreSecret, || {
                            PendingRpcReply::StoreSecret(placeholder)
                        });
                    }
                    ServerMessage::RemoveSecretResult { request_id } => {
                        deliver_response(&pending_rpc, request_id, PendingRpcKind::RemoveSecret, || {
                            PendingRpcReply::RemoveSecretOk
                        });
                    }
                    ServerMessage::SecretStoreActionResult { request_id, status } => {
                        deliver_response(&pending_rpc, request_id, PendingRpcKind::SecretStoreAction, || {
                            PendingRpcReply::SecretStoreAction(status)
                        });
                    }
                    ServerMessage::Ack { request_id } => {
                        deliver_response(&pending_rpc, request_id, PendingRpcKind::Ack, || PendingRpcReply::Ack);
                    }
                    ServerMessage::RemoteShellPlanResult { request_id, plan } => {
                        deliver_response(&pending_rpc, request_id, PendingRpcKind::ShellPlan, || {
                            PendingRpcReply::ShellPlan(plan)
                        });
                    }
                    ServerMessage::FileTransferPlanResult { request_id, plan } => {
                        deliver_response(&pending_rpc, request_id, PendingRpcKind::FileTransfer, || {
                            PendingRpcReply::FileTransfer(plan)
                        });
                    }
                    ServerMessage::Error {
                        request_id: Some(request_id),
                        code,
                        message,
                    } => {
                        ::log::error!("Core server error [{}]: {}", code, message);
                        match pending_rpc.lock() {
                            Ok(mut map) => {
                                if let Some(pending) = map.remove(&request_id) {
                                    if pending.sender.send(PendingRpcReply::Error { message }).is_err() {
                                        ::log::error!("Receiver dropped");
                                    }
                                }
                                else {
                                    ::log::error!("Received error for unknown request id {}", request_id);
                                }
                            }
                            Err(err) => {
                                ::log::error!("Request failed: {}", err);
                            }
                        }
                    }
                    ServerMessage::Error { request_id: None, code, message } => {
                        disconnect(&format!("Core server error [{}]: {}", code, message), false);
                        return;
                    }
                    ServerMessage::McpCapabilities { .. } => {
                        ::log::warn!("Ignoring unexpected McpCapabilities on desktop session");
                    }
                    ServerMessage::McpHostStatus { .. } => {
                        ::log::warn!("Ignoring unexpected McpHostStatus on desktop session");
                    }
                    ServerMessage::InvocationEvent(_) => {
                        // Reserved for MCP today; GUI still uses HostUpdate for results.
                    }
                }
            }
        });

        let mut connection = self.connection.lock().unwrap();
        connection.writer = Some(writer);
        connection.stop_sender = Some(stop_sender);
        connection.response_thread = Some(response_thread);
        drop(connection);
        self.set_connection_state(CoreConnectionState::Connected);
        Ok(())
    }

    fn send_nowait(&self, message: &ClientMessage) -> Result<(), String> {
        let writer_hold = self.connection.lock().unwrap().writer.clone();
        let writer = writer_hold.ok_or_else(|| String::from("Not connected to remote core"))?;
        let mut writer = writer.lock().map_err(|error| error.to_string())?;
        write_message(&mut *writer, message).map_err(|error| error.to_string())
    }

    fn send_message_result(
        &self,
        kind: PendingRpcKind,
        build_message: impl FnOnce(u64) -> ClientMessage,
    ) -> Result<PendingRpcReply, LkError> {
        if self.stopping.load(Ordering::SeqCst) || !self.is_connected() {
            return Err(LkError::new(ErrorKind::ConnectionFailed, "Not connected to remote core"));
        }

        let request_id = self.next_request_id();
        let (sender, receiver) = mpsc::channel();
        let mut map = self.pending_rpc.lock().map_err(LkError::from)?;
        map.insert(request_id, PendingRpc { kind, sender });
        drop(map);

        let message = build_message(request_id);
        if let Err(error) = self.send_nowait(&message) {
            if let Ok(mut map) = self.pending_rpc.lock() {
                let _ = map.remove(&request_id);
            }
            self.fail_connection(format!("Remote core write failed: {}", error));
            return Err(LkError::new(ErrorKind::ConnectionFailed, error));
        }

        match receiver.recv_timeout(REMOTE_COMMAND_TIMEOUT) {
            Ok(PendingRpcReply::Error { message }) => Err(LkError::other(message)),
            Ok(reply) => {
                if reply_matches(&kind, &reply) {
                    Ok(reply)
                }
                else {
                    Err(LkError::other("Unexpected response from remote core"))
                }
            }
            Err(_) => {
                if let Ok(mut map) = self.pending_rpc.lock() {
                    let _ = map.remove(&request_id);
                }
                let message = String::from("Remote core connection timed out");
                self.fail_connection(message.clone());
                Err(LkError::new(ErrorKind::ConnectionFailed, message))
            }
        }
    }

    /// Marks the session failed and tears down I/O without blocking the caller on SSH close.
    fn fail_connection(&self, message: impl Into<String>) {
        let message = message.into();
        ::log::error!("{}", message);

        self.stopping.store(true, Ordering::SeqCst);
        fail_all_pending_rpcs(&self.pending_rpc, &message);

        let (stop_sender_opt, thread_opt, transport_opt, update_sender) = {
            let mut conn = self.connection.lock().unwrap();
            // Drop the writer without sending Disconnect - a dead tunnel can hang on write.
            let _ = conn.writer.take();
            (
                conn.stop_sender.take(),
                conn.response_thread.take(),
                conn.transport.take(),
                conn.frontend_update_sender.clone(),
            )
        };

        if let Some(stop_sender) = stop_sender_opt {
            let _ = stop_sender.send(());
        }

        self.set_connection_failed(&message);
        if let Some(sender) = update_sender {
            let _ = sender.send(frontend::UIUpdate::CoreConnectionChanged());
        }

        if thread_opt.is_none() && transport_opt.is_none() {
            return;
        }
        thread::spawn(move || {
            if let Some(response_thread) = thread_opt {
                if let Err(error) = response_thread.join() {
                    ::log::error!("Response thread failed: {:?}", error);
                }
            }
            if let Some(mut transport) = transport_opt {
                transport.stop();
            }
        });
    }

    pub fn stop_connection(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        fail_all_pending_rpcs(&self.pending_rpc, "Disconnected from remote core");

        let (writer_opt, stop_sender_opt, thread_opt, transport_opt) = {
            let mut conn = self.connection.lock().unwrap();
            (
                conn.writer.take(),
                conn.stop_sender.take(),
                conn.response_thread.take(),
                conn.transport.take(),
            )
        };

        if let Some(stop_sender) = stop_sender_opt {
            let _ = stop_sender.send(());
        }

        if let Some(writer) = writer_opt {
            let disconnect = ClientMessage::Disconnect;
            if let Ok(mut writer) = writer.lock() {
                let _ = write_message(&mut *writer, &disconnect);
            }
        }

        if let Some(response_thread) = thread_opt {
            if let Err(error) = response_thread.join() {
                ::log::error!("Response thread failed: {:?}", error);
            }
        }

        if let Some(mut transport) = transport_opt {
            transport.stop();
        }

        self.set_connection_state(CoreConnectionState::Disconnected);
    }

    pub fn is_connected(&self) -> bool {
        self.connection.lock().unwrap().writer.is_some()
    }

    pub fn fetch_terminal_shell_plan(
        &self,
        host_id: &str,
        command_id: &str,
        parameters: &[String],
    ) -> Result<RemoteShellPlan, LkError> {
        match self.send_message_result(PendingRpcKind::ShellPlan, |request_id| ClientMessage::TerminalShellPlan {
            request_id,
            host_id: host_id.to_string(),
            command_id: command_id.to_string(),
            parameters: parameters.to_vec(),
        })? {
            PendingRpcReply::ShellPlan(plan) => Ok(plan),
            _ => Err(LkError::unexpected()),
        }
    }

    pub fn fetch_editor_shell_plan(&self, host_id: &str, remote_file_path: &str) -> Result<RemoteShellPlan, LkError> {
        match self.send_message_result(PendingRpcKind::ShellPlan, |request_id| ClientMessage::RemoteEditorShellPlan {
            request_id,
            host_id: host_id.to_string(),
            remote_file_path: remote_file_path.to_string(),
        })? {
            PendingRpcReply::ShellPlan(plan) => Ok(plan),
            _ => Err(LkError::unexpected()),
        }
    }

    pub fn build_file_transfer_plan(&self, host_id: &str, command_id: &str, remote_path: &str) -> Result<FileTransferPlan, LkError> {
        let reply = self.send_message_result(PendingRpcKind::FileTransfer, |request_id| ClientMessage::FileTransferPlan {
            request_id,
            host_id: host_id.to_string(),
            command_id: command_id.to_string(),
            remote_path: remote_path.to_string(),
        })?;
        match reply {
            PendingRpcReply::FileTransfer(plan) => Ok(plan),
            _ => Err(LkError::unexpected()),
        }
    }

    pub fn test_notification(&self) -> Result<(), LkError> {
        match self.send_message_result(PendingRpcKind::Ack, |request_id| ClientMessage::TestNotification { request_id })? {
            PendingRpcReply::Ack => Ok(()),
            _ => Err(LkError::unexpected()),
        }
    }

    pub fn get_metrics(&self, host_id: &str, monitor_id: &str, start_time: i64, end_time: i64) -> Result<u64, LkError> {
        match self.send_message_result(PendingRpcKind::MetricsQuery, |request_id| ClientMessage::GetMetrics {
            request_id,
            host_id: host_id.to_string(),
            monitor_id: monitor_id.to_string(),
            start_time,
            end_time,
        })? {
            PendingRpcReply::MetricsQuery(invocation_id) => Ok(invocation_id),
            _ => Err(LkError::unexpected()),
        }
    }

    pub fn get_alerts(
        &self,
        host_id: &str,
        monitor_id: &str,
        search_text: &str,
        start_time: i64,
        end_time: i64,
    ) -> Result<u64, LkError> {
        match self.send_message_result(PendingRpcKind::MetricsQuery, |request_id| ClientMessage::GetAlerts {
            request_id,
            host_id: host_id.to_string(),
            monitor_id: monitor_id.to_string(),
            search_text: search_text.to_string(),
            start_time,
            end_time,
        })? {
            PendingRpcReply::MetricsQuery(invocation_id) => Ok(invocation_id),
            _ => Err(LkError::unexpected()),
        }
    }

    fn desktop_shell_command(&self, plan: RemoteShellPlan) -> ShellCommand {
        match build_desktop_shell_command_with_maps(&self.profile(), &plan, &self.cached_host_path_maps()) {
            Ok(command) => command,
            Err(error) => {
                ::log::error!("Failed to build remote shell command: {}", error);
                ShellCommand::new()
            }
        }
    }
}

/// Forwards passphrase / status calls to the remote core's [`SecretStore`].
/// Host secret get/set/delete go through [`super::ConfigBackend`], not this type.
pub struct RemoteSecretStore {
    client: Arc<RemoteCoreClient>,
}

impl RemoteSecretStore {
    pub fn new(client: Arc<RemoteCoreClient>) -> Self {
        Self { client }
    }
}

impl SecretStore for RemoteSecretStore {
    fn identifier_prefix(&self) -> &'static str {
        SECRETSFILE_PREFIX
    }

    fn get(&self, _key: &str) -> Result<Option<Secret>, LkError> {
        Err(LkError::other("Secrets stay on the remote core"))
    }

    fn set(&self, _key: &str, _value: &str) -> Result<(), LkError> {
        Err(LkError::other("Secrets stay on the remote core"))
    }

    fn delete(&self, _key: &str) -> Result<(), LkError> {
        Err(LkError::other("Secrets stay on the remote core"))
    }

    fn status(&self) -> Result<SecretStoreStatus, LkError> {
        self.client
            .secret_store_status()
            .ok_or_else(|| LkError::other("Not connected to remote core"))
    }

    fn initialize_store(&self, passphrase: &str) -> Result<(), LkError> {
        self.client
            .secret_store_action(SecretStoreAction::Initialize { passphrase: passphrase.to_string() })
    }

    fn unlock_store(&self, passphrase: &str) -> Result<(), LkError> {
        self.client
            .secret_store_action(SecretStoreAction::Unlock { passphrase: passphrase.to_string() })
    }

    fn protect_store(&self, passphrase: &str) -> Result<(), LkError> {
        self.client
            .secret_store_action(SecretStoreAction::Protect { passphrase: passphrase.to_string() })
    }

    fn change_store_passphrase(&self, old_passphrase: &str, new_passphrase: &str) -> Result<(), LkError> {
        self.client.secret_store_action(SecretStoreAction::ChangePassphrase {
            old_passphrase: old_passphrase.to_string(),
            new_passphrase: new_passphrase.to_string(),
        })
    }

    fn unprotect_store(&self, passphrase: &str) -> Result<(), LkError> {
        self.client
            .secret_store_action(SecretStoreAction::Unprotect { passphrase: passphrase.to_string() })
    }
}

/// Builds a desktop-owned interactive shell/editor command from a core-provided plan.
pub fn build_desktop_shell_command(
    profile: &configuration::CoreConnectionProfile,
    plan: &RemoteShellPlan,
) -> Result<ShellCommand, LkError> {
    build_desktop_shell_command_with_maps(profile, plan, &BindPathMap::new())
}

fn build_desktop_shell_command_with_maps(
    profile: &configuration::CoreConnectionProfile,
    plan: &RemoteShellPlan,
    host_path_maps: &BindPathMap,
) -> Result<ShellCommand, LkError> {
    let mut plan = plan.clone();
    if profile.is_configured() {
        if let Some(key_path) = plan.ssh.private_key_path.as_mut() {
            *key_path = rewrite_path_value(key_path, host_path_maps);
        }
        if let Some(known_hosts) = plan.ssh.custom_known_hosts_path.as_mut() {
            *known_hosts = PathBuf::from(rewrite_path_value(&known_hosts.to_string_lossy(), host_path_maps));
        }
        if let Some(agent_key) = plan.agent_public_key_path.as_mut() {
            *agent_key = rewrite_path_value(agent_key, host_path_maps);
        }
        if let Some(identity_agent) = plan.identity_agent.as_mut() {
            *identity_agent = rewrite_path_value(identity_agent, host_path_maps);
        }
    }
    else {
        // Local socket: OpenSSH runs on the desktop, so ignore core-local known_hosts paths.
        plan.ssh.custom_known_hosts_path =
            Some(ssh_auth::known_hosts_path(None).map_err(|error| LkError::other(error.to_ui_message()))?);
    }

    let inner = shell_command_from_plan(&plan)?;
    wrap_command_via_core_ssh(profile, inner.to_vec()).map_err(LkError::other)
}

fn resolve_host_path_maps(profile: &configuration::CoreConnectionProfile) -> BindPathMap {
    let Some(socket_path) = profile.remote_socket_path.as_ref().filter(|path| !path.is_empty())
    else {
        return Vec::new();
    };

    match discover_docker_bind_maps(profile, socket_path) {
        Ok(maps) if !maps.is_empty() => {
            ::log::debug!("Remapping core SSH paths from container host paths");
            maps
        }
        Ok(_) => {
            ::log::debug!("No container host paths; skipping SSH path remap");
            Vec::new()
        }
        Err(error) => {
            ::log::debug!("Container host path discovery failed: {}", error);
            Vec::new()
        }
    }
}

const NO_CONTAINER_CLI: &str = "docker/podman not found";

fn discover_docker_bind_maps(profile: &configuration::CoreConnectionProfile, socket_path: &str) -> Result<BindPathMap, String> {
    match try_docker_bind_maps(profile, socket_path, false) {
        Ok(maps) => Ok(maps),
        // sudo cannot create a missing binary
        Err(error) if error == NO_CONTAINER_CLI => Err(error),
        Err(without_sudo_error) => {
            // Passwordless sudo assumed when the login user needs it for docker/podman.
            match try_docker_bind_maps(profile, socket_path, true) {
                Ok(maps) => {
                    ::log::debug!("Using sudo to discover container host paths");
                    Ok(maps)
                }
                Err(_) => Err(without_sudo_error),
            }
        }
    }
}

fn try_docker_bind_maps(
    profile: &configuration::CoreConnectionProfile,
    socket_path: &str,
    use_sudo: bool,
) -> Result<BindPathMap, String> {
    let output = if profile.is_configured() {
        docker_mounts_over_ssh(profile, use_sudo)?
    }
    else {
        docker_mounts_local(use_sudo)?
    };
    let trimmed = output.trim();
    if trimmed.is_empty() {
        return Err(String::from("empty inspect output"));
    }
    if trimmed.starts_with("LK_NO_CONTAINERS") {
        return Err(String::from("no containers"));
    }
    select_bind_maps_for_socket(&output, socket_path).ok_or_else(|| String::from("no matching bind mount"))
}

fn docker_mounts_status_error(prefix: &str, output: &std::process::Output) -> String {
    if output.status.code() == Some(127) {
        return String::from(NO_CONTAINER_CLI);
    }
    format!("{prefix}{}", String::from_utf8_lossy(&output.stderr).trim())
}

fn docker_mounts_local(use_sudo: bool) -> Result<String, String> {
    let output = std::process::Command::new("sh")
        .arg("-c")
        .arg(docker_mounts_shell(use_sudo))
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(docker_mounts_status_error("docker inspect failed: ", &output));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

fn docker_mounts_over_ssh(profile: &configuration::CoreConnectionProfile, use_sudo: bool) -> Result<String, String> {
    let known_hosts_path = ssh_auth::known_hosts_path(None).map_err(|error| error.to_ui_message())?;
    let mut command = ShellCommand::new();
    command.arguments(vec![
        String::from("ssh"),
        String::from("-o"),
        String::from("BatchMode=yes"),
        String::from("-o"),
        format!("UserKnownHostsFile={}", known_hosts_path.to_string_lossy()),
    ]);
    command.arguments(core_ssh_arguments(profile)?);
    command.argument(docker_mounts_shell(use_sudo));
    let output = command.execute().map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(docker_mounts_status_error("remote docker inspect failed: ", &output));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

pub struct RemoteCommandBackend {
    client: Arc<RemoteCoreClient>,
    preferences: configuration::Preferences,
    /// Desktop-side file transfers. Value is set when the transfer should be interrupted.
    active_transfers: Arc<Mutex<HashMap<u64, Arc<AtomicBool>>>>,
}

impl RemoteCommandBackend {
    pub fn new(client: Arc<RemoteCoreClient>) -> Self {
        RemoteCommandBackend {
            client,
            preferences: configuration::Preferences::default(),
            active_transfers: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn set_preferences(&mut self, preferences: configuration::Preferences) {
        self.preferences = preferences;
    }

    pub fn connect_stream(&mut self, stream: UnixStream) -> Result<(), String> {
        self.client.connect_stream(stream)
    }

    /// File browser uploads and downloads use desktop-local paths, so rsync runs here instead of on the core.
    fn start_desktop_file_transfer(&self, host_id: &str, command_id: &str, parameters: &[String]) -> Result<u64, LkError> {
        let (first, second) = match parameters {
            [first, second, ..] => (first, second),
            _ => return Err(LkError::other("Both local and remote paths are required")),
        };
        let is_upload = *command_id == FileBrowserUpload::get_metadata().module_spec.id;
        let (local_path, remote_path) = if is_upload { (first, second) } else { (second, first) };

        let plan = self.client.build_file_transfer_plan(host_id, command_id, remote_path)?;
        let maps = self.client.cached_host_path_maps();
        let command = build_desktop_rsync_command_with_maps(&self.client.profile(), &plan, local_path, &maps)?.to_string();
        let invocation_id = plan.invocation_id;
        let (operation, partial_operation) = if is_upload {
            ("Upload", "Uploading")
        }
        else {
            ("Download", "Downloading")
        };
        let interrupt_requested = Arc::new(AtomicBool::new(false));
        self.active_transfers
            .lock()
            .unwrap()
            .insert(invocation_id, interrupt_requested.clone());

        let sender = self.client.connection.lock().unwrap().frontend_update_sender.clone();
        let active_transfers = self.active_transfers.clone();
        thread::spawn(move || {
            let send_result = |result: CommandResult| {
                if let Some(sender) = &sender {
                    let _ = sender.send(frontend::UIUpdate::CommandResult(invocation_id, result));
                }
            };

            let connector = LocalCommand::new(&HashMap::new());
            let mut whole_message = String::new();
            let mut response_result = connector.send_message_partial(&command, invocation_id);
            loop {
                if interrupt_requested.swap(false, Ordering::SeqCst) {
                    let _ = connector.interrupt(invocation_id);
                }

                match response_result {
                    Ok(response) => {
                        if whole_message.len() < MAX_RESPONSE_SIZE {
                            whole_message.push_str(&response.message_increment);
                        }
                        let response = ResponseMessage {
                            message: whole_message.clone(),
                            ..response
                        };
                        if response.is_partial {
                            send_result(process_rsync_partial_response(&response, partial_operation));
                            response_result = connector.receive_partial_response(invocation_id);
                        }
                        else {
                            send_result(process_rsync_final_response(&response, operation));
                            break;
                        }
                    }
                    Err(error) => {
                        send_result(CommandResult::new_error(error.to_string()));
                        break;
                    }
                }
            }
            active_transfers.lock().unwrap().remove(&invocation_id);
        });

        Ok(invocation_id)
    }

    pub fn connect_with_frontend_stream(
        &mut self,
        frontend_update_sender: mpsc::Sender<frontend::UIUpdate>,
        stream: UnixStream,
    ) -> Result<(), String> {
        self.client.set_frontend_update_sender(frontend_update_sender);
        self.client.connect_stream(stream)
    }

    fn stop_connection(&mut self) {
        self.client.stop_connection();
    }

    fn fetch_terminal_command(&self, host_id: &str, command_id: &str, parameters: &[String]) -> ShellCommand {
        match self.client.fetch_terminal_shell_plan(host_id, command_id, parameters) {
            Ok(plan) => self.client.desktop_shell_command(plan),
            Err(error) => {
                ::log::error!("Request failed: {}", error);
                ShellCommand::new()
            }
        }
    }

    fn fetch_remote_editor_command(&self, host_id: &str, remote_file_path: &str) -> ShellCommand {
        match self.client.fetch_editor_shell_plan(host_id, remote_file_path) {
            Ok(plan) => self.client.desktop_shell_command(plan),
            Err(error) => {
                ::log::error!("Request failed: {}", error);
                ShellCommand::new()
            }
        }
    }
}

impl LocalBackendApi for RemoteCommandBackend {
    fn remote_terminal_command(&self, host_id: &str, command_id: &str, parameters: &[String]) -> ShellCommand {
        self.fetch_terminal_command(host_id, command_id, parameters)
    }

    fn open_external_terminal(&self, host_id: &str, command_id: &str, parameters: Vec<String>) {
        let command_args = self.fetch_terminal_command(host_id, command_id, &parameters);
        ::log::debug!("Starting local process: {} {}", self.preferences.terminal, command_args.to_string());
        let spawn_result = ShellCommand::new()
            .arguments(vec![self.preferences.terminal.clone()])
            .arguments(self.preferences.terminal_args.clone())
            .arguments(command_args.to_vec())
            .spawn();
        if let Err(error) = spawn_result {
            ::log::error!("Couldn't start terminal: {}", error);
        }
    }

    fn remote_text_editor_command(&self, host_id: &str, remote_file_path: &str) -> ShellCommand {
        self.fetch_remote_editor_command(host_id, remote_file_path)
    }

    fn open_external_text_editor(&self, _host_id: &str, _command_id: &str, _local_file_path: &str) -> Result<(), LkError> {
        Err(LkError::other(
            "External text editor is not supported with remote core. Use the internal editor or remote editor",
        ))
    }
}

impl CommandBackend for RemoteCommandBackend {
    fn update_preferences(&mut self, preferences: &configuration::Preferences) {
        self.preferences = preferences.clone();
    }

    fn stop(&mut self) {
        self.stop_connection();
    }

    fn refresh_host_monitors(&mut self, host_id: &str) {
        if let Err(error) = self
            .client
            .send_message_result(PendingRpcKind::Ack, |request_id| ClientMessage::RefreshHostMonitors {
                request_id,
                host_id: host_id.to_string(),
            })
        {
            ::log::error!("Request failed: {}", error);
        }
    }

    fn commands_for_host(&self, host_id: &str) -> Result<HashMap<String, CommandButtonData>, LkError> {
        match self
            .client
            .send_message_result(PendingRpcKind::CommandsForHost, |request_id| ClientMessage::CommandsForHost {
                request_id,
                host_id: host_id.to_string(),
            })? {
            PendingRpcReply::CommandsForHost(commands) => Ok(commands),
            _ => Err(LkError::unexpected()),
        }
    }

    fn command_for_host(&self, host_id: &str, command_id: &str) -> Result<Option<CommandButtonData>, LkError> {
        match self
            .client
            .send_message_result(PendingRpcKind::CommandForHost, |request_id| ClientMessage::CommandForHost {
                request_id,
                host_id: host_id.to_string(),
                command_id: command_id.to_string(),
            })? {
            PendingRpcReply::CommandForHost(command) => Ok(command),
            _ => Err(LkError::unexpected()),
        }
    }

    fn custom_commands_for_host(&self, host_id: &str) -> Result<HashMap<String, configuration::CustomCommandConfig>, LkError> {
        match self
            .client
            .send_message_result(PendingRpcKind::CustomCommandsForHost, |request_id| {
                ClientMessage::CustomCommandsForHost { request_id, host_id: host_id.to_string() }
            })? {
            PendingRpcReply::CustomCommandsForHost(commands) => Ok(commands),
            _ => Err(LkError::unexpected()),
        }
    }

    fn all_host_categories(&self, host_id: &str) -> Result<Vec<String>, LkError> {
        match self
            .client
            .send_message_result(PendingRpcKind::AllHostCategories, |request_id| ClientMessage::AllHostCategories {
                request_id,
                host_id: host_id.to_string(),
            })? {
            PendingRpcReply::AllHostCategories(categories) => Ok(categories),
            _ => Err(LkError::unexpected()),
        }
    }

    fn execute_command(&mut self, host_id: &str, command_id: &str, parameters: &[String]) -> Result<u64, LkError> {
        if *command_id == FileBrowserUpload::get_metadata().module_spec.id
            || *command_id == FileBrowserDownload::get_metadata().module_spec.id
        {
            return self.start_desktop_file_transfer(host_id, command_id, parameters);
        }

        match self
            .client
            .send_message_result(PendingRpcKind::ExecuteCommand, |request_id| ClientMessage::ExecuteCommand {
                request_id,
                host_id: host_id.to_string(),
                command_id: command_id.to_string(),
                parameters: parameters.to_vec(),
            })? {
            PendingRpcReply::ExecuteCommand(id) => Ok(id),
            _ => Err(LkError::unexpected()),
        }
    }

    fn interrupt_invocation(&self, invocation_id: u64) {
        if let Some(interrupt_requested) = self.active_transfers.lock().unwrap().get(&invocation_id) {
            interrupt_requested.store(true, Ordering::SeqCst);
            return;
        }
        if !self.client.is_connected() {
            return;
        }

        if let Err(error) = self
            .client
            .send_message_result(PendingRpcKind::Ack, |request_id| ClientMessage::InterruptInvocation {
                request_id,
                invocation_id,
            })
        {
            ::log::error!("Request failed: {}", error);
        }
    }

    fn verify_host_key(&self, host_id: &str, connector_id: &str, key_id: &str) {
        if let Err(error) = self
            .client
            .send_message_result(PendingRpcKind::Ack, |request_id| ClientMessage::VerifyHostKey {
                request_id,
                host_id: host_id.to_string(),
                connector_id: connector_id.to_string(),
                key_id: key_id.to_string(),
            })
        {
            ::log::error!("Request failed: {}", error);
        }
    }

    fn initialize_host(&mut self, host_id: &str) {
        if let Err(error) = self
            .client
            .send_message_result(PendingRpcKind::Ack, |request_id| ClientMessage::RefreshPlatformInfo {
                request_id,
                host_id: host_id.to_string(),
            })
        {
            ::log::error!("Request failed: {}", error);
        }
    }

    fn initialize_hosts(&mut self) -> Result<Vec<String>, LkError> {
        match self.client.send_message_result(PendingRpcKind::InitializeHosts, |request_id| {
            ClientMessage::RefreshPlatformInfoAll { request_id }
        })? {
            PendingRpcReply::InitializeHosts(host_ids) => Ok(host_ids),
            _ => Err(LkError::unexpected()),
        }
    }

    fn refresh_monitors_for_command(&mut self, host_id: &str, command_id: &str) -> Result<Vec<u64>, LkError> {
        match self
            .client
            .send_message_result(PendingRpcKind::RefreshInvocationIds, |request_id| {
                ClientMessage::RefreshMonitorsForCommand {
                    request_id,
                    host_id: host_id.to_string(),
                    command_id: command_id.to_string(),
                }
            })? {
            PendingRpcReply::RefreshInvocationIds(invocation_ids) => Ok(invocation_ids),
            _ => Err(LkError::unexpected()),
        }
    }

    fn refresh_monitors_of_category(&mut self, host_id: &str, category: &str) -> Result<Vec<u64>, LkError> {
        match self
            .client
            .send_message_result(PendingRpcKind::RefreshInvocationIds, |request_id| {
                ClientMessage::RefreshMonitorsOfCategory {
                    request_id,
                    host_id: host_id.to_string(),
                    category: category.to_string(),
                }
            })? {
            PendingRpcReply::RefreshInvocationIds(invocation_ids) => Ok(invocation_ids),
            _ => Err(LkError::unexpected()),
        }
    }

    fn refresh_certificate_monitors(&mut self) -> Result<Vec<u64>, LkError> {
        match self
            .client
            .send_message_result(PendingRpcKind::RefreshInvocationIds, |request_id| {
                ClientMessage::RefreshCertificateMonitors { request_id }
            })? {
            PendingRpcReply::RefreshInvocationIds(invocation_ids) => Ok(invocation_ids),
            _ => Err(LkError::unexpected()),
        }
    }

    fn resolve_text_editor_path(&mut self, host_id: &str, command_id: &str, parameters: &[String]) -> Result<Option<String>, LkError> {
        match self
            .client
            .send_message_result(PendingRpcKind::ResolveTextEditorPath, |request_id| {
                ClientMessage::ResolveTextEditorPath {
                    request_id,
                    host_id: host_id.to_string(),
                    command_id: command_id.to_string(),
                    parameters: parameters.to_vec(),
                }
            })? {
            PendingRpcReply::ResolveTextEditorPath(path) => Ok(path),
            _ => Err(LkError::unexpected()),
        }
    }

    fn download_editable_file(&mut self, host_id: &str, command_id: &str, remote_file_path: &str) -> Result<(u64, String), LkError> {
        let remote_path = remote_file_path.to_string();
        match self
            .client
            .send_message_result(PendingRpcKind::DownloadEditable, |request_id| ClientMessage::DownloadEditableFile {
                request_id,
                host_id: host_id.to_string(),
                command_id: command_id.to_string(),
                remote_file_path: remote_path.clone(),
            })? {
            PendingRpcReply::DownloadEditable(invocation_id) => Ok((invocation_id, remote_path)),
            _ => Err(LkError::unexpected()),
        }
    }

    fn upload_file(&mut self, host_id: &str, command_id: &str, remote_file_path: &str, force: bool) -> Result<u64, LkError> {
        match self
            .client
            .send_message_result(PendingRpcKind::UploadFromCache, |request_id| ClientMessage::UploadFileFromCache {
                request_id,
                host_id: host_id.to_string(),
                command_id: command_id.to_string(),
                remote_file_path: remote_file_path.to_string(),
                force,
            })? {
            PendingRpcReply::UploadFromCache(id) => Ok(id),
            _ => Err(LkError::unexpected()),
        }
    }

    fn upload_file_from_cache(
        &mut self,
        host_id: &str,
        command_id: &str,
        remote_file_path: &str,
        force: bool,
    ) -> Result<u64, LkError> {
        self.upload_file(host_id, command_id, remote_file_path, force)
    }

    fn write_cached_file(&mut self, host_id: &str, remote_file_path: &str, new_contents: Vec<u8>) -> Result<(), LkError> {
        let host_id = host_id.to_string();
        let remote_file_path = remote_file_path.to_string();
        self.client
            .send_message_result(PendingRpcKind::WriteCachedFile, move |request_id| ClientMessage::WriteCachedFile {
                request_id,
                host_id,
                remote_file_path,
                contents: new_contents,
            })?;
        Ok(())
    }

    fn remove_cached_file(&mut self, host_id: &str, remote_file_path: &str) -> Result<(), LkError> {
        self.client
            .send_message_result(PendingRpcKind::RemoveCachedFile, |request_id| ClientMessage::RemoveCachedFile {
                request_id,
                host_id: host_id.to_string(),
                remote_file_path: remote_file_path.to_string(),
            })?;
        Ok(())
    }

    fn has_cached_file_changed(&self, host_id: &str, remote_file_path: &str, new_contents: &[u8]) -> Result<bool, LkError> {
        let hex = sha256::hash(new_contents);
        match self
            .client
            .send_message_result(PendingRpcKind::HasCachedFileChanged, |request_id| {
                ClientMessage::HasCachedFileChanged {
                    request_id,
                    host_id: host_id.to_string(),
                    remote_file_path: remote_file_path.to_string(),
                    content_hash: hex,
                }
            })? {
            PendingRpcReply::FileChanged(changed) => Ok(changed),
            _ => Err(LkError::unexpected()),
        }
    }

    fn local_backend(&self) -> Option<&dyn LocalBackendApi> {
        Some(self)
    }
}

impl ConfigBackend for RemoteConfigBackend {
    fn get_config(&self) -> Result<(configuration::Configuration, configuration::Hosts, configuration::Groups), LkError> {
        let (main_yml, hosts_yml, groups_yml, config_errors) = match self
            .client
            .send_message_result(PendingRpcKind::Config, |request_id| ClientMessage::GetConfig { request_id })?
        {
            PendingRpcReply::Config {
                main_yml,
                hosts_yml,
                groups_yml,
                config_errors,
            } => (main_yml, hosts_yml, groups_yml, config_errors),
            _ => return Err(LkError::unexpected()),
        };
        let mut main_config: configuration::Configuration = serde_yaml::from_str(&main_yml)?;
        // chart_categories / categories are skip-serialized (app defaults); restore like Configuration::read().
        configuration::Configuration::apply_builtin_display_options(&mut main_config);
        main_config.config_errors = config_errors;
        let mut hosts: configuration::Hosts = serde_yaml::from_str(&hosts_yml)?;
        let groups: configuration::Groups = serde_yaml::from_str(&groups_yml)?;
        // effective is omitted from hosts.yml; recompute so chart monitor lists match local mode.
        for host_config in hosts.hosts.values_mut() {
            host_config.effective = configuration::Configuration::get_effective_group_config(host_config, &groups.groups);
        }
        Ok((main_config, hosts, groups))
    }

    fn update_config(
        &self,
        mut main_config: configuration::Configuration,
        hosts: configuration::Hosts,
        groups: configuration::Groups,
    ) -> Result<(), LkError> {
        // Desktop launch prefs are stored only locally; write defaults so they are not persisted on the core.
        main_config.preferences.text_editor = configuration::INTERNAL.to_string();
        main_config.preferences.terminal = configuration::INTERNAL.to_string();
        main_config.preferences.terminal_args = Vec::new();

        // Desktop-only fields: omit so they are not written to the core config and older cores
        // without those fields still accept the write. Remote core always uses secretsfile.
        let mut main_value = serde_yaml::to_value(&main_config)?;
        if let Some(preferences) = main_value.get_mut("preferences").and_then(|value| value.as_mapping_mut()) {
            preferences.remove(serde_yaml::Value::from("secrets_backend"));
        }
        if let Some(display_options) = main_value.get_mut("display_options").and_then(|value| value.as_mapping_mut()) {
            display_options.remove(serde_yaml::Value::from("auto_expand_categories"));
        }
        if let Some(mapping) = main_value.as_mapping_mut() {
            mapping.remove(serde_yaml::Value::from("news"));
        }
        let main_yml = serde_yaml::to_string(&main_value)?;
        let hosts_yml = serde_yaml::to_string(&hosts)?;
        let groups_yml = serde_yaml::to_string(&groups)?;
        match self
            .client
            .send_message_result(PendingRpcKind::WriteConfig, |request_id| ClientMessage::WriteConfig {
                request_id,
                main_yml,
                hosts_yml,
                groups_yml,
            })
            .map_err(map_remote_config_write_error)?
        {
            PendingRpcReply::WriteConfigOk => Ok(()),
            _ => Err(LkError::unexpected()),
        }
    }

    fn apply_config(&self) -> Result<Vec<String>, LkError> {
        match self
            .client
            .send_message_result(PendingRpcKind::ApplyConfig, |request_id| ClientMessage::ApplyConfig { request_id })?
        {
            PendingRpcReply::ApplyConfig(reset_hosts) => Ok(reset_hosts),
            _ => Err(LkError::unexpected()),
        }
    }

    fn is_remote(&self) -> bool {
        true
    }

    fn store_secret(&self, source_id: &str, module_id: &str, setting_key: &str, secret_value: &str) -> Result<String, LkError> {
        match self
            .client
            .send_message_result(PendingRpcKind::StoreSecret, |request_id| ClientMessage::StoreSecret {
                request_id,
                source_id: source_id.to_string(),
                module_id: module_id.to_string(),
                setting_key: setting_key.to_string(),
                secret_value: secret_value.to_string(),
            })? {
            PendingRpcReply::StoreSecret(placeholder) => Ok(placeholder),
            _ => Err(LkError::unexpected()),
        }
    }

    fn remove_secret(&self, source_id: &str, module_id: &str, setting_key: &str) -> Result<(), LkError> {
        match self
            .client
            .send_message_result(PendingRpcKind::RemoveSecret, |request_id| ClientMessage::RemoveSecret {
                request_id,
                source_id: source_id.to_string(),
                module_id: module_id.to_string(),
                setting_key: setting_key.to_string(),
            })? {
            PendingRpcReply::RemoveSecretOk => Ok(()),
            _ => Err(LkError::unexpected()),
        }
    }
}

impl MetricsBackend for Arc<RemoteCoreClient> {
    fn get_metrics(&mut self, host_id: &str, monitor_id: &str, start_time: i64, end_time: i64) -> Result<u64, LkError> {
        RemoteCoreClient::get_metrics(self, host_id, monitor_id, start_time, end_time)
    }

    fn get_alerts(
        &mut self,
        host_id: &str,
        monitor_id: &str,
        search_text: &str,
        start_time: i64,
        end_time: i64,
    ) -> Result<u64, LkError> {
        RemoteCoreClient::get_alerts(self, host_id, monitor_id, search_text, start_time, end_time)
    }
}
