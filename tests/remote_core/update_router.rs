/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::{BTreeSet, HashMap};

use lightkeeper::frontend::{ConfirmationRequest, DisplayOptions, HostDisplayData, UIUpdate};
use lightkeeper::mcp_access::{EffectiveMcpHost, McpAccessMode, McpModulesMode};
use lightkeeper::metrics::lmserver::LMSResponse;
use lightkeeper::module::command::CommandResult;
use lightkeeper::module::monitoring::MonitoringData;
use lightkeeper::remote_core::update_router::{
    client_should_receive, redact_host_update_for_mcp, update_recipients, UpdateRecipients,
};

fn sample_monitoring_data() -> MonitoringData {
    MonitoringData::new(String::from("load"), DisplayOptions::default())
}

fn host_key_confirmation(invocation_id: u64) -> ConfirmationRequest {
    ConfirmationRequest {
        kind: String::from("HostKeyNotVerified"),
        invocation_id,
        source_id: String::from("ssh"),
        message: String::from("verify host key"),
        parameter: String::from("fingerprint"),
    }
}

#[test]
fn command_result_goes_only_to_owner() {
    let mut ownership = HashMap::new();
    ownership.insert(42, 1);
    let update = UIUpdate::Host(HostDisplayData {
        new_command_result: Some((42, CommandResult::default())),
        ..HostDisplayData::default()
    });
    let recipients = update_recipients(&update, &ownership, Some(1));
    assert_eq!(recipients, UpdateRecipients::Owner(1));
    assert!(client_should_receive(&recipients, 1));
    assert!(!client_should_receive(&recipients, 2));
}

#[test]
fn unowned_monitor_update_is_shared() {
    let ownership = HashMap::new();
    let update = UIUpdate::Host(HostDisplayData {
        new_monitoring_data: Some((99, sample_monitoring_data())),
        ..HostDisplayData::default()
    });
    assert_eq!(update_recipients(&update, &ownership, Some(1)), UpdateRecipients::All);
}

#[test]
fn unowned_command_result_is_dropped() {
    let ownership = HashMap::new();
    let update = UIUpdate::Host(HostDisplayData {
        new_command_result: Some((42, CommandResult::default())),
        ..HostDisplayData::default()
    });
    assert_eq!(update_recipients(&update, &ownership, Some(1)), UpdateRecipients::None);
}

#[test]
fn confirmation_goes_to_invocation_owner() {
    let mut ownership = HashMap::new();
    ownership.insert(42, 2);
    let update = UIUpdate::Host(HostDisplayData {
        new_command_result: Some((42, CommandResult::default())),
        confirmation_requests: vec![host_key_confirmation(42)],
        ..HostDisplayData::default()
    });
    assert_eq!(update_recipients(&update, &ownership, Some(1)), UpdateRecipients::Owner(2));
}

#[test]
fn confirmation_without_owner_goes_to_writable_client() {
    let ownership = HashMap::new();
    let update = UIUpdate::Host(HostDisplayData {
        confirmation_requests: vec![host_key_confirmation(42)],
        ..HostDisplayData::default()
    });
    assert_eq!(update_recipients(&update, &ownership, Some(1)), UpdateRecipients::Owner(1));
}

#[test]
fn chart_response_goes_only_to_owner() {
    let mut ownership = HashMap::new();
    ownership.insert(7, 2);
    let update = UIUpdate::Chart(LMSResponse {
        request_id: 7,
        ..LMSResponse::default()
    });
    assert_eq!(update_recipients(&update, &ownership, None), UpdateRecipients::Owner(2));
}

#[test]
fn chart_without_owner_is_dropped() {
    let ownership = HashMap::new();
    let update = UIUpdate::Chart(LMSResponse {
        request_id: 7,
        ..LMSResponse::default()
    });
    assert_eq!(update_recipients(&update, &ownership, None), UpdateRecipients::None);
}

fn sample_effective(monitors: &[&str], commands: &[&str]) -> EffectiveMcpHost {
    EffectiveMcpHost {
        mode: McpAccessMode::ReadOnly,
        modules_mode: McpModulesMode::FollowHost,
        monitors: monitors.iter().map(|id| String::from(*id)).collect::<BTreeSet<_>>(),
        commands: commands.iter().map(|id| String::from(*id)).collect::<BTreeSet<_>>(),
    }
}

#[test]
fn mcp_redaction_drops_off_hosts() {
    let data = HostDisplayData::default();
    let effective = EffectiveMcpHost {
        mode: McpAccessMode::Off,
        modules_mode: McpModulesMode::FollowHost,
        monitors: BTreeSet::new(),
        commands: BTreeSet::new(),
    };
    assert!(redact_host_update_for_mcp(data, &effective).is_none());
}

#[test]
fn mcp_redaction_keeps_allowlisted_monitors_only() {
    let mut data = HostDisplayData::default();
    data.host_state
        .monitor_data
        .insert(String::from("load"), sample_monitoring_data());
    data.host_state.monitor_data.insert(
        String::from("secret-monitor"),
        MonitoringData::new(String::from("secret-monitor"), DisplayOptions::default()),
    );
    data.new_monitoring_data = Some((
        1,
        MonitoringData::new(String::from("secret-monitor"), DisplayOptions::default()),
    ));
    data.new_command_result = Some((
        2,
        CommandResult {
            command_id: String::from("allowed-cmd"),
            ..CommandResult::default()
        },
    ));
    data.confirmation_requests = vec![host_key_confirmation(1)];

    let redacted = redact_host_update_for_mcp(data, &sample_effective(&["load"], &["allowed-cmd"])).unwrap();
    assert!(redacted.host_state.monitor_data.contains_key("load"));
    assert!(!redacted.host_state.monitor_data.contains_key("secret-monitor"));
    assert!(redacted.new_monitoring_data.is_none());
    assert!(redacted.new_command_result.is_some());
    assert!(redacted.confirmation_requests.is_empty());
}
