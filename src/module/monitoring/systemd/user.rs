/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::HashMap;
use crate::error::{ErrorKind, LkError};
use crate::module::connection::ResponseMessage;
use crate::{
    Host,
    frontend,
};

use lightkeeper_module::monitoring_module;
use crate::module::*;
use crate::module::monitoring::*;
use crate::module::monitoring::systemd::units;
use crate::module::command::systemd::user::supports_systemctl_user;

#[monitoring_module(
    name="systemd-user-service",
    version="0.0.1",
    description="Provides information about SystemD user services (systemctl --user).",
    settings={
      included_services => "Comma-separated list of services to include. Default: empty (which means all).",
      excluded_services => "Comma-separated list of services to exclude. Default: empty"
    },
    access="read",
    include_for_mcp=true,
)]
pub struct User {
    included_services: Vec<String>,
    excluded_services: Vec<String>,
}

impl Module for User {
    fn new(settings: &HashMap<String, String>) -> Self {
        User {
            included_services: settings.get("included_services").unwrap_or(&String::from(""))
                                       .split(',')
                                       .filter(|value| !value.is_empty())
                                       .map(|value| value.to_string())
                                       .collect(),
            excluded_services: settings.get("excluded_services").unwrap_or(&String::from(""))
                                       .split(',')
                                       .filter(|value| !value.is_empty())
                                       .map(|value| value.to_string())
                                       .collect(),
        }
    }
}

impl MonitoringModule for User {
    fn get_display_options(&self) -> frontend::DisplayOptions {
        frontend::DisplayOptions {
            display_style: frontend::DisplayStyle::CriticalityLevel,
            display_text: String::from("User services"),
            category: String::from("systemd"),
            use_multivalue: true,
            ..Default::default()
        }
    }

    fn get_connector_spec(&self) -> Option<ModuleSpecification> {
        Some(ModuleSpecification::connector("ssh", "0.0.1"))
    }

    fn get_connector_message(&self, host: Host, _result: DataPoint) -> Result<String, LkError> {
        if !supports_systemctl_user(&host) {
            return Err(LkError::new(ErrorKind::UnsupportedPlatform, "SystemD user services not supported"));
        }
        units::list_units_command(&host, true)
    }

    fn process_response(&self, host: Host, response: ResponseMessage, _result: DataPoint) -> Result<DataPoint, String> {
        // User session may be missing even on supported distros (no linger / no dbus).
        if response.is_error() {
            return Ok(DataPoint::not_available("SystemD user session not available"));
        }
        units::process_units_response(
            &host,
            response,
            &self.included_services,
            &self.excluded_services,
            "SystemD user session not available",
        )
    }
}
