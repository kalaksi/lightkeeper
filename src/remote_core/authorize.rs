/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::HashMap;

use crate::remote_core::protocol::{ClientMessage, RemoteErrorCode, SecretStoreAction};
use crate::remote_core::runtime::CoreRuntime;
use crate::remote_core::session_role::SessionRole;

const GUI_READ_ONLY_DETAIL: &str = "This core connection has read-only config. Another client holds write access.";
const MAX_MCP_QUERY_RANGE_SECS: i64 = 31 * 86400;

pub struct AuthorizeDenial {
    pub code: RemoteErrorCode,
    pub detail: String,
}

/// Single entry point before dispatch. Full sessions: observers may query, refresh, execute, interrupt,
/// and unlock the secret store; config and other secret-store changes need writable. MCP uses policy.
pub fn authorize(
    runtime: &CoreRuntime,
    role: SessionRole,
    client_id: u64,
    writable: bool,
    invocation_ownership: &HashMap<u64, u64>,
    message: &ClientMessage,
) -> Result<(), AuthorizeDenial> {
    match role {
        SessionRole::Full => authorize_full(writable, message),
        SessionRole::Mcp => authorize_mcp(runtime, client_id, invocation_ownership, message),
    }
}

fn authorize_full(writable: bool, message: &ClientMessage) -> Result<(), AuthorizeDenial> {
    // Observer GUIs may query, refresh, execute commands, interrupt any invocation, and unlock the secret store.
    // Config, other secrets, editor cache, and notification tests stay on the writable session.
    if !writable && client_message_is_mutating(message) {
        return Err(AuthorizeDenial {
            code: RemoteErrorCode::ReadOnly,
            detail: GUI_READ_ONLY_DETAIL.to_string(),
        });
    }
    Ok(())
}

fn authorize_mcp(
    runtime: &CoreRuntime,
    client_id: u64,
    invocation_ownership: &HashMap<u64, u64>,
    message: &ClientMessage,
) -> Result<(), AuthorizeDenial> {
    if let Some(reason) = SessionRole::Mcp.denial_reason(message) {
        return Err(invalid_request(reason));
    }

    match message {
        ClientMessage::Connect { .. } | ClientMessage::Disconnect => Ok(()),
        ClientMessage::CommandsForHost { host_id, .. }
        | ClientMessage::AllHostCategories { host_id, .. }
        | ClientMessage::RefreshHostMonitors { host_id, .. }
        | ClientMessage::RefreshPlatformInfo { host_id, .. }
        | ClientMessage::RefreshMonitorsOfCategory { host_id, .. }
        | ClientMessage::GetMcpHostStatus { host_id, .. } => require_mcp_host(runtime, host_id),
        ClientMessage::CommandForHost { host_id, command_id, .. }
        | ClientMessage::RefreshMonitorsForCommand { host_id, command_id, .. } => require_mcp_command(runtime, host_id, command_id),
        ClientMessage::ExecuteCommand { host_id, command_id, parameters, .. } => {
            require_mcp_command(runtime, host_id, command_id)?;
            if !runtime.mcp_command_parameters_allowed(host_id, command_id, parameters) {
                return Err(invalid_request(format!("invalid parameters for command '{command_id}'")));
            }
            Ok(())
        }
        ClientMessage::InterruptInvocation { invocation_id, .. } => match invocation_ownership.get(invocation_id) {
            Some(owner) if *owner == client_id => Ok(()),
            _ => Err(invalid_request("MCP sessions may only interrupt their own invocations")),
        },
        ClientMessage::RefreshPlatformInfoAll { .. } | ClientMessage::GetMcpCapabilities { .. } => Ok(()),
        ClientMessage::GetMetrics {
            host_id,
            monitor_id,
            start_time,
            end_time,
            ..
        } => {
            require_mcp_query_range(*start_time, *end_time)?;
            require_mcp_monitor(runtime, host_id, monitor_id)
        }
        ClientMessage::GetAlerts {
            host_id,
            monitor_id,
            start_time,
            end_time,
            ..
        } => {
            require_mcp_query_range(*start_time, *end_time)?;
            if host_id.is_empty() {
                // Cross-host query (get_all_alerts). Chart path filters to effective MCP monitors.
                if !runtime.mcp_policy.enabled {
                    Err(invalid_request("MCP access is disabled"))
                }
                else {
                    Ok(())
                }
            }
            else if monitor_id.is_empty() {
                require_mcp_host(runtime, host_id)
            }
            else {
                require_mcp_monitor(runtime, host_id, monitor_id)
            }
        }
        // GUI-only: denial_reason above already returned. Keep arms for exhaustiveness.
        ClientMessage::VerifyHostKey { .. }
        | ClientMessage::CustomCommandsForHost { .. }
        | ClientMessage::RefreshCertificateMonitors { .. }
        | ClientMessage::ResolveTextEditorPath { .. }
        | ClientMessage::DownloadEditableFile { .. }
        | ClientMessage::WriteCachedFile { .. }
        | ClientMessage::RemoveCachedFile { .. }
        | ClientMessage::HasCachedFileChanged { .. }
        | ClientMessage::UploadFileFromCache { .. }
        | ClientMessage::GetConfig { .. }
        | ClientMessage::WriteConfig { .. }
        | ClientMessage::ApplyConfig { .. }
        | ClientMessage::StoreSecret { .. }
        | ClientMessage::RemoveSecret { .. }
        | ClientMessage::SecretStoreAction { .. }
        | ClientMessage::TerminalShellPlan { .. }
        | ClientMessage::RemoteEditorShellPlan { .. }
        | ClientMessage::FileTransferPlan { .. }
        | ClientMessage::TestNotification { .. } => Err(invalid_request(
            SessionRole::Mcp.denial_reason(message).unwrap_or("not available on MCP sessions"),
        )),
    }
}

