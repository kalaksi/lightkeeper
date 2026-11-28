/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::HashMap;

use crate::frontend::{HostDisplayData, UIUpdate};
use crate::mcp_access::{EffectiveMcpHost, McpAccessMode};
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

/// Maps an update to recipients using `ownership` (`invocation_id` / chart `request_id` -> `client_id`).
/// `writable_client_id` is the fallback target for confirmations with no living owner (timers, disconnect).
pub fn update_recipients(
    update: &UIUpdate,
    ownership: &HashMap<u64, u64>,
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
                match ownership.get(&invocation_id).copied().or(writable_client_id) {
                    Some(client_id) => UpdateRecipients::Owner(client_id),
                    None => UpdateRecipients::None,
                }
            }
            else if let Some((invocation_id, _)) = data.new_command_result.as_ref() {
                match ownership.get(invocation_id).copied() {
                    Some(client_id) => UpdateRecipients::Owner(client_id),
                    None => UpdateRecipients::None,
                }
            }
            else if let Some((invocation_id, _)) = data.new_monitoring_data.as_ref().filter(|(id, _)| *id != 0) {
                match ownership.get(invocation_id).copied() {
                    Some(client_id) => UpdateRecipients::Owner(client_id),
                    None => UpdateRecipients::All,
                }
            }
            else {
                UpdateRecipients::All
            }
        }
        UIUpdate::Chart(response) => match ownership.get(&response.request_id).copied() {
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
        UIUpdate::Timers { hosts_secs_left, certs_secs_left } => {
            Some(ServerMessage::Timers { hosts_secs_left, certs_secs_left })
        }
        UIUpdate::Chart(response) => Some(ServerMessage::Chart(response)),
        UIUpdate::FatalError() => Some(ServerMessage::error(
            None,
            RemoteErrorCode::Internal,
            "Core runtime crashed",
        )),
        UIUpdate::Stop()
        | UIUpdate::CoreConnectionChanged()
        | UIUpdate::CommandResult(..)
        | UIUpdate::ReplaceHosts(_)
        | UIUpdate::NewsUpdated => None,
    }
}

/// Wire message for one session after role-based filtering. `None` means skip this client.
pub fn server_message_for_session(
    runtime: &CoreRuntime,
    role: SessionRole,
    update: UIUpdate,
) -> Option<ServerMessage> {
    match role {
        SessionRole::Full => server_message_for_update(update),
        SessionRole::Mcp => match update {
            UIUpdate::Timers { .. } => None,
            UIUpdate::Host(data) => {
                let effective = runtime.mcp_effective_for_host(&data.host_state.host.name)?;
                let redacted = redact_host_update_for_mcp(data, &effective)?;
                Some(ServerMessage::HostUpdate(redacted))
            }
            other => server_message_for_update(other),
        },
    }
}

/// Drops Off hosts; strips disallowed monitors/commands and confirmations. Clears invocations
/// (they only carry category, not module id).
pub fn redact_host_update_for_mcp(
    mut data: HostDisplayData,
    effective: &EffectiveMcpHost,
) -> Option<HostDisplayData> {
    if effective.mode == McpAccessMode::Off {
        return None;
    }

    data.confirmation_requests.clear();
    data.new_errors.clear();
    data.host_state
        .monitor_data
        .retain(|monitor_id, _| effective.monitors.contains(monitor_id));
    data.host_state.monitor_invocations.clear();
    data.host_state.command_invocations.clear();

    if let Some((_, ref monitoring)) = data.new_monitoring_data {
        if !effective.monitors.contains(&monitoring.monitor_id) {
            data.new_monitoring_data = None;
        }
    }
    if let Some((_, ref result)) = data.new_command_result {
        if !effective.commands.contains(&result.command_id) {
            data.new_command_result = None;
        }
    }

    Some(data)
}

/// Whether `client_id` should get this update.
pub fn client_should_receive(recipients: &UpdateRecipients, client_id: u64) -> bool {
    match recipients {
        UpdateRecipients::All => true,
        UpdateRecipients::Owner(owner) => *owner == client_id,
        UpdateRecipients::None => false,
    }
}
