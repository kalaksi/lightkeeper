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
    name="podman-compose-build",
    version="0.0.1",
    description="Builds local podman-compose service images.",
    uses_sudo=true,
    settings={
        as_root => "Run podman with sudo as root. Default: true. If false, run as the SSH user (rootless)."
    },
    access="write",
    include_for_mcp=true,
)]
pub struct Build {
    regex_step: Regex,
    as_root: bool,
}

impl Module for Build {
    fn new(settings: &HashMap<String, String>) -> Build {
        Build {
            regex_step: Regex::new(r"(?i)\w*step (\d+)/(\d+)").unwrap(),
            as_root: settings.get("as_root").and_then(|value| Some(value == "true")).unwrap_or(true),
        }
    }
}

impl CommandModule for Build {
    fn get_connector_spec(&self) -> Option<ModuleSpecification> {
        Some(ModuleSpecification::connector("ssh", "0.0.1"))
    }

    fn get_display_options(&self) -> frontend::DisplayOptions {
        frontend::DisplayOptions {
            category: String::from("podman-compose"),
            parent_id: String::from("podman-compose"),
            action: UIAction::FollowOutput,
            display_style: frontend::DisplayStyle::Icon,
            display_icon: String::from("build"),
            display_text: String::from("Build"),
            tab_title: String::from("Compose build"),
            depends_on_tags: vec![String::from("Local")],
            multivalue_level: 2,
            ..Default::default()
        }
    }

    fn get_connector_message(&self, host: Host, parameters: Vec<String>) -> Result<String, LkError> {
        let compose_file = parameters.first().ok_or_else(LkError::missing_parameter)?;
        if !string_validation::is_safe_path_argument(compose_file) {
            return Err(LkError::invalid_parameter("Invalid compose file path", compose_file));
        }
        let service_name = parameters.get(2).ok_or_else(LkError::missing_parameter)?;
        if !string_validation::is_ascii_alphanumeric_with(service_name, "._-")
            || string_validation::begins_with_dash(service_name)
        {
            return Err(LkError::invalid_parameter("Invalid service name", service_name));
        }

        let mut command = ShellCommand::new();
        command.use_sudo = self.as_root && !host.is_root;

        if host.platform.os == platform_info::OperatingSystem::Linux {
            command.arguments(vec![
                "podman", "compose", "--progress=plain", "-f", compose_file, "build", service_name
            ]);
        }
        else {
            return Err(LkError::unsupported_platform())
        }
        Ok(command.to_string())
    }

    fn process_response(&self, _host: Host, response: &connection::ResponseMessage) -> Result<CommandResult, String> {
        if response.is_partial {
            let mut progress: u8 = 1;
            for line in response.message.lines().rev() {
                if let Some(captures) = self.regex_step.captures(line) {
                    let current = captures.get(1).unwrap().as_str().parse::<u8>().unwrap_or(0);
                    let total = captures.get(2).unwrap().as_str().parse::<u8>().unwrap_or(0);
                    progress = (current as f32 / total as f32 * 100.0) as u8;
                    break;
                }
            }

            Ok(CommandResult::new_partial(response.message_increment.clone(), progress))
        }
        else {
            if response.return_code == 0 {
                Ok(CommandResult::new_hidden(response.message_increment.clone()))
            } else {
                Ok(CommandResult::new_hidden(response.message_increment.clone())
                                 .with_criticality(crate::enums::Criticality::Error))
            }
        }
    }
}