fn require_mcp_host(runtime: &CoreRuntime, host_id: &str) -> Result<(), AuthorizeDenial> {
    if !runtime.mcp_policy.enabled {
        return Err(invalid_request("MCP access is disabled"));
    }
    if !runtime.mcp_host_allowed(host_id) {
        // Same wording for Off and unknown so probing cannot reveal host existence.
        return Err(invalid_request(format!("host '{host_id}' is not available over MCP")));
    }
    Ok(())
}

fn require_mcp_command(runtime: &CoreRuntime, host_id: &str, command_id: &str) -> Result<(), AuthorizeDenial> {
    if command_id == "_custom-command" {
        return Err(invalid_request("GUI custom commands are not available on MCP sessions"));
    }
    require_mcp_host(runtime, host_id)?;
    if !runtime.mcp_command_allowed(host_id, command_id) {
        return Err(invalid_request(format!(
            "command '{command_id}' is not allowed for host '{host_id}' over MCP"
        )));
    }
    Ok(())
}

fn require_mcp_monitor(runtime: &CoreRuntime, host_id: &str, monitor_id: &str) -> Result<(), AuthorizeDenial> {
    require_mcp_host(runtime, host_id)?;
    if !runtime.mcp_monitor_allowed(host_id, monitor_id) {
        return Err(invalid_request(format!(
            "monitor '{monitor_id}' is not allowed for host '{host_id}' over MCP"
        )));
    }
    Ok(())
}

fn require_mcp_query_range(start_time: i64, end_time: i64) -> Result<(), AuthorizeDenial> {
    if end_time < start_time || end_time.saturating_sub(start_time) > MAX_MCP_QUERY_RANGE_SECS {
        return Err(invalid_request(format!(
            "query range must be between 0 and {} days",
            MAX_MCP_QUERY_RANGE_SECS / 86400
        )));
    }
    Ok(())
}

fn invalid_request(detail: impl Into<String>) -> AuthorizeDenial {
    AuthorizeDenial {
        code: RemoteErrorCode::InvalidRequest,
        detail: detail.into(),
    }
}

fn client_message_is_mutating(message: &ClientMessage) -> bool {
    match message {
        ClientMessage::Disconnect
        | ClientMessage::Connect { .. }
        | ClientMessage::CommandsForHost { .. }
        | ClientMessage::CommandForHost { .. }
        | ClientMessage::CustomCommandsForHost { .. }
        | ClientMessage::AllHostCategories { .. }
        | ClientMessage::GetConfig { .. }
        | ClientMessage::GetMetrics { .. }
        | ClientMessage::GetAlerts { .. }
        | ClientMessage::GetMcpCapabilities { .. }
        | ClientMessage::GetMcpHostStatus { .. }
        | ClientMessage::RefreshHostMonitors { .. }
        | ClientMessage::RefreshPlatformInfo { .. }
        | ClientMessage::RefreshPlatformInfoAll { .. }
        | ClientMessage::RefreshMonitorsForCommand { .. }
        | ClientMessage::RefreshMonitorsOfCategory { .. }
        | ClientMessage::RefreshCertificateMonitors { .. }
        | ClientMessage::ExecuteCommand { .. }
        | ClientMessage::InterruptInvocation { .. }
        | ClientMessage::SecretStoreAction {
            action: SecretStoreAction::Unlock { .. }, ..
        }
        | ClientMessage::TerminalShellPlan { .. }
        | ClientMessage::RemoteEditorShellPlan { .. }
        | ClientMessage::FileTransferPlan { .. }
        | ClientMessage::ResolveTextEditorPath { .. }
        | ClientMessage::HasCachedFileChanged { .. }
        | ClientMessage::VerifyHostKey { .. } => false,
        ClientMessage::DownloadEditableFile { .. }
        | ClientMessage::WriteCachedFile { .. }
        | ClientMessage::RemoveCachedFile { .. }
        | ClientMessage::UploadFileFromCache { .. }
        | ClientMessage::WriteConfig { .. }
        | ClientMessage::ApplyConfig { .. }
        | ClientMessage::StoreSecret { .. }
        | ClientMessage::RemoveSecret { .. }
        | ClientMessage::SecretStoreAction { .. }
        | ClientMessage::TestNotification { .. } => true,
    }
}
