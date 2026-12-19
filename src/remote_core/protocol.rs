/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::HashMap;
use std::fmt;
use std::io::{self, Read, Write};

use bincode::Options;
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::configuration::CustomCommandConfig;
use crate::frontend::CommandButtonData;
use crate::frontend::InvocationEvent;
use crate::frontend::{DisplayData, HostDisplayData};
use crate::mcp_access::{McpCapabilities, McpHostStatus};
use crate::metrics::lmserver::{LMSResponse, LicenseStatus};
use crate::module::command::internal::filebrowser::download::RsyncSsh;
use crate::secrets_manager::SecretStoreStatus;

/// Protocol semver on the wire as a single `u16` (major + minor, no patch).
/// Major 0 keeps the historical encoding: the u16 value is the minor (19, 20, ...).
/// Major >= 1 uses `(major << 8) | minor`.
pub const PROTOCOL_MAJOR: u8 = 1;
pub const PROTOCOL_MINOR: u8 = 0;
/// Oldest `PROTOCOL_MAJOR` minor the desktop still speaks when downgrading to older cores.
pub const PROTOCOL_MINOR_MIN: u8 = 0;
pub const PROTOCOL_VERSION: u16 = protocol_version(PROTOCOL_MAJOR, PROTOCOL_MINOR);
/// Minor that speaks `SessionAccess` / `ReadOnly` (append-only wire additions).
pub const SESSION_ACCESS_MINOR: u8 = 20;
/// Minor that speaks `ServerMessage::LicenseStatus`.
pub const LICENSE_STATUS_MINOR: u8 = 24;
/// Minor that speaks `ServerMessage::Notification`.
pub const NOTIFICATION_MINOR: u8 = 25;
pub const MAX_FRAME_SIZE: usize = 16 * 1024 * 1024;

pub const fn protocol_version(major: u8, minor: u8) -> u16 {
    if major == 0 {
        minor as u16
    }
    else {
        (major as u16) << 8 | (minor as u16)
    }
}

pub const fn protocol_major(version: u16) -> u8 {
    if version < 256 {
        0
    }
    else {
        (version >> 8) as u8
    }
}

pub const fn protocol_minor(version: u16) -> u8 {
    if version < 256 {
        version as u8
    }
    else {
        (version & 0xff) as u8
    }
}

/// Core accepts a client when major matches and client minor is not newer than the core.
pub const fn is_compatible_client(client_version: u16, server_version: u16) -> bool {
    protocol_major(client_version) == protocol_major(server_version)
        && protocol_minor(client_version) <= protocol_minor(server_version)
}

/// Client accepts a Connect reply when major matches and server minor is in [min_minor, client_minor].
pub const fn is_compatible_server(server_version: u16, client_version: u16, min_minor: u8) -> bool {
    protocol_major(server_version) == protocol_major(client_version)
        && protocol_minor(server_version) <= protocol_minor(client_version)
        && protocol_minor(server_version) >= min_minor
}

