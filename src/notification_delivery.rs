/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use openssl::hash::MessageDigest;
use openssl::pkey::PKey;
use openssl::sign::Signer;
use serde_json::json;

use crate::configuration::NotificationPreferences;
use crate::enums::Criticality;
use crate::utils::escape_html;

const DELIVERY_MAX_ATTEMPTS: u32 = 3;
const DELIVERY_BACKOFF_SECS: [u64; DELIVERY_MAX_ATTEMPTS as usize - 1] = [2, 8];
const DISCORD_CONTENT_LIMIT: usize = 2000;
static MATRIX_TXN_COUNTER: AtomicU64 = AtomicU64::new(0);
static MATRIX_HOMESERVER_CACHE: OnceLock<Mutex<BTreeMap<String, String>>> = OnceLock::new();

pub(crate) struct NotificationEvent {
    pub host_id: String,
    pub monitor_id: String,
    pub entry_id: String,
    pub label: String,
    pub value: String,
    pub from_level: Criticality,
    pub to_level: Criticality,
    pub title: String,
    pub body: String,
}

enum SendError {
    Retryable(String),
    Permanent(String),
}

struct OutboundJob {
    destination: &'static str,
    put: bool,
    url: String,
    body: String,
    header: Option<(&'static str, String)>,
}

/// Sends the event to all configured destinations, retrying transient errors.
/// `failures` holds the latest error per destination until that destination succeeds again.
pub fn deliver_outbound(
    agent: &ureq::Agent,
    settings: &NotificationPreferences,
    event: &NotificationEvent,
    failures: &mut BTreeMap<&'static str, String>,
) {
    let mut job_settings = settings.clone();
    if job_settings.matrix_enabled
        && !job_settings.matrix_homeserver.is_empty()
        && !job_settings.matrix_access_token.is_empty()
        && !job_settings.matrix_room_id.is_empty()
    {
        match resolve_matrix_homeserver_with_retry(agent, &job_settings.matrix_homeserver) {
            Ok(homeserver) => job_settings.matrix_homeserver = homeserver,
            Err(error) => {
                log::warn!("Notification matrix failed: {}", error);
                failures.insert("matrix", error);
                job_settings.matrix_enabled = false;
            }
        }
    }

    let mut pending = build_jobs(&job_settings, event, failures)
        .into_iter()
        .map(|job| (job, String::new()))
        .collect::<Vec<_>>();
    let started = Instant::now();

    for attempt in 0..DELIVERY_MAX_ATTEMPTS {
        if pending.is_empty() {
            break;
        }
        if attempt > 0 {
            thread::sleep(Duration::from_secs(DELIVERY_BACKOFF_SECS[attempt as usize - 1]));
            if started.elapsed() > Duration::from_secs(120) {
                break;
            }
        }

        pending = pending
            .into_iter()
            .filter_map(|(job, _)| match job.send(agent) {
                Ok(()) => {
                    failures.remove(job.destination);
                    None
                }
                Err(SendError::Permanent(error)) => {
                    log::warn!("Notification {} failed: {}", job.destination, error);
                    failures.insert(job.destination, error);
                    None
                }
                Err(SendError::Retryable(error)) => {
                    log::warn!("Notification {} attempt {} failed: {}", job.destination, attempt + 1, error);
                    Some((job, error))
                }
            })
            .collect();
    }

    for (job, error) in pending {
        failures.insert(job.destination, error);
    }
}

fn build_jobs(
    settings: &NotificationPreferences,
    event: &NotificationEvent,
    failures: &mut BTreeMap<&'static str, String>,
) -> Vec<OutboundJob> {
    let mut jobs = Vec::new();
    let text = format!("{}\n{}", event.title, event.body);

    if settings.webhook_enabled && !settings.webhook_url.is_empty() {
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs() as i64)
            .unwrap_or(0);
        let body = json!({
            "host_id": event.host_id,
            "monitor_id": event.monitor_id,
            "entry_id": event.entry_id,
            "label": event.label,
            "value": event.value,
            "from_level": event.from_level.to_string(),
            "to_level": event.to_level.to_string(),
            "title": event.title,
            "body": event.body,
            "time": time,
        })
        .to_string();
        let signature = if settings.webhook_secret.is_empty() {
            Ok(None)
        }
        else {
            hmac_sha256(&settings.webhook_secret, body.as_bytes()).map(Some)
        };
        match signature {
            Ok(signature) => jobs.push(OutboundJob {
                destination: "webhook",
                put: false,
                url: settings.webhook_url.clone(),
                body,
                header: signature.map(|signature| ("X-Lightkeeper-Signature", signature)),
            }),
            Err(error) => {
                log::error!("Failed to sign notification webhook: {}", error);
                failures.insert("webhook", error);
            }
        }
    }
    if settings.slack_mattermost_enabled && !settings.slack_mattermost_url.is_empty() {
        let slack_url = settings.slack_mattermost_url.to_ascii_lowercase();
        let slack = slack_url.contains("hooks.slack.com") || slack_url.contains("hooks.slack-gov.com");
        let text = if slack {
            format!("*{}*\n{}", escape_slack(&event.title), escape_slack(&event.body))
        }
        else {
            format!("**{}**\n{}", escape_markdown(&event.title), escape_markdown(&event.body))
        };
        jobs.push(OutboundJob {
            destination: "slack_mattermost",
            put: false,
            url: settings.slack_mattermost_url.clone(),
            body: json!({ "text": text }).to_string(),
            header: None,
        });
    }
    if settings.discord_enabled && !settings.discord_url.is_empty() {
        let content = format!("**{}**\n{}", escape_markdown(&event.title), escape_markdown(&event.body))
            .chars()
            .take(DISCORD_CONTENT_LIMIT)
            .collect::<String>();
        let discord_url = settings.discord_url.trim();
        let url = if discord_url.contains("wait=") {
            discord_url.to_string()
        }
        else if discord_url.contains('?') {
            format!("{}&wait=true", discord_url)
        }
        else {
            format!("{}?wait=true", discord_url)
        };
        jobs.push(OutboundJob {
            destination: "discord",
            put: false,
            url,
            body: json!({
                "content": content,
                "allowed_mentions": { "parse": [] },
            })
            .to_string(),
            header: None,
        });
    }
    if settings.matrix_enabled
        && !settings.matrix_homeserver.is_empty()
        && !settings.matrix_access_token.is_empty()
        && !settings.matrix_room_id.is_empty()
    {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let txn_id = format!("{:x}-{:x}", nanos, MATRIX_TXN_COUNTER.fetch_add(1, Ordering::Relaxed));
        jobs.push(OutboundJob {
            destination: "matrix",
            put: true,
            url: matrix_send_url(&settings.matrix_homeserver, &settings.matrix_room_id, &txn_id),
            body: json!({
                "msgtype": "m.text",
                "body": text,
                "format": "org.matrix.custom.html",
                "formatted_body": matrix_formatted_body(event),
            })
            .to_string(),
            header: Some(("Authorization", format!("Bearer {}", settings.matrix_access_token))),
        });
    }

