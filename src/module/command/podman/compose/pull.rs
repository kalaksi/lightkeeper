/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use regex::Regex;
use std::collections::HashMap;
use crate::error::LkError;
use crate::frontend;
use crate::host::*;
use crate::module::*;
use crate::module::command::*;
use crate::utils::ShellCommand;
use crate::utils::string_validation;
use lightkeeper_module::command_module;

#[command_module(
    name="podman-compose-pull",
    version="0.0.1",
    description="Pulls images for podman-compose projects or services.",
    uses_sudo=true,
    settings={
        as_root => "Run podman with sudo as root. Default: true. If false, run as the SSH user (rootless)."
    },
    access="write",
    include_for_mcp=true,
)]
pub struct Pull {
    as_root: bool,
}

impl Module for Pull {
    fn new(settings: &HashMap<String, String>) -> Pull {
        Pull {
            as_root: settings.get("as_root").and_then(|value| Some(value == "true")).unwrap_or(true),
        }
    }
}

impl CommandModule for Pull {
    fn get_connector_spec(&self) -> Option<ModuleSpecification> {
        Some(ModuleSpecification::connector("ssh", "0.0.1"))
    }

    fn get_display_options(&self) -> frontend::DisplayOptions {
        frontend::DisplayOptions {
            category: String::from("podman-compose"),
            parent_id: String::from("podman-compose"),
            display_style: frontend::DisplayStyle::Icon,
            display_icon: String::from("download"),
            display_text: String::from("Pull"),
            depends_on_no_tags: vec![String::from("Local")],
            ..Default::default()
        }
    }

    fn get_connector_message(&self, host: Host, parameters: Vec<String>) -> Result<String, LkError> {
        let compose_file = parameters.first().ok_or_else(LkError::missing_parameter)?;
        if !string_validation::is_safe_path_argument(compose_file) {
            return Err(LkError::invalid_parameter("Invalid compose file path", compose_file));
        }

        let mut command = ShellCommand::new();
        command.use_sudo = self.as_root && !host.is_root;

        if host.platform.os == platform_info::OperatingSystem::Linux {
            command.arguments(vec!["podman", "compose", "-f", compose_file, "pull"]);
            if let Some(service_name) = parameters.get(2) {
                if !string_validation::is_ascii_alphanumeric_with(service_name, "._-")
                    || string_validation::begins_with_dash(service_name)
                {
                    return Err(LkError::invalid_parameter("Invalid service name", service_name));
                }
                command.argument(service_name);
            }
        }
        else {
            return Err(LkError::unsupported_platform())
        }
        Ok(command.to_string())
    }

    fn process_response(&self, _host: Host, response: &connection::ResponseMessage) -> Result<CommandResult, String> {
        if response.return_code == 0 {
            Ok(CommandResult::new_hidden(&response.message))
        } else {
            let mut errors = 0;
            // Check if the error is because it's a locally built image.
            for line in response.message.lines() {
                let errors_regex = Regex::new(r"\w*(\d+) errors? occurred").unwrap();
                if errors_regex.is_match(line) {
                    errors = errors_regex.captures(line).unwrap().get(1).unwrap().as_str().parse().unwrap_or_default();
                }
                // Locally built localhost/something-tagged images may result in this error.
                // Ignoring the error for now, but may mask real errors, in theory.
                else if line.contains("dial tcp 127.0.0.1:80: connect: connection refused") {
                    errors -= 1;
                }
            }

            if errors > 0 {
                Err(response.message.clone())
            }
            else {
                Ok(CommandResult::new_hidden(&response.message))
            }
        }
    }
}