/// Wire encoding matching historical `bincode::serialize`/`deserialize` (fixint, little-endian).
/// Frame length enforces `MAX_FRAME_SIZE`. Trailing bytes are rejected via a cursor position check
/// after decode - `Options::with_limit` / `reject_trailing_bytes` corrupt nested HostDisplayData
/// payloads in bincode 1.3.
fn bincode_options() -> impl Options {
    bincode::DefaultOptions::new().with_fixint_encoding().allow_trailing_bytes()
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum RemoteErrorCode {
    Busy = 0,
    UnsupportedVersion = 1,
    InvalidRequest = 2,
    Internal = 3,
    SecretStoreLocked = 4,
    ReadOnly = 5,
}

impl fmt::Display for RemoteErrorCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RemoteErrorCode::Busy => write!(formatter, "busy"),
            RemoteErrorCode::UnsupportedVersion => write!(formatter, "unsupported_version"),
            RemoteErrorCode::InvalidRequest => write!(formatter, "invalid_request"),
            RemoteErrorCode::Internal => write!(formatter, "internal"),
            RemoteErrorCode::SecretStoreLocked => write!(formatter, "secret_store_locked"),
            RemoteErrorCode::ReadOnly => write!(formatter, "read_only"),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub enum ClientMessage {
    Connect {
        protocol_version: u16,
    },
    ExecuteCommand {
        request_id: u64,
        host_id: String,
        command_id: String,
        parameters: Vec<String>,
    },
    CommandsForHost {
        request_id: u64,
        host_id: String,
    },
    CommandForHost {
        request_id: u64,
        host_id: String,
        command_id: String,
    },
    CustomCommandsForHost {
        request_id: u64,
        host_id: String,
    },
    AllHostCategories {
        request_id: u64,
        host_id: String,
    },
    VerifyHostKey {
        request_id: u64,
        host_id: String,
        connector_id: String,
        key_id: String,
    },
    Disconnect,
    InterruptInvocation {
        request_id: u64,
        invocation_id: u64,
    },
    RefreshHostMonitors {
        request_id: u64,
        host_id: String,
    },
    RefreshPlatformInfo {
        request_id: u64,
        host_id: String,
    },
    RefreshPlatformInfoAll {
        request_id: u64,
    },
    RefreshMonitorsForCommand {
        request_id: u64,
        host_id: String,
        command_id: String,
    },
    RefreshMonitorsOfCategory {
        request_id: u64,
        host_id: String,
        category: String,
    },
    RefreshCertificateMonitors {
        request_id: u64,
    },
    ResolveTextEditorPath {
        request_id: u64,
        host_id: String,
        command_id: String,
        parameters: Vec<String>,
    },
    DownloadEditableFile {
        request_id: u64,
        host_id: String,
        command_id: String,
        remote_file_path: String,
    },
    WriteCachedFile {
        request_id: u64,
        host_id: String,
        remote_file_path: String,
        contents: Vec<u8>,
    },
    RemoveCachedFile {
        request_id: u64,
        host_id: String,
        remote_file_path: String,
    },
    HasCachedFileChanged {
        request_id: u64,
        host_id: String,
        remote_file_path: String,
        content_hash: String,
    },
    UploadFileFromCache {
        request_id: u64,
        host_id: String,
        command_id: String,
        remote_file_path: String,
        #[serde(default)]
        force: bool,
    },
    GetConfig {
        request_id: u64,
    },
    WriteConfig {
        request_id: u64,
        main_yml: String,
        hosts_yml: String,
        groups_yml: String,
    },
    /// Applies configuration on disk to the running managers, like local reload.
    ApplyConfig {
        request_id: u64,
    },
    StoreSecret {
        request_id: u64,
        source_id: String,
        module_id: String,
        setting_key: String,
        secret_value: String,
    },
    RemoveSecret {
        request_id: u64,
        source_id: String,
        module_id: String,
        setting_key: String,
    },
    SecretStoreAction {
        request_id: u64,
        action: SecretStoreAction,
    },
    /// Returns data for an interactive terminal. The desktop builds the shell command itself.
    TerminalShellPlan {
        request_id: u64,
        host_id: String,
        command_id: String,
        parameters: Vec<String>,
    },
    /// Returns data for a remote-file editor. The desktop builds the shell command itself.
    RemoteEditorShellPlan {
        request_id: u64,
        host_id: String,
        remote_file_path: String,
    },
    /// Returns data for file-browser upload/download. The desktop builds the rsync command itself (nested SSH via core).
    FileTransferPlan {
        request_id: u64,
        host_id: String,
        command_id: String,
        remote_path: String,
    },
    GetMetrics {
        request_id: u64,
        host_id: String,
        monitor_id: String,
        start_time: i64,
        end_time: i64,
    },
    GetAlerts {
        request_id: u64,
        host_id: String,
        monitor_id: String,
        search_text: String,
        start_time: i64,
        end_time: i64,
    },
    /// Filtered MCP capability view (hosts / monitors / commands). Prefer over GetConfig on MCP sessions.
    GetMcpCapabilities {
        request_id: u64,
    },
    /// Compact live status for one MCP-exposed host (monitors filtered by policy).
    GetMcpHostStatus {
        request_id: u64,
        host_id: String,
    },
}

#[derive(Clone, Serialize, Deserialize)]
pub enum ServerMessage {
    // TODO(next major): fold SessionAccess.writable into Connect (field add breaks minor compat).
    Connect {
        protocol_version: u16,
        secret_store_status: SecretStoreStatus,
    },
    ExecuteCommand {
        request_id: u64,
        invocation_id: u64,
    },
    CommandsForHost {
        request_id: u64,
        host_id: String,
        commands: HashMap<String, CommandButtonData>,
    },
    CommandForHost {
        request_id: u64,
        host_id: String,
        command_id: String,
        command: Option<CommandButtonData>,
    },
    CustomCommandsForHost {
        request_id: u64,
        host_id: String,
        commands: HashMap<String, CustomCommandConfig>,
    },
    AllHostCategories {
        request_id: u64,
        host_id: String,
        categories: Vec<String>,
    },
    InitialState(DisplayData),
    HostUpdate(HostDisplayData),
    /// Seconds left on core-owned refresh timers. 0 means the trigger is due (or inactive).
    Timers {
        hosts_secs_left: u64,
        certs_secs_left: u64,
    },
    Chart(LMSResponse),
    MetricsQuery {
        request_id: u64,
        invocation_id: u64,
    },
    Error {
        request_id: Option<u64>,
        code: RemoteErrorCode,
        message: String,
    },
    RefreshInvocationIds {
        request_id: u64,
        invocation_ids: Vec<u64>,
    },
    InitializeHostsResult {
        request_id: u64,
        host_ids: Vec<String>,
    },
    ResolveTextEditorPath {
        request_id: u64,
        path: Option<String>,
    },
    DownloadEditableFileResult {
        request_id: u64,
        invocation_id: u64,
    },
    WriteCachedFileResult {
        request_id: u64,
    },
    RemoveCachedFileResult {
        request_id: u64,
    },
    HasCachedFileChangedResult {
        request_id: u64,
        changed: bool,
    },
    UploadFileFromCacheResult {
        request_id: u64,
        invocation_id: u64,
    },
    Config {
        request_id: u64,
        main_yml: String,
        hosts_yml: String,
        groups_yml: String,
        config_errors: Vec<String>,
    },
    WriteConfigOk {
        request_id: u64,
    },
    /// Hosts whose state was reset, like local reload. GUI refreshes only the shown host right away.
    ApplyConfigResult {
        request_id: u64,
        reset_hosts: Vec<String>,
    },
    StoreSecretResult {
        request_id: u64,
        placeholder: String,
    },
    RemoveSecretResult {
        request_id: u64,
    },
    SecretStoreActionResult {
        request_id: u64,
        status: SecretStoreStatus,
    },
    Ack {
        request_id: u64,
    },
    RemoteShellPlanResult {
        request_id: u64,
        plan: RemoteShellPlan,
    },
    FileTransferPlanResult {
        request_id: u64,
        plan: FileTransferPlan,
    },
    /// First GUI is writable; later GUIs are read-only observers (`SESSION_ACCESS_MINOR`+).
    /// Separate from Connect so minor 19 stays wire-compatible; drop after next major folds it in.
    SessionAccess {
        writable: bool,
    },
    McpCapabilities {
        request_id: u64,
        capabilities: McpCapabilities,
    },
    McpHostStatus {
        request_id: u64,
        status: McpHostStatus,
    },
    /// Compact owned invocation result for MCP (GUI still uses `HostUpdate`; may migrate later).
    InvocationEvent(InvocationEvent),
    /// License status and expiry as reported by lmserver (`LICENSE_STATUS_MINOR`+). Sent on connect and on change.
    LicenseStatus {
        status: LicenseStatus,
        expiry: i64,
    },
    /// Desktop notification fan-out (`NOTIFICATION_MINOR`+). Append-only so older minors keep prior discriminants.
    Notification {
        title: String,
        body: String,
    },
}

/// Core-provided data for a desktop-owned interactive shell/editor command.
/// Only plain data is sent so the desktop builds (and validates) all commands itself.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct RemoteShellPlan {
    /// Kept for wire compatibility. Formerly ran `bash -c` on the core host; desktop now rejects plans setting it.
    // TODO: remove when PROTOCOL_MINOR_MIN moves past 19.
    pub local_on_core: bool,
    pub address: String,
    pub ssh: RsyncSsh,
    /// When set with no private key, desktop uses IdentitiesOnly + this agent public key path.
    pub agent_public_key_path: Option<String>,
    /// `SSH_AUTH_SOCK` value for `-o IdentityAgent=` (core-local when nested through SSH).
    pub identity_agent: Option<String>,
    pub allocate_tty: bool,
    /// Argv after the host destination.
    pub remote_command: Vec<String>,
}

