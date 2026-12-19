/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::HashMap;

use lightkeeper::frontend::{ConfirmationRequest, DisplayOptions, HostDisplayData, InvocationEvent, UIUpdate};
use lightkeeper::metrics::lmserver::LMSResponse;
use lightkeeper::module::command::CommandResult;
use lightkeeper::module::monitoring::MonitoringData;
use lightkeeper::remote_core::update_router::{
    client_should_receive,
    host_update_without_private_command_data,
    update_recipients,
    UpdateRecipients,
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
    let chart = HashMap::new();
    let recipients = update_recipients(&update, &ownership, &chart, Some(1));
    assert_eq!(recipients, UpdateRecipients::Owner(1));
    assert!(client_should_receive(&recipients, 1));
    assert!(!client_should_receive(&recipients, 2));
}

#[test]
fn unowned_monitor_update_is_shared() {
    let ownership = HashMap::new();
    let chart = HashMap::new();
    let update = UIUpdate::Host(HostDisplayData {
        new_monitoring_data: Some((99, sample_monitoring_data())),
        ..HostDisplayData::default()
    });
    assert_eq!(update_recipients(&update, &ownership, &chart, Some(1)), UpdateRecipients::All);
}

#[test]
fn owned_monitor_update_is_shared() {
    let mut ownership = HashMap::new();
    ownership.insert(99, 1);
    let chart = HashMap::new();
    let update = UIUpdate::Host(HostDisplayData {
        new_monitoring_data: Some((99, sample_monitoring_data())),
        ..HostDisplayData::default()
    });
    assert_eq!(update_recipients(&update, &ownership, &chart, Some(1)), UpdateRecipients::All);
}

#[test]
fn observer_host_update_drops_private_command_fields() {
    let mut data = HostDisplayData {
        new_command_result: Some((42, CommandResult::default())),
        confirmation_requests: vec![host_key_confirmation(42)],
        ..HostDisplayData::default()
    };
    data.new_errors.push(lightkeeper::utils::ErrorMessage {
        criticality: lightkeeper::enums::Criticality::Error,
        message: String::from("secret output"),
    });

    let shared = host_update_without_private_command_data(data);
    assert!(shared.new_command_result.is_none());
    assert!(shared.confirmation_requests.is_empty());
    assert!(shared.new_errors.is_empty());
}

#[test]
fn unowned_command_result_is_dropped() {
    let ownership = HashMap::new();
    let chart = HashMap::new();
    let update = UIUpdate::Host(HostDisplayData {
        new_command_result: Some((42, CommandResult::default())),
        ..HostDisplayData::default()
    });
    assert_eq!(update_recipients(&update, &ownership, &chart, Some(1)), UpdateRecipients::None);
}

#[test]
fn confirmation_goes_to_invocation_owner() {
    let mut ownership = HashMap::new();
    ownership.insert(42, 2);
    let chart = HashMap::new();
    let update = UIUpdate::Host(HostDisplayData {
        new_command_result: Some((42, CommandResult::default())),
        confirmation_requests: vec![host_key_confirmation(42)],
        ..HostDisplayData::default()
    });
    assert_eq!(update_recipients(&update, &ownership, &chart, Some(1)), UpdateRecipients::Owner(2));
}

#[test]
fn confirmation_without_owner_goes_to_writable_client() {
    let ownership = HashMap::new();
    let chart = HashMap::new();
    let update = UIUpdate::Host(HostDisplayData {
        confirmation_requests: vec![host_key_confirmation(42)],
        ..HostDisplayData::default()
    });
    assert_eq!(update_recipients(&update, &ownership, &chart, Some(1)), UpdateRecipients::Owner(1));
}

#[test]
fn chart_response_goes_only_to_owner() {
    let ownership = HashMap::new();
    let mut chart = HashMap::new();
    chart.insert(7, 2);
    let update = UIUpdate::Chart(LMSResponse {
        request_id: 7,
        ..LMSResponse::default()
    });
    assert_eq!(update_recipients(&update, &ownership, &chart, None), UpdateRecipients::Owner(2));
}

#[test]
fn chart_without_owner_is_dropped() {
    let ownership = HashMap::new();
    let chart = HashMap::new();
    let update = UIUpdate::Chart(LMSResponse {
        request_id: 7,
        ..LMSResponse::default()
    });
    assert_eq!(update_recipients(&update, &ownership, &chart, None), UpdateRecipients::None);
}

#[test]
fn chart_id_does_not_collide_with_invocation_id() {
    let mut ownership = HashMap::new();
    ownership.insert(7, 1);
    let mut chart = HashMap::new();
    chart.insert(7, 2);
    let host_update = UIUpdate::Host(HostDisplayData {
        new_command_result: Some((7, CommandResult::default())),
        ..HostDisplayData::default()
    });
    assert_eq!(update_recipients(&host_update, &ownership, &chart, None), UpdateRecipients::Owner(1));
    let chart_update = UIUpdate::Chart(LMSResponse {
        request_id: 7,
        ..LMSResponse::default()
    });
    assert_eq!(update_recipients(&chart_update, &ownership, &chart, None), UpdateRecipients::Owner(2));
}

#[test]
fn invocation_event_goes_only_to_owner() {
    let mut ownership = HashMap::new();
    ownership.insert(9, 1);
    let chart = HashMap::new();
    let update = UIUpdate::InvocationEvent(InvocationEvent::Finished {
        invocation_id: 9,
        host_id: String::from("host"),
        errors: Vec::new(),
    });
    let recipients = update_recipients(&update, &ownership, &chart, None);
    assert_eq!(recipients, UpdateRecipients::Owner(1));
    assert!(!client_should_receive(&recipients, 2));
}

#[test]
fn unowned_invocation_event_is_dropped() {
    let ownership = HashMap::new();
    let chart = HashMap::new();
    let update = UIUpdate::InvocationEvent(InvocationEvent::Monitor {
        invocation_id: 9,
        host_id: String::from("host"),
        data: sample_monitoring_data(),
    });
    assert_eq!(update_recipients(&update, &ownership, &chart, Some(1)), UpdateRecipients::None);
}
