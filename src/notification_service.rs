/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::str::FromStr;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use openssl::hash::MessageDigest;
use openssl::pkey::PKey;
use openssl::sign::Signer;
use serde::Serialize;

use crate::configuration::{NotificationPreferences, Preferences};
use crate::enums::Criticality;
use crate::frontend::frontend::{HostDisplayData, UIUpdate};
use crate::module::monitoring::DataPoint;

const EVENT_QUEUE_CAPACITY: usize = 64;
const WEBHOOK_MAX_ATTEMPTS: u32 = 3;
const WEBHOOK_BACKOFF_SECS: [u64; 3] = [2, 8, 20];

#[derive(Clone, Debug)]
pub struct DeliveryFailure {
    pub destination: String,
    pub message: String,
    pub time_sec: i64,
}

struct NotificationEvent {
    host_id: String,
    monitor_id: String,
    entry_id: String,
    label: String,
    value: String,
    from_level: Criticality,
    to_level: Criticality,
}

enum ServiceMessage {
    Event(NotificationEvent),
    Stop,
}

pub struct NotificationService {
    event_sender: Option<mpsc::SyncSender<ServiceMessage>>,
    thread: Option<thread::JoinHandle<()>>,
    tray_sender: mpsc::Sender<UIUpdate>,
    settings: NotificationPreferences,
    last_failure: Arc<Mutex<Option<DeliveryFailure>>>,
}

impl NotificationService {
    pub fn new(tray_sender: mpsc::Sender<UIUpdate>) -> Self {
        Self {
            event_sender: None,
            thread: None,
            tray_sender,
            settings: NotificationPreferences::default(),
            last_failure: Arc::new(Mutex::new(None)),
        }
    }

    pub fn last_failure(&self) -> Option<DeliveryFailure> {
        self.last_failure.lock().unwrap().clone()
    }

    pub fn apply_preferences(&mut self, preferences: &Preferences) {
        let settings = preferences.notifications.clone();
        let should_run = settings.should_run();
        let settings_changed = settings != self.settings;

        if !should_run {
            self.stop();
            self.settings = settings;
            return;
        }

        if self.event_sender.is_some() && !settings_changed {
            return;
        }

        self.stop();
        self.settings = settings.clone();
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
        let Some((_, monitoring_data)) = &display_data.new_monitoring_data else {
            return;
        };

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
        let transitions = DataPoint::criticality_transitions(
            previous,
            current,
            monitoring_data.display_options.use_multivalue,
            &monitoring_data.display_options.display_text,
        );

        for transition in transitions {
            if transition.to_level < min_criticality {
                continue;
            }
            let event = NotificationEvent {
                host_id: host_id.clone(),
                monitor_id: monitoring_data.monitor_id.clone(),
                entry_id: transition.entry_id,
                label: transition.label,
                value: transition.value,
                from_level: transition.from_level,
                to_level: transition.to_level,
            };
            if let Err(mpsc::TrySendError::Full(_)) = sender.try_send(ServiceMessage::Event(event)) {
                log::warn!("Notification queue full; dropping event for {}", host_id);
            }
        }
    }

    fn start(&mut self, settings: NotificationPreferences) {
        let (sender, receiver) = mpsc::sync_channel(EVENT_QUEUE_CAPACITY);
        let tray_sender = self.tray_sender.clone();
        let last_failure = self.last_failure.clone();

        self.thread = Some(thread::spawn(move || {
            Self::run(receiver, settings, tray_sender, last_failure);
        }));
        self.event_sender = Some(sender);
        log::info!("Notification service started");
    }

