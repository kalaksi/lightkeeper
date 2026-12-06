/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */


use std::collections::HashMap;
use std::sync::{Arc, Mutex};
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
        refresh_interval => "Minimum seconds between registry digest checks. Default: 3600"
    },
    access="read",
)]
pub struct ImageUpdates {
    refresh_interval: u64,
    last_refresh: Arc<Mutex<Option<Instant>>>,
    cached_status: Arc<Mutex<HashMap<String, CachedStatus>>>,
}

#[derive(Clone)]
struct CachedStatus {
    value: String,
    criticality: Criticality,
}

impl Module for ImageUpdates {
    fn new(settings: &HashMap<String, String>) -> Self {
        ImageUpdates {
            refresh_interval: settings.get("refresh_interval")
                .and_then(|value| value.parse().ok())
                .unwrap_or(3600),
            last_refresh: Arc::new(Mutex::new(None)),
            cached_status: Arc::new(Mutex::new(HashMap::new())),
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

        if self.is_throttled() {
            return Ok(parent_result.multivalue.iter().map(|_| String::new()).collect());
        }

        let result = parent_result.multivalue.iter().map(|data_point| {
            let image_repo_tag = data_point.command_params.get(1).cloned().unwrap_or_default();
            let local_digest = data_point.command_params.get(2).cloned().unwrap_or_default();

            if data_point.tags.contains(&String::from("Local"))
                || image_repo_tag.is_empty()
                || local_digest.is_empty()
            {
                return String::new();
            }

            ImageReference::parse(&image_repo_tag)
                .and_then(|image_reference| image_reference.manifest_request())
                .unwrap_or_default()
        }).collect::<Vec<_>>();

        if result.iter().any(|message| !message.is_empty()) {
            if let Ok(mut last_refresh) = self.last_refresh.lock() {
                *last_refresh = Some(Instant::now());
            }
        }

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

        let mut cache = self.cached_status.lock().map_err(|_| String::from("Failed to lock digest cache"))?;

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
                    new_point.criticality = cached.criticality;
                    new_point.value = cached.value.clone();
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
                else if remote_digest.strip_prefix("sha256:").unwrap_or(remote_digest)
                    == local_digest.strip_prefix("sha256:").unwrap_or(&local_digest)
                {
                    new_point.criticality = Criticality::Normal;
                    new_point.value = String::from("Up-to-date");
                }
                else {
                    new_point.criticality = new_point.criticality.max(Criticality::Warning);
                    new_point.value = String::from("Outdated");
                }

                cache.insert(image_repo_tag, CachedStatus {
                    value: new_point.value.clone(),
                    criticality: new_point.criticality,
                });
            }

            new_point
        }).collect::<Vec<DataPoint>>();

        new_result.update_criticality_from_children();
        Ok(new_result)
    }
}

impl ImageUpdates {
    fn is_throttled(&self) -> bool {
        if self.refresh_interval == 0 {
            return false;
        }

        self.last_refresh.lock().ok()
            .and_then(|last_refresh| *last_refresh)
            .map(|last_refresh| last_refresh.elapsed() < Duration::from_secs(self.refresh_interval))
            .unwrap_or(false)
    }
}
