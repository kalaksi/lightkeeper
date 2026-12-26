/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */


use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::error::LkError;
use crate::module::connection::ResponseMessage;
use crate::enums::Criticality;
use crate::Host;
use crate::frontend;
use crate::utils::ImageReference;
use lightkeeper_module::monitoring_extension_module;
use crate::module::*;
use crate::module::monitoring::*;

#[monitoring_extension_module(
    name="docker-image-updates",
    version="0.0.1",
    parent_module_name="docker-images",
    parent_module_version="0.0.1",
    description= "Checks if there are updates available for Docker image tags.",
    settings={
        refresh_interval => "Minimum seconds between registry digest checks per image tag. Default: 1800"
    },
    access="read",
    include_for_mcp=true,
)]
pub struct ImageUpdates {
    refresh_interval: u64,
}

struct CachedDigest {
    remote_digest: String,
    fetched_at: Instant,
}

fn digest_cache() -> &'static Mutex<HashMap<String, CachedDigest>> {
    static CACHE: OnceLock<Mutex<HashMap<String, CachedDigest>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

impl Module for ImageUpdates {
    fn new(settings: &HashMap<String, String>) -> Self {
        ImageUpdates {
            refresh_interval: settings.get("refresh_interval")
                .and_then(|value| value.parse().ok())
                .unwrap_or(1800),
        }
    }
}

impl MonitoringModule for ImageUpdates {
    fn get_connector_spec(&self) -> Option<ModuleSpecification> {
        Some(ModuleSpecification::connector("http-jwt", "0.0.1"))
    }

    fn get_display_options(&self) -> frontend::DisplayOptions {
        frontend::DisplayOptions {
            display_style: frontend::DisplayStyle::CriticalityLevel,
            display_text: String::from("Docker image updates"),
            category: String::from("docker-images"),
            override_summary_monitor_id: String::from("docker-images"),
            use_multivalue: true,
            ..Default::default()
        }
    }

    fn get_connector_messages(&self, _host: Host, parent_result: DataPoint) -> Result<Vec<String>, LkError> {
        if parent_result.is_empty() {
            return Ok(Vec::new());
        }

        let cache = digest_cache().lock().ok();
        let result = parent_result.multivalue.iter().map(|data_point| {
            let image_repo_tag = data_point.command_params.get(1).cloned().unwrap_or_default();
            let local_digest = data_point.command_params.get(2).cloned().unwrap_or_default();

            if data_point.tags.contains(&String::from("Local"))
                || image_repo_tag.is_empty()
                || local_digest.is_empty()
            {
                return String::new();
            }

            if let Some(cache) = cache.as_ref() {
                if let Some(cached) = cache.get(&image_repo_tag) {
                    if Self::is_fresh(cached.fetched_at, self.refresh_interval) {
                        return String::new();
                    }
                }
            }

            ImageReference::parse(&image_repo_tag)
                .and_then(|image_reference| image_reference.manifest_request())
                .unwrap_or_default()
        }).collect::<Vec<_>>();

        Ok(result)
    }

    fn process_responses(&self, _host: Host, responses: Vec<ResponseMessage>, parent_result: DataPoint)
        -> Result<DataPoint, String>
    {
        if responses.is_empty() {
            return Ok(DataPoint::empty());
        }

        let mut new_result = parent_result;

        if responses.len() != new_result.multivalue.len() {
            return Err(String::from("Invalid amount of responses"));
        }

        let mut cache = digest_cache().lock().map_err(|_| String::from("Failed to lock digest cache"))?;

        new_result.multivalue = new_result.multivalue.into_iter().enumerate().map(|(index, old_point)| {
            let mut new_point = old_point.clone();
            let image_repo_tag = old_point.command_params.get(1).cloned().unwrap_or_default();
            let local_digest = old_point.command_params.get(2).cloned().unwrap_or_default();
            let response = &responses[index];

            new_point.description = format!("{} | {}", old_point.description, old_point.value);

            if old_point.tags.contains(&String::from("Local"))
                || image_repo_tag.is_empty()
                || local_digest.is_empty()
            {
                new_point.criticality = Criticality::Normal;
                new_point.value = String::from("N/A");
            }
            else if response.is_empty() {
                if let Some(cached) = cache.get(&image_repo_tag) {
                    Self::apply_digest_status(&mut new_point, &local_digest, &cached.remote_digest);
                }
                else {
                    new_point.criticality = Criticality::Normal;
                    new_point.value = String::from("N/A");
                }
            }
            else if response.is_error() {
                // Auth failures, rate limits, and missing tags should not become Critical.
                new_point.criticality = Criticality::Normal;
                new_point.value = String::from("N/A");
            }
            else {
                let remote_digest = response.message.trim();
                if remote_digest.is_empty() {
                    new_point.criticality = Criticality::Normal;
                    new_point.value = String::from("N/A");
                }
                else {
                    Self::apply_digest_status(&mut new_point, &local_digest, remote_digest);
                    cache.insert(image_repo_tag, CachedDigest {
                        remote_digest: Self::digest_id(remote_digest).to_string(),
                        fetched_at: Instant::now(),
                    });
                }
            }

            new_point
        }).collect::<Vec<DataPoint>>();

        new_result.update_criticality_from_children();
        Ok(new_result)
    }
}

impl ImageUpdates {
    fn is_fresh(fetched_at: Instant, refresh_interval: u64) -> bool {
        if refresh_interval == 0 {
            return false;
        }

        fetched_at.elapsed() < Duration::from_secs(refresh_interval)
    }

    fn digest_id(digest: &str) -> &str {
        let digest = digest.trim();
        digest.strip_prefix("sha256:").unwrap_or(digest)
    }

    fn apply_digest_status(point: &mut DataPoint, local_digest: &str, remote_digest: &str) {
        if Self::digest_id(remote_digest) == Self::digest_id(local_digest) {
            point.criticality = Criticality::Normal;
            point.value = String::from("Up-to-date");
        }
        else {
            point.criticality = point.criticality.max(Criticality::Warning);
            point.value = String::from("Outdated");
        }
    }
}
