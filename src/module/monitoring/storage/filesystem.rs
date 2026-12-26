/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::HashMap;
use crate::enums::Criticality;
use crate::error::LkError;
use crate::module::connection::ResponseMessage;
use crate::{
    Host,
    frontend,
};
use lightkeeper_module::monitoring_module;
use crate::module::*;
use crate::module::monitoring::*;

#[monitoring_module(
    name="filesystem",
    version="0.0.1",
    description="Shows filesystem usage in a progress bar.",
    settings={
        ignored_filesystems => "Comma-separated list of filesystems to ignore. Wildcards are supported. \
                                Default: /run*,/dev*,/sys/*,/var/lib/docker/*",
        warning_threshold => "Warning threshold in percent. Default: 80",
        error_threshold => "Error threshold in percent. Default: 90",
        critical_threshold => "Critical threshold in percent. Default: 95",
    },
    access="read",
    include_for_mcp=true,
)]
pub struct Filesystem {
    ignored_filesystems: Vec<String>,
    threshold_critical: f32,
    threshold_error: f32,
    threshold_warning: f32,
}

impl Module for Filesystem {
    fn new(settings: &HashMap<String, String>) -> Self {
        Filesystem {
            ignored_filesystems: settings.get("ignored_filesystems")
                .unwrap_or(&String::from("/run*,/dev*,/sys/*,/var/lib/docker/*"))
                .split(',')
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .collect(),
            threshold_critical: settings.get("critical_threshold").and_then(|value| value.parse().ok()).unwrap_or(95.0),
            threshold_error: settings.get("error_threshold").and_then(|value| value.parse().ok()).unwrap_or(90.0),
            threshold_warning: settings.get("warning_threshold").and_then(|value| value.parse().ok()).unwrap_or(80.0),
        }
    }
}

impl MonitoringModule for Filesystem {
    fn get_display_options(&self) -> frontend::DisplayOptions {
        frontend::DisplayOptions {
            display_style: frontend::DisplayStyle::ProgressBar,
            display_text: String::from("Filesystem usage"),
            category: String::from("storage"),
            unit: String::from("%"),
            value_max: 100.0,
            use_multivalue: true,
            use_with_charts: true,
            charts_warning_level_setting: String::from("warning_threshold"),
            charts_critical_level_setting: String::from("critical_threshold"),
            charts_warning_value_default: Some(80.0),
            charts_critical_value_default: Some(95.0),
            ..Default::default()
        }
    }

    fn get_connector_spec(&self) -> Option<ModuleSpecification> {
        Some(ModuleSpecification::connector("ssh", "0.0.1"))
    }

    fn get_connector_message(&self, host: Host, _result: DataPoint) -> Result<String, LkError> {
        if host.platform.os == platform_info::OperatingSystem::Linux {
            Ok(String::from("df -hPT"))
        }
        else {
            Err(LkError::unsupported_platform())
        }
    }

    fn process_response(&self, _host: Host, response: ResponseMessage, _result: DataPoint) -> Result<DataPoint, String> {
        // NOTE: Non-zero exit code means that at least SOME errors were encountered, but might still have valid data.
        let mut result = DataPoint::empty();

        // First line contains headers
        let lines = response.message.lines().skip(1);
        for line in lines {
            let parts: Vec<&str> = line.split_whitespace().collect();
            let [_source, fs_type, size_h, used_h, _available_h, used_percent, mountpoint, ..] = parts.as_slice()
            else {
                ::log::debug!("Invalid line in response: {}", line);
                continue;
            };

            // Remove percent symbol from the end.
            let used_percent = used_percent.trim_end_matches('%');
            let Ok(used_percent_float) = used_percent.parse::<f32>() else {
                ::log::debug!("Invalid usage value in line: {}", line);
                continue;
            };

            if self.ignored_filesystems.iter().any(|item| matches_wildcard(item, mountpoint)) {
                continue;
            }

            let mut data_point = DataPoint::labeled_value(mountpoint.to_string(), format!("{} %", used_percent));
            data_point.value_float = used_percent_float;
            data_point.criticality = if used_percent_float >= self.threshold_critical {
                Criticality::Critical
            }
            else if used_percent_float >= self.threshold_error {
                Criticality::Error
            }
            else if used_percent_float >= self.threshold_warning {
                Criticality::Warning
            }
            else {
                Criticality::Normal
            };
            data_point.description = format!("{} | {} / {} used", fs_type, used_h, size_h);
            data_point.command_params.push(mountpoint.to_string());
            result.multivalue.push(data_point);
        }

        result.update_criticality_from_children();

        Ok(result)
    }
}

/// `*` matches any sequence of characters (including `/`). Patterns without wildcards require an exact match.
fn matches_wildcard(pattern: &str, value: &str) -> bool {
    let pattern = pattern.as_bytes();
    let value = value.as_bytes();
    let mut pattern_index = 0;
    let mut value_index = 0;
    let mut star_pattern_index = None;
    let mut star_value_index = 0;

    while value_index < value.len() {
        if pattern_index < pattern.len() && pattern[pattern_index] == value[value_index] {
            pattern_index += 1;
            value_index += 1;
        }
        else if pattern_index < pattern.len() && pattern[pattern_index] == b'*' {
            star_pattern_index = Some(pattern_index);
            star_value_index = value_index;
            pattern_index += 1;
        }
        else if let Some(star_index) = star_pattern_index {
            pattern_index = star_index + 1;
            star_value_index += 1;
            value_index = star_value_index;
        }
        else {
            return false;
        }
    }

    while pattern_index < pattern.len() && pattern[pattern_index] == b'*' {
        pattern_index += 1;
    }

    pattern_index == pattern.len()
}