/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::HashMap;
use crate::error::LkError;
use crate::frontend;
use crate::host::*;
use crate::module::*;
use crate::module::command::*;
use crate::utils::{ansi_to_rich_text, ShellCommand};
use crate::utils::string_validation;
use lightkeeper_module::command_module;

#[command_module(
    name="podman-compose-logs",
    version="0.0.1",
    description="Show podman-compose logs for services.",
    uses_sudo=true,
    settings={
        as_root => "Run podman with sudo as root. Default: true. If false, run as the SSH user (rootless)."
    },
    access="read",
    sensitive=true,
    include_for_mcp=true,
)]
pub struct Logs {
    as_root: bool,
}

impl Module for Logs {
    fn new(settings: &HashMap<String, String>) -> Logs {
        Logs {
            as_root: settings.get("as_root").and_then(|value| Some(value == "true")).unwrap_or(true),
        }
    }
}

impl CommandModule for Logs {
    fn get_connector_spec(&self) -> Option<ModuleSpecification> {
        Some(ModuleSpecification::connector("ssh", "0.0.1"))
    }

    fn get_display_options(&self) -> frontend::DisplayOptions {
        frontend::DisplayOptions {
            category: String::from("podman-compose"),
            parent_id: String::from("podman-compose"),
            display_style: frontend::DisplayStyle::Icon,
            display_icon: String::from("view-document"),
            display_text: String::from("Show logs"),
            action: UIAction::LogView,
            tab_title: String::from("Compose logs"),
            multivalue_level: 2,
            ..Default::default()
        }
    }

    fn get_connector_message(&self, host: Host, parameters: Vec<String>) -> Result<String, LkError> {
        let compose_file = parameters.get(0).ok_or_else(LkError::missing_parameter)?;
        if !string_validation::is_safe_path_argument(compose_file) {
            return Err(LkError::invalid_parameter("Invalid compose file path", compose_file));
        }
        // let project = parameters.get(1).unwrap();
        let service_name = parameters.get(2).ok_or_else(LkError::missing_parameter)?;
        if !string_validation::is_ascii_alphanumeric_with(service_name, "._-")
            || string_validation::begins_with_dash(service_name)
        {
            return Err(LkError::invalid_parameter("Invalid service name", service_name));
        }
        // let start_time = parameters.get(3).cloned().unwrap_or(String::from(""));
        // let end_time = parameters.get(4).cloned().unwrap_or(String::from(""));
        // let page_number = parameters.get(5).unwrap_or(&String::from("")).parse::<i32>().unwrap_or(1);
        let row_count = parameters.get(6).and_then(|s| s.parse::<i32>().ok()).unwrap_or(1000);

        let mut command = ShellCommand::new();
        command.use_sudo = self.as_root && !host.is_root;

        if host.platform.os == platform_info::OperatingSystem::Linux {
            command.arguments(vec!["podman", "compose", "-f", compose_file, "logs", "-t"]);

            if row_count > 0 {
                command.arguments(vec!["--tail", &row_count.to_string()]);
            }

            command.argument(service_name);
        }
        else {
            return Err(LkError::unsupported_platform())
        }
        Ok(command.to_string())
    }

    fn process_response(&self, _host: Host, response: &connection::ResponseMessage) -> Result<CommandResult, String> {
        // Removes the prefix "PROJECT_NAME_1             |"
        let prefix_removed = response.message.lines().map(|line| {
            line.split_once("|").map(|(_, rest)| rest.trim_start()).unwrap_or(line)
        }).collect::<Vec<&str>>().join("\n");

        if response.is_error() {
            return Err(response.message.clone());
        }
        Ok(CommandResult::new_hidden(ansi_to_rich_text(&prefix_removed)))
    }
}
