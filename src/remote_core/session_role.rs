/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use crate::remote_core::protocol::ClientMessage;

/// Which core socket accepted the client. MCP sessions are restricted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionRole {
    Full,
    Mcp,
}

impl SessionRole {
    pub fn as_str(self) -> &'static str {
        match self {
            SessionRole::Full => "full",
            SessionRole::Mcp => "mcp",
        }
    }

    /// Returns a denial reason when `message` must not run on an MCP session.
    pub fn denial_reason(self, message: &ClientMessage) -> Option<&'static str> {
        if self != SessionRole::Mcp {
            return None;
        }
        match message {
            ClientMessage::VerifyHostKey { .. } => Some("host key approval is not available on MCP sessions"),
            ClientMessage::ResolveTextEditorPath { .. }
            | ClientMessage::DownloadEditableFile { .. }
            | ClientMessage::WriteCachedFile { .. }
            | ClientMessage::RemoveCachedFile { .. }
            | ClientMessage::HasCachedFileChanged { .. }
            | ClientMessage::UploadFileFromCache { .. } => Some("file editing is not available on MCP sessions"),
            ClientMessage::GetConfig { .. } | ClientMessage::WriteConfig { .. } | ClientMessage::ApplyConfig { .. } => {
                Some("configuration is not available on MCP sessions")
            }
            ClientMessage::StoreSecret { .. } | ClientMessage::RemoveSecret { .. } | ClientMessage::SecretStoreAction { .. } => {
                Some("secrets are not available on MCP sessions")
            }
            ClientMessage::TerminalShellPlan { .. }
            | ClientMessage::RemoteEditorShellPlan { .. }
            | ClientMessage::FileTransferPlan { .. } => Some("shell and file-transfer plans are not available on MCP sessions"),
            ClientMessage::CustomCommandsForHost { .. } => Some("GUI custom commands are not available on MCP sessions"),
            ClientMessage::RefreshCertificateMonitors { .. } => Some("certificate monitor refresh is not available on MCP sessions"),
            // Deferred until action-tool step (avoids raw-socket execute of read-class modules).
            ClientMessage::ExecuteCommand { .. } => Some("command execution is not available on MCP sessions yet"),
            _ => None,
        }
    }
}

pub fn client_message_request_id(message: &ClientMessage) -> Option<u64> {
    match message {
        ClientMessage::Connect { .. } | ClientMessage::Disconnect => None,
        ClientMessage::ExecuteCommand { request_id, .. }
        | ClientMessage::CommandsForHost { request_id, .. }
        | ClientMessage::CommandForHost { request_id, .. }
        | ClientMessage::CustomCommandsForHost { request_id, .. }
        | ClientMessage::AllHostCategories { request_id, .. }
        | ClientMessage::VerifyHostKey { request_id, .. }
        | ClientMessage::InterruptInvocation { request_id, .. }
        | ClientMessage::RefreshHostMonitors { request_id, .. }
        | ClientMessage::RefreshPlatformInfo { request_id, .. }
        | ClientMessage::RefreshPlatformInfoAll { request_id, .. }
        | ClientMessage::RefreshMonitorsForCommand { request_id, .. }
        | ClientMessage::RefreshMonitorsOfCategory { request_id, .. }
        | ClientMessage::RefreshCertificateMonitors { request_id, .. }
        | ClientMessage::ResolveTextEditorPath { request_id, .. }
        | ClientMessage::DownloadEditableFile { request_id, .. }
        | ClientMessage::WriteCachedFile { request_id, .. }
        | ClientMessage::RemoveCachedFile { request_id, .. }
        | ClientMessage::HasCachedFileChanged { request_id, .. }
        | ClientMessage::UploadFileFromCache { request_id, .. }
        | ClientMessage::GetConfig { request_id, .. }
        | ClientMessage::WriteConfig { request_id, .. }
        | ClientMessage::ApplyConfig { request_id, .. }
        | ClientMessage::StoreSecret { request_id, .. }
        | ClientMessage::RemoveSecret { request_id, .. }
        | ClientMessage::SecretStoreAction { request_id, .. }
        | ClientMessage::TerminalShellPlan { request_id, .. }
        | ClientMessage::RemoteEditorShellPlan { request_id, .. }
        | ClientMessage::FileTransferPlan { request_id, .. }
        | ClientMessage::GetMetrics { request_id, .. }
        | ClientMessage::GetAlerts { request_id, .. }
        | ClientMessage::GetMcpCapabilities { request_id, .. }
        | ClientMessage::GetMcpHostStatus { request_id, .. } => Some(*request_id),
    }
}
