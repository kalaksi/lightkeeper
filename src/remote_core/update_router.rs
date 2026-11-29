/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::HashMap;

use crate::frontend::{InvocationEvent, UIUpdate};
use crate::mcp_access::McpAccessMode;
use crate::remote_core::protocol::{RemoteErrorCode, ServerMessage};
use crate::remote_core::runtime::CoreRuntime;
use crate::remote_core::session_role::SessionRole;

/// Which connected clients should receive a UI update.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateRecipients {
    /// Host state, timers, scheduled monitors, fatal errors.
    All,
    /// Command / refresh / chart / confirmation tied to an owned invocation.
    Owner(u64),
    /// No wire message (local-only UIUpdate variants, or private with no owner).
    None,
}

/// Maps an update to recipients. Invocation ids and chart ids use separate ownership maps.
/// `writable_client_id` is the fallback target for confirmations with no living owner.
pub fn update_recipients(
    update: &UIUpdate,
    invocation_ownership: &HashMap<u64, u64>,
    chart_ownership: &HashMap<u64, u64>,
    writable_client_id: Option<u64>,
) -> UpdateRecipients {
    match update {
        UIUpdate::Host(data) => {
            if let Some(invocation_id) = data
                .confirmation_requests
                .first()
                .map(|request| request.invocation_id)
                .filter(|id| *id != 0)
            {
                match invocation_ownership.get(&invocation_id).copied().or(writable_client_id) {
                    Some(client_id) => UpdateRecipients::Owner(client_id),
                    None => UpdateRecipients::None,
                }
            }
            else if let Some((invocation_id, _)) = data.new_command_result.as_ref() {
                match invocation_ownership.get(invocation_id).copied() {
                    Some(client_id) => UpdateRecipients::Owner(client_id),
                    None => UpdateRecipients::None,
                }
            }
            else if let Some((invocation_id, _)) = data.new_monitoring_data.as_ref().filter(|(id, _)| *id != 0) {
                match invocation_ownership.get(invocation_id).copied() {
                    Some(client_id) => UpdateRecipients::Owner(client_id),
                    None => UpdateRecipients::All,
                }
            }
            else {
                UpdateRecipients::All
            }
        }
        // Only the session that started the work waits on completion (unowned scheduled work: drop).
        UIUpdate::InvocationEvent(event) => match invocation_ownership.get(&event.invocation_id()).copied() {
            Some(client_id) => UpdateRecipients::Owner(client_id),
            None => UpdateRecipients::None,
        },
        UIUpdate::Chart(response) => match chart_ownership.get(&response.request_id).copied() {
            Some(client_id) => UpdateRecipients::Owner(client_id),
            None => UpdateRecipients::None,
        },
        UIUpdate::Timers { .. } | UIUpdate::FatalError() => UpdateRecipients::All,
        UIUpdate::Stop()
        | UIUpdate::CoreConnectionChanged()
        | UIUpdate::CommandResult(..)
        | UIUpdate::ReplaceHosts(_)
        | UIUpdate::NewsUpdated => UpdateRecipients::None,
    }
}

pub fn server_message_for_update(update: UIUpdate) -> Option<ServerMessage> {
    match update {
        UIUpdate::Host(host_update) => Some(ServerMessage::HostUpdate(host_update)),
        UIUpdate::InvocationEvent(event) => Some(ServerMessage::InvocationEvent(event)),
        UIUpdate::Timers { hosts_secs_left, certs_secs_left } => Some(ServerMessage::Timers { hosts_secs_left, certs_secs_left }),
        UIUpdate::Chart(response) => Some(ServerMessage::Chart(response)),
        UIUpdate::FatalError() => Some(ServerMessage::error(None, RemoteErrorCode::Internal, "Core runtime crashed")),
        UIUpdate::Stop()
        | UIUpdate::CoreConnectionChanged()
        | UIUpdate::CommandResult(..)
        | UIUpdate::ReplaceHosts(_)
        | UIUpdate::NewsUpdated => None,
    }
}

/// Wire message for one session after role-based filtering. `None` means skip this client.
pub fn server_message_for_session(runtime: &CoreRuntime, role: SessionRole, update: UIUpdate) -> Option<ServerMessage> {
    match role {
        SessionRole::Full => match update {
            // GUI keeps HostUpdate for results/state; InvocationEvent is for MCP until GUI migrates.
            UIUpdate::InvocationEvent(_) => None,
            other => server_message_for_update(other),
        },
        SessionRole::Mcp => match update {
            UIUpdate::Timers { .. } => None,
            UIUpdate::InvocationEvent(event) => {
                if !mcp_invocation_event_allowed(runtime, &event) {
                    return None;
                }
                Some(ServerMessage::InvocationEvent(event))
            }
            // MCP never receives HostDisplayData; completions arrive as InvocationEvent.
            UIUpdate::Host(_) => None,
            UIUpdate::Chart(mut response) => {
                response
                    .alerts
                    .retain(|alert| mcp_alert_allowed(runtime, alert.host_id.as_str(), alert.monitor_id.as_str()));
                Some(ServerMessage::Chart(response))
            }
            other => server_message_for_update(other),
        },
    }
}

fn mcp_alert_allowed(runtime: &CoreRuntime, host_id: &str, monitor_id: &str) -> bool {
    match runtime.mcp_effective_for_host(host_id) {
        Some(effective) if effective.mode != McpAccessMode::Off => effective.monitors.contains(monitor_id),
        _ => false,
    }
}

fn mcp_invocation_event_allowed(runtime: &CoreRuntime, event: &InvocationEvent) -> bool {
    match event {
        InvocationEvent::Monitor { host_id, data, .. } => {
            match runtime.mcp_effective_for_host(host_id) {
                Some(effective) if effective.mode != McpAccessMode::Off => {
                    effective.monitors.contains(&data.monitor_id)
                }
                _ => false,
            }
        }
        InvocationEvent::Command { host_id, result, .. } => {
            match runtime.mcp_effective_for_host(host_id) {
                Some(effective) if effective.mode != McpAccessMode::Off => {
                    effective.commands.contains(&result.command_id)
                }
                _ => false,
            }
        }
        InvocationEvent::Finished { host_id, .. } => {
            runtime.mcp_effective_for_host(host_id).is_some_and(|effective| effective.mode != McpAccessMode::Off)
        }
    }
}

/// Whether `client_id` should get this update.
pub fn client_should_receive(recipients: &UpdateRecipients, client_id: u64) -> bool {
    match recipients {
        UpdateRecipients::All => true,
        UpdateRecipients::Owner(owner) => *owner == client_id,
        UpdateRecipients::None => false,
    }
}
