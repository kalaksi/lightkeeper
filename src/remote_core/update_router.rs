/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::HashMap;

use crate::frontend::{HostDisplayData, InvocationEvent, UIUpdate};
use crate::remote_core::protocol::{RemoteErrorCode, ServerMessage};
use crate::remote_core::runtime::CoreRuntime;
use crate::remote_core::session_role::SessionRole;

/// Max UTF-8 bytes of `CommandResult.message` forwarded to MCP sessions.
pub const MCP_COMMAND_MESSAGE_MAX_BYTES: usize = 64 * 1024;

/// Which connected clients should receive a UI update.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateRecipients {
    /// Host state, timers, monitor results, fatal errors.
    All,
    /// Command / chart / confirmation tied to an owned invocation.
    Owner(u64),
    /// No wire message (local-only UIUpdate variants, or private with no owner).
    None,
}

/// Host snapshot for clients that must not receive another session's command output.
pub fn host_update_without_private_command_data(mut data: HostDisplayData) -> HostDisplayData {
    data.new_command_result = None;
    data.new_errors.clear();
    data.confirmation_requests.clear();
    data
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
        UIUpdate::Timers { .. }
        | UIUpdate::LicenseStatus(..)
        | UIUpdate::FatalError()
        | UIUpdate::Notification { .. }
        | UIUpdate::NotificationDeliveryFailures { .. } => UpdateRecipients::All,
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
        UIUpdate::Notification { title, body } => Some(ServerMessage::Notification { title, body }),
        UIUpdate::NotificationDeliveryFailures { failures } => Some(ServerMessage::NotificationDeliveryFailures { failures }),
        UIUpdate::Timers { hosts_secs_left, certs_secs_left } => Some(ServerMessage::Timers { hosts_secs_left, certs_secs_left }),
        UIUpdate::Chart(response) => Some(ServerMessage::Chart(response)),
        UIUpdate::LicenseStatus(status, expiry) => Some(ServerMessage::LicenseStatus { status, expiry }),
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
            UIUpdate::Timers { .. }
            | UIUpdate::LicenseStatus(..)
            | UIUpdate::Notification { .. }
            | UIUpdate::NotificationDeliveryFailures { .. } => None,
            UIUpdate::InvocationEvent(mut event) => {
                // Owner-only routing already applies; authorize gated the start. Always deliver
                // completions (including after mid-flight policy changes) so waiters cannot hang.
                truncate_mcp_command_message(&mut event);
                Some(ServerMessage::InvocationEvent(event))
            }
            // MCP never receives HostDisplayData; completions arrive as InvocationEvent.
            UIUpdate::Host(_) => None,
            UIUpdate::Chart(mut response) => {
                response
                    .alerts
                    .retain(|alert| runtime.mcp_monitor_allowed(alert.host_id.as_str(), alert.monitor_id.as_str()));
                Some(ServerMessage::Chart(response))
            }
            other => server_message_for_update(other),
        },
    }
}

fn truncate_mcp_command_message(event: &mut InvocationEvent) {
    let InvocationEvent::Command { result, .. } = event
    else {
        return;
    };
    truncate_mcp_text(&mut result.message);
    truncate_mcp_text(&mut result.error);
}

fn truncate_mcp_text(text: &mut String) {
    if text.len() <= MCP_COMMAND_MESSAGE_MAX_BYTES {
        return;
    }
    let mut end = MCP_COMMAND_MESSAGE_MAX_BYTES;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text.push_str("\n... truncated");
}

/// Whether `client_id` should get this update.
pub fn client_should_receive(recipients: &UpdateRecipients, client_id: u64) -> bool {
    match recipients {
        UpdateRecipients::All => true,
        UpdateRecipients::Owner(owner) => *owner == client_id,
        UpdateRecipients::None => false,
    }
}
