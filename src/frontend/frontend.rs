/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::HashMap;
use serde::{Serialize, Deserialize};

use crate::enums::HostStatus;
use crate::host::Host;
use crate::host::HostState;
use crate::metrics::lmserver;
use crate::module::command::CommandResult;
use crate::module::monitoring::MonitoringData;
use crate::utils::ErrorMessage;

use super::DisplayOptions;

#[derive(Default, Clone, Serialize, Deserialize)]
pub struct CommandButtonData {
    pub command_id: String,
    pub command_params: Vec<String>,
    pub display_options: DisplayOptions,
}

impl CommandButtonData {
    pub fn new(command_id: String, mut display_options: DisplayOptions) -> Self {
        // Append "..." to tooltip for commands that require input or confirmation.
        if !display_options.user_parameters.is_empty() || !display_options.confirmation_text.is_empty() {
            display_options.display_text.push_str("...");
        }

        CommandButtonData {
            command_id: command_id,
            command_params: Vec::new(),
            display_options: display_options,
        }
    }
}


#[derive(Clone)]
pub enum UIUpdate {
    Host(HostDisplayData),
    /// Shared completion/result event (MCP wire today; GUI may migrate later).
    InvocationEvent(InvocationEvent),
    /// Full host list from remote core after connect or config update (replaces, does not merge).
    ReplaceHosts(DisplayData),
    Chart(lmserver::LMSResponse),
    /// License status and expiry as reported by lmserver. See `lmserver::LMSServerResponse`.
    LicenseStatus(lmserver::LicenseStatus, i64),
    /// Result for an invocation that runs on the desktop instead of the core (e.g. remote core file transfers).
    CommandResult(u64, CommandResult),
    /// Seconds left on core-owned refresh timers. 0 means the trigger is due (or inactive).
    Timers {
        hosts_secs_left: u64,
        certs_secs_left: u64,
    },
    /// Status-bar news feed items were refreshed.
    NewsUpdated,
    /// Desktop tray bubble from NotificationService (GUI displays; does not re-enter the service).
    Notification {
        title: String,
        body: String,
    },
    /// Current outbound delivery failures, one entry per destination.
    NotificationDeliveryFailures {
        failures: Vec<NotificationDeliveryFailure>,
    },
    CoreConnectionChanged(),
    FatalError(),
    Stop(),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NotificationDeliveryFailure {
    pub destination: String,
    pub message: String,
}

/// Compact invocation result both MCP and (later) GUI can consume without full `HostDisplayData`.
#[derive(Clone, Serialize, Deserialize)]
pub enum InvocationEvent {
    Monitor {
        invocation_id: u64,
        host_id: String,
        data: MonitoringData,
    },
    Command {
        invocation_id: u64,
        host_id: String,
        result: CommandResult,
    },
    /// Finished without monitor/command payload (errors and/or internal modules such as platform info).
    Finished {
        invocation_id: u64,
        host_id: String,
        errors: Vec<ErrorMessage>,
    },
}

impl InvocationEvent {
    pub fn invocation_id(&self) -> u64 {
        match self {
            InvocationEvent::Monitor { invocation_id, .. }
            | InvocationEvent::Command { invocation_id, .. }
            | InvocationEvent::Finished { invocation_id, .. } => *invocation_id,
        }
    }
}

impl Default for UIUpdate {
    fn default() -> Self {
        UIUpdate::Stop()
    }
}

#[derive(Default, Clone, Serialize, Deserialize)]
pub struct DisplayData {
    // Key is host name.
    pub hosts: HashMap<String, HostDisplayData>,
    pub all_monitor_names: Vec<String>,
    pub table_headers: Vec<String>,
}

impl DisplayData {
    pub fn new() -> Self {
        DisplayData {
            hosts: HashMap::new(),
            // To help creating tables.
            all_monitor_names: Vec::new(),
            table_headers: Vec::new(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct HostDisplayData {
    pub host_state: HostState,
    pub new_monitoring_data: Option<(u64, MonitoringData)>,
    pub new_command_result: Option<(u64, CommandResult)>,
    pub new_errors: Vec<ErrorMessage>,
    /// Yes-no questions for the user, e.g. host key verification or overwriting a changed remote file.
    /// Commands can already request (more diverse) user input so they don't use this.
    pub confirmation_requests: Vec<ConfirmationRequest>,
}

impl Default for HostDisplayData {
    fn default() -> Self {
        HostDisplayData {
            host_state: HostState {
                host: Host::default(),
                status: HostStatus::default(),
                just_initialized: false,
                is_initialized: false,
                monitor_data: HashMap::new(),
                monitor_invocations: HashMap::new(),
                command_invocations: HashMap::new(),
            },
            new_monitoring_data: None,
            new_command_result: None,
            new_errors: Vec::new(),
            confirmation_requests: Vec::new(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ConfirmationRequest {
    /// Error kind that caused the request, e.g. "HostKeyNotVerified" or "RemoteFileChanged".
    pub kind: String,
    pub invocation_id: u64,
    pub source_id: String,
    pub message: String,
    /// Kind-specific value, e.g. key fingerprint for host key verification.
    pub parameter: String,
}