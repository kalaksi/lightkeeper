/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::HashMap;

use lightkeeper::frontend::{ConfirmationRequest, DisplayOptions, HostDisplayData, UIUpdate};
use lightkeeper::metrics::lmserver::LMSResponse;
use lightkeeper::module::command::CommandResult;
use lightkeeper::module::monitoring::MonitoringData;
use lightkeeper::remote_core::update_router::{
    client_should_receive, update_recipients, UpdateRecipients,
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