    fn run(
        receiver: mpsc::Receiver<ServiceMessage>,
        settings: NotificationPreferences,
        tray_sender: mpsc::Sender<UIUpdate>,
        last_failure: Arc<Mutex<Option<DeliveryFailure>>>,
    ) {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(15)))
            .build()
            .new_agent();

        while let Ok(message) = receiver.recv() {
            match message {
                ServiceMessage::Stop => break,
                ServiceMessage::Event(event) => {
                    let (title, body) = format_notification(&event);
                    if settings.tray {
                        let _ = tray_sender.send(UIUpdate::Notification {
                            title: title.clone(),
                            body: body.clone(),
                        });
                    }
                    if settings.webhook_enabled && !settings.webhook_url.is_empty() {
                        deliver_webhook(
                            &agent,
                            &settings,
                            &event,
                            &title,
                            &body,
                            &last_failure,
                        );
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

fn format_notification(event: &NotificationEvent) -> (String, String) {
    let title = event.host_id.clone();
    let body = if event.label.is_empty() || event.label == event.monitor_id {
        format!(
            "Monitor \"{}\" is now at level \"{}\"",
            event.monitor_id, event.to_level
        )
    }
    else if event.value.is_empty() {
        format!(
            "{}: {} ({})",
            event.monitor_id, event.to_level, event.label
        )
    }
    else {
        format!(
            "{}: {} {} ({})",
            event.monitor_id, event.label, event.value, event.to_level
        )
    };
    (title, body)
}

#[derive(Serialize)]
struct WebhookPayload<'a> {
    host_id: &'a str,
    monitor_id: &'a str,
    entry_id: &'a str,
    label: &'a str,
    value: &'a str,
    from_level: String,
    to_level: String,
    title: &'a str,
    body: &'a str,
    time: i64,
}

fn deliver_webhook(
    agent: &ureq::Agent,
    settings: &NotificationPreferences,
    event: &NotificationEvent,
    title: &str,
    body: &str,
    last_failure: &Arc<Mutex<Option<DeliveryFailure>>>,
) {
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0);
    let payload = WebhookPayload {
        host_id: &event.host_id,
        monitor_id: &event.monitor_id,
        entry_id: &event.entry_id,
        label: &event.label,
        value: &event.value,
        from_level: event.from_level.to_string(),
        to_level: event.to_level.to_string(),
        title,
        body,
        time,
    };
    let Ok(body_json) = serde_json::to_string(&payload) else {
        log::error!("Failed to serialize notification webhook payload");
        return;
    };

    let signature = if settings.webhook_secret.is_empty() {
        None
    }
    else {
        match hmac_sha256(&settings.webhook_secret, body_json.as_bytes()) {
            Ok(signature) => Some(signature),
            Err(error) => {
                log::error!("Failed to sign notification webhook: {}", error);
                None
            }
        }
    };

    let started = Instant::now();
    for attempt in 0..WEBHOOK_MAX_ATTEMPTS {
        if attempt > 0 {
            let backoff = WEBHOOK_BACKOFF_SECS[(attempt as usize - 1).min(WEBHOOK_BACKOFF_SECS.len() - 1)];
            thread::sleep(Duration::from_secs(backoff));
            if started.elapsed() > Duration::from_secs(120) {
                break;
            }
        }

        match post_webhook(agent, &settings.webhook_url, &body_json, signature.as_deref()) {
            Ok(()) => {
                *last_failure.lock().unwrap() = None;
                return;
            }
            Err(error) => {
                log::warn!(
                    "Notification webhook attempt {} failed: {}",
                    attempt + 1,
                    error
                );
                if attempt + 1 == WEBHOOK_MAX_ATTEMPTS {
                    *last_failure.lock().unwrap() = Some(DeliveryFailure {
                        destination: "webhook".to_string(),
                        message: error,
                        time_sec: time,
                    });
                }
            }
        }
    }
}

fn post_webhook(
    agent: &ureq::Agent,
    url: &str,
    body_json: &str,
    signature: Option<&str>,
) -> Result<(), String> {
    let mut request = agent
        .post(url)
        .header("Content-Type", "application/json")
        .header("User-Agent", "Lightkeeper");
    if let Some(signature) = signature {
        request = request.header("X-Lightkeeper-Signature", signature);
    }
    let response = request
        .send(body_json)
        .map_err(|error| error.to_string())?;
    let status = response.status().as_u16();
    if (200..300).contains(&status) {
        Ok(())
    }
    else {
        Err(format!("HTTP {}", status))
    }
}

fn hmac_sha256(secret: &str, body: &[u8]) -> Result<String, String> {
    let key = PKey::hmac(secret.as_bytes()).map_err(|error| error.to_string())?;
    let mut signer = Signer::new(MessageDigest::sha256(), &key).map_err(|error| error.to_string())?;
    signer.update(body).map_err(|error| error.to_string())?;
    let digest = signer.sign_to_vec().map_err(|error| error.to_string())?;
    Ok(digest.iter().map(|byte| format!("{:02x}", byte)).collect())
}