/// Intentionally not `Debug` so passphrases can't end up in logs.
#[derive(Clone, Serialize, Deserialize)]
pub enum SecretStoreAction {
    Unlock {
        passphrase: String,
    },
    Protect {
        passphrase: String,
    },
    ChangePassphrase {
        old_passphrase: String,
        new_passphrase: String,
    },
    Unprotect {
        passphrase: String,
    },
    /// Empty passphrase leaves the new key unencrypted.
    Initialize {
        passphrase: String,
    },
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum FileTransferDirection {
    Upload,
    Download,
}

/// Core-provided data for a desktop-owned rsync transfer. Local paths stay on the desktop.
/// Only plain data is sent so that the desktop builds (and validates) all commands itself.
/// `ssh` describes the inner ssh (managed-host hop) that the desktop nests through the core.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct FileTransferPlan {
    pub invocation_id: u64,
    pub direction: FileTransferDirection,
    pub address: String,
    pub remote_path: String,
    pub ssh: RsyncSsh,
    pub use_sudo_rsync: bool,
}

impl ServerMessage {
    pub fn error(request_id: Option<u64>, code: RemoteErrorCode, message: impl ToString) -> Self {
        ServerMessage::Error {
            request_id,
            code,
            message: message.to_string(),
        }
    }
}

pub fn read_message<T: DeserializeOwned, Reader: Read>(reader: &mut Reader) -> io::Result<T> {
    let mut length_buffer = [0_u8; 4];
    reader.read_exact(&mut length_buffer)?;

    let message_length = u32::from_be_bytes(length_buffer) as usize;
    if message_length == 0 || message_length > MAX_FRAME_SIZE {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "Invalid frame length"));
    }

    let mut message_buffer = vec![0_u8; message_length];
    reader.read_exact(&mut message_buffer)?;

    let mut cursor = io::Cursor::new(message_buffer.as_slice());
    let message = bincode_options()
        .deserialize_from(&mut cursor)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?;
    if cursor.position() as usize != message_buffer.len() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "trailing bytes in frame"));
    }
    Ok(message)
}

pub fn write_message<T: Serialize, Writer: Write>(writer: &mut Writer, message: &T) -> io::Result<()> {
    let serialized = bincode_options()
        .serialize(message)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?;

    if serialized.len() > MAX_FRAME_SIZE {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "Message is too large"));
    }

    writer.write_all(&(serialized.len() as u32).to_be_bytes())?;
    writer.write_all(&serialized)?;
    writer.flush()?;
    Ok(())
}
