/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::{BTreeMap, HashSet};
use std::str::FromStr;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use crate::configuration::{NotificationPreferences, Preferences};
use crate::enums::Criticality;
use crate::frontend::frontend::{HostDisplayData, NotificationDeliveryFailure, UIUpdate};
use crate::module::monitoring::DataPoint;
use crate::notification_delivery::{deliver_outbound, NotificationEvent};

const EVENT_QUEUE_CAPACITY: usize = 64;

enum ServiceMessage {
    Event(NotificationEvent),
    Stop,
}

pub struct NotificationService {
    event_sender: Option<mpsc::SyncSender<ServiceMessage>>,
    thread: Option<thread::JoinHandle<()>>,
    tray_sender: mpsc::Sender<UIUpdate>,
    settings: NotificationPreferences,
    /// Snapshot of the worker's failures for sessions that connect later.
    delivery_failures: Arc<Mutex<Vec<NotificationDeliveryFailure>>>,
}

impl NotificationService {
    pub fn new(tray_sender: mpsc::Sender<UIUpdate>) -> Self {
        Self {
            event_sender: None,
            thread: None,
            tray_sender,
            settings: NotificationPreferences::default(),
            delivery_failures: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn delivery_failures(&self) -> Vec<NotificationDeliveryFailure> {
        self.delivery_failures.lock().unwrap().clone()
    }

    pub fn send_test(&self) {
        let Some(sender) = &self.event_sender else {
            return;
        };
        if !self.settings.enabled {
            return;
        }
        let event = NotificationEvent {
            host_id: "Lightkeeper".to_string(),
            monitor_id: "test".to_string(),
            entry_id: "*".to_string(),
            label: String::new(),
            value: String::new(),
            from_level: Criticality::Normal,
            to_level: Criticality::Info,
            title: "Lightkeeper".to_string(),
            body: "[INFO] Test notification".to_string(),
        };
        let _ = self.tray_sender.send(UIUpdate::Notification {
            title: event.title.clone(),
            body: event.body.clone(),
        });
        if let Err(mpsc::TrySendError::Full(_)) = sender.try_send(ServiceMessage::Event(event)) {
            log::warn!("Notification queue full; dropping test event");
        }
    }

    pub fn apply_preferences(&mut self, preferences: &Preferences) {
        let settings = preferences.notifications.clone();
        let settings_changed = settings != self.settings;

        if self.event_sender.is_some() && !settings_changed {
            return;
        }

        self.stop();
        self.settings = settings.clone();
        self.delivery_failures.lock().unwrap().clear();
        let _ = self.tray_sender.send(UIUpdate::NotificationDeliveryFailures { failures: Vec::new() });
        self.start(settings);
    }

    pub fn stop(&mut self) {
        if let Some(sender) = self.event_sender.take() {
            let _ = sender.send(ServiceMessage::Stop);
        }
        if let Some(thread) = self.thread.take() {
            if thread.join().is_err() {
                log::error!("Error while waiting for notification service thread");
            }
        }
    }

    pub fn ingest_host_update(&self, display_data: &HostDisplayData) {
        let Some(sender) = &self.event_sender else {
            return;
        };
        let Some((invocation_id, monitoring_data)) = &display_data.new_monitoring_data else {
            return;
        };
        // Ack updates reuse the current sample and are not new monitor results.
        if *invocation_id == 0 {
            return;
        }

        let host_id = &display_data.host_state.host.name;
        let previous = display_data
            .host_state
            .monitor_data
            .get(&monitoring_data.monitor_id)
            .and_then(|monitor_data| monitor_data.values.iter().rev().nth(1));

        let Some(current) = monitoring_data.values.back() else {
            return;
        };

        let min_criticality = Criticality::from_str(&self.settings.min_criticality).unwrap_or(Criticality::Warning);
        let use_alert_rows = monitoring_data.display_options.use_alert_rows();
        let transitions = DataPoint::criticality_transitions(
            previous,
            current,
            use_alert_rows,
            &monitoring_data.display_options.display_text,
        );
        let acknowledged_entry_ids = current
            .collect_alert_leaves(use_alert_rows, &monitoring_data.display_options.display_text)
            .into_iter()
            .filter(|leaf| leaf.acknowledged)
            .map(|leaf| leaf.entry_id)
            .collect::<HashSet<_>>();

        for transition in transitions {
            if acknowledged_entry_ids.contains(&transition.entry_id) {
                continue;
            }
            let cleared = transition.from_level >= min_criticality
                && matches!(transition.to_level, Criticality::Normal | Criticality::Info);
            if transition.to_level < min_criticality && !cleared {
                continue;
            }
            let mut event = NotificationEvent {
                host_id: host_id.clone(),
                monitor_id: monitoring_data.monitor_id.clone(),
                entry_id: transition.entry_id,
                label: transition.label,
                value: transition.value,
                from_level: transition.from_level,
                to_level: transition.to_level,
                title: String::new(),
                body: String::new(),
            };
            (event.title, event.body) = format_notification(&event, min_criticality);
            let _ = self.tray_sender.send(UIUpdate::Notification {
                title: event.title.clone(),
                body: event.body.clone(),
            });
            if !self.settings.enabled {
                continue;
            }
            if let Err(mpsc::TrySendError::Full(_)) = sender.try_send(ServiceMessage::Event(event)) {
                log::warn!("Notification queue full; dropping event for {}", host_id);
            }
        }
    }

    fn start(&mut self, settings: NotificationPreferences) {
        let (sender, receiver) = mpsc::sync_channel(EVENT_QUEUE_CAPACITY);
        let tray_sender = self.tray_sender.clone();
        let delivery_failures = self.delivery_failures.clone();

        self.thread = Some(thread::spawn(move || {
            Self::run(receiver, settings, tray_sender, delivery_failures);
        }));
        self.event_sender = Some(sender);
        log::info!("Notification service started");
    }

    fn run(
        receiver: mpsc::Receiver<ServiceMessage>,
        settings: NotificationPreferences,
        tray_sender: mpsc::Sender<UIUpdate>,
        delivery_failures: Arc<Mutex<Vec<NotificationDeliveryFailure>>>,
    ) {
        let mut agent_config = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(15)));
        let native_certs = rustls_native_certs::load_native_certs();
        for error in &native_certs.errors {
            log::warn!("Failed to load native CA certificate: {}", error);
        }
        if !native_certs.certs.is_empty() {
            let certs = native_certs
                .certs
                .iter()
                .map(|cert| ureq::tls::Certificate::from_der(cert.as_ref()).to_owned())
                .collect::<Vec<_>>();
            agent_config = agent_config.tls_config(
                ureq::tls::TlsConfig::builder()
                    .root_certs(ureq::tls::RootCerts::new_with_certs(&certs))
                    .build(),
            );
        }
        let agent = agent_config.build().new_agent();
        let mut failures = BTreeMap::new();

        while let Ok(message) = receiver.recv() {
            match message {
                ServiceMessage::Stop => break,
                ServiceMessage::Event(event) => {
                    let previous_failures = failures.clone();
                    deliver_outbound(&agent, &settings, &event, &mut failures);
                    if failures != previous_failures {
                        let snapshot = failures
                            .iter()
                            .map(|(destination, message)| NotificationDeliveryFailure {
                                destination: destination.to_string(),
                                message: message.clone(),
                            })
                            .collect::<Vec<_>>();
                        *delivery_failures.lock().unwrap() = snapshot.clone();
                        let _ = tray_sender.send(UIUpdate::NotificationDeliveryFailures { failures: snapshot });
                    }
                }
            }
        }
        log::info!("Notification service stopped");
    }
}

impl Drop for NotificationService {
    fn drop(&mut self) {
        self.stop();
    }
}

fn format_notification(event: &NotificationEvent, min_criticality: Criticality) -> (String, String) {
    let title = event.host_id.clone();
    let has_label = !event.label.is_empty()
        && event.label != event.monitor_id
        && event.label != DataPoint::ROOT_ENTRY_ID;
    let detail = match (has_label, event.value.is_empty()) {
        (true, true) => format!("{}: {}", event.monitor_id, event.label),
        (true, false) => format!("{}: {} — {}", event.monitor_id, event.label, event.value),
        (false, true) => event.monitor_id.clone(),
        (false, false) => format!("{} — {}", event.monitor_id, event.value),
    };
    let cleared = event.from_level >= min_criticality
        && matches!(event.to_level, Criticality::Normal | Criticality::Info);
    let level = if cleared {
        String::from("CLEAR")
    }
    else {
        event.to_level.to_string().to_uppercase()
    };
    let body = format!("[{}] {}", level, detail);
    (title, body)
}