    jobs
}

impl OutboundJob {
    fn send(&self, agent: &ureq::Agent) -> Result<(), SendError> {
        let mut request = if self.put { agent.put(self.url.as_str()) } else { agent.post(self.url.as_str()) }
            .header("Content-Type", "application/json")
            .header("User-Agent", "Lightkeeper");
        if let Some((name, value)) = &self.header {
            request = request.header(*name, value.as_str());
        }

        match request.send(self.body.as_str()) {
            Ok(_) => Ok(()),
            Err(ureq::Error::StatusCode(status)) if status == 408 || status == 429 || status >= 500 => {
                Err(SendError::Retryable(format!("HTTP {}", status)))
            }
            Err(ureq::Error::StatusCode(status)) => Err(SendError::Permanent(format!("HTTP {}", status))),
            Err(error) => Err(SendError::Retryable(error.to_string())),
        }
    }
}

fn resolve_matrix_homeserver_with_retry(agent: &ureq::Agent, homeserver: &str) -> Result<String, String> {
    let started = Instant::now();
    let mut last_error = String::new();
    for attempt in 0..DELIVERY_MAX_ATTEMPTS {
        if attempt > 0 {
            thread::sleep(Duration::from_secs(DELIVERY_BACKOFF_SECS[attempt as usize - 1]));
            if started.elapsed() > Duration::from_secs(120) {
                break;
            }
        }
        match resolve_matrix_homeserver(agent, homeserver) {
            Ok(base) => return Ok(base),
            Err(SendError::Permanent(error)) => return Err(error),
            Err(SendError::Retryable(error)) => {
                log::warn!("Notification matrix attempt {} failed: {}", attempt + 1, error);
                last_error = error;
            }
        }
    }
    Err(last_error)
}

fn resolve_matrix_homeserver(agent: &ureq::Agent, homeserver: &str) -> Result<String, SendError> {
    let homeserver = homeserver.trim().trim_end_matches('/');
    if homeserver.contains("://") {
        return Ok(homeserver
            .find("/_matrix/")
            .map(|index| homeserver[..index].to_string())
            .unwrap_or_else(|| homeserver.to_string()));
    }

    let cache_key = homeserver.to_ascii_lowercase();
    let cache = MATRIX_HOMESERVER_CACHE.get_or_init(|| Mutex::new(BTreeMap::new()));
    if let Some(base) = cache.lock().unwrap().get(&cache_key) {
        return Ok(base.clone());
    }

    let server_name = cache_key.split('/').next().unwrap_or(&cache_key);
    let hostname = server_name
        .rsplit_once(':')
        .filter(|(_, port)| !port.is_empty() && port.chars().all(|character| character.is_ascii_digit()))
        .map(|(hostname, _)| hostname)
        .unwrap_or(server_name);
    let well_known_url = format!("https://{}/.well-known/matrix/client", hostname);
    let base = match agent.get(&well_known_url).header("User-Agent", "Lightkeeper").call() {
        Ok(mut response) => {
            let body = response
                .body_mut()
                .read_to_string()
                .map_err(|error| SendError::Retryable(error.to_string()))?;
            let parsed: serde_json::Value = serde_json::from_str(&body)
                .map_err(|error| SendError::Permanent(format!("Invalid Matrix well-known response: {}", error)))?;
            let Some(base_url) = parsed
                .get("m.homeserver")
                .and_then(|homeserver| homeserver.get("base_url"))
                .and_then(|base_url| base_url.as_str())
            else {
                return Err(SendError::Permanent("Matrix well-known response has no homeserver URL".to_string()));
            };
            let base_url = base_url.trim().trim_end_matches('/');
            if !base_url.to_ascii_lowercase().starts_with("https://") {
                return Err(SendError::Permanent("Matrix well-known homeserver URL is invalid".to_string()));
            }
            base_url.to_string()
        }
        Err(ureq::Error::StatusCode(404)) => format!("https://{}", server_name),
        Err(ureq::Error::StatusCode(status)) if status == 408 || status == 429 || status >= 500 => {
            return Err(SendError::Retryable(format!("HTTP {}", status)));
        }
        Err(ureq::Error::StatusCode(status)) => {
            return Err(SendError::Permanent(format!("HTTP {}", status)));
        }
        Err(error) => return Err(SendError::Retryable(error.to_string())),
    };
    cache.lock().unwrap().insert(cache_key, base.clone());
    Ok(base)
}

fn matrix_formatted_body(event: &NotificationEvent) -> String {
    let level = if event.body.starts_with("[CLEAR]") {
        String::from("[CLEAR]")
    }
    else {
        format!("[{}]", event.to_level.to_string().to_uppercase())
    };
    let detail = event.body.strip_prefix(&level).unwrap_or(&event.body).trim_start();
    let color_level = if level == "[CLEAR]" { Criticality::Normal } else { event.to_level };
    let level_html = match level_color(color_level) {
        Some(color) => format!("<span data-mx-color=\"{}\">{}</span>", color, escape_html(&level)),
        None => escape_html(&level),
    };
    format!(
        "<strong>{}</strong><br>{} {}",
        escape_html(&event.title),
        level_html,
        escape_html(detail)
    )
}

fn level_color(level: Criticality) -> Option<&'static str> {
    match level {
        Criticality::Normal => Some("#33cc33"),
        Criticality::Info => Some("#a0a0a0"),
        Criticality::Warning => Some("#ffcc00"),
        Criticality::Error | Criticality::Critical => Some("#ff3300"),
        _ => None,
    }
}

fn escape_markdown(text: &str) -> String {
    let mut escaped = String::new();
    for character in text.chars() {
        if matches!(character, '\\' | '*' | '_' | '`' | '~' | '[' | ']') {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

fn escape_slack(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn matrix_send_url(homeserver: &str, room_id: &str, txn_id: &str) -> String {
    format!(
        "{}/_matrix/client/v3/rooms/{}/send/m.room.message/{}",
        homeserver.trim().trim_end_matches('/'),
        percent_encode_path(room_id.trim()),
        txn_id
    )
}

fn percent_encode_path(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => encoded.push(byte as char),
            _ => encoded.push_str(&format!("%{:02X}", byte)),
        }
    }
    encoded
}

fn hmac_sha256(secret: &str, body: &[u8]) -> Result<String, String> {
    let key = PKey::hmac(secret.as_bytes()).map_err(|error| error.to_string())?;
    let mut signer = Signer::new(MessageDigest::sha256(), &key).map_err(|error| error.to_string())?;
    signer.update(body).map_err(|error| error.to_string())?;
    let digest = signer.sign_to_vec().map_err(|error| error.to_string())?;
    Ok(digest.iter().map(|byte| format!("{:02x}", byte)).collect())
}
