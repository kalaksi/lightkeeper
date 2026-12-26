/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::HashMap;
use crate::error::LkError;
use crate::frontend;
use crate::host::*;
use crate::module::connection::ResponseMessage;
use crate::module::*;
use crate::module::command::*;
use crate::utils::ShellCommand;
use crate::utils::string_validation;
use lightkeeper_module::command_module;

#[command_module(
    name="docker-inspect",
    version="0.0.1",
    description="Inspects a Docker container.",
    uses_sudo=true,
    access="read",
    sensitive=true,
    include_for_mcp=true,
)]
pub struct Inspect;

impl Module for Inspect {
    fn new(_settings: &HashMap<String, String>) -> Self {
        Inspect { }
    }
}

impl CommandModule for Inspect {
    fn get_connector_spec(&self) -> Option<ModuleSpecification> {
        Some(ModuleSpecification::connector("ssh", "0.0.1"))
    }

    fn get_display_options(&self) -> frontend::DisplayOptions {
        frontend::DisplayOptions {
            category: String::from("docker-containers"),
            parent_id: String::from("docker-containers"),
            display_style: frontend::DisplayStyle::Icon,
            display_icon: String::from("search"),
            display_text: String::from("Inspect"),
            action: UIAction::TextView,
            ..Default::default()
        }
    }

    fn get_connector_message(&self, host: Host, parameters: Vec<String>) -> Result<String, LkError> {
        let target_id = parameters.first().ok_or_else(LkError::missing_parameter)?;

        let mut command = ShellCommand::new();
        command.use_sudo = !host.is_root;

        if !string_validation::is_ascii_alphanumeric_with(target_id, "-_")
            || string_validation::begins_with_dash(target_id)
        {
            Err(LkError::invalid_parameter("Invalid container ID", target_id))
        }
        else if host.platform.os == platform_info::OperatingSystem::Linux {
            let url = format!("http://localhost/containers/{}/json?all=true", target_id);
            // -q first disables curlrc (e.g. write-out transfer stats appended after the JSON body).
            command.arguments(vec!["curl", "-q", "-s", "--unix-socket", "/var/run/docker.sock", &url]);
            command.ignore_stderr = true;
            Ok(command.to_string())
        }
        else {
            Err(LkError::unsupported_platform())
        }
    }

    fn process_response(&self, _host: Host, response: &ResponseMessage) -> Result<CommandResult, String> {
        if response.is_error() {
            Ok(CommandResult::new_error(response.message.clone()))
        }
        else {
            Ok(CommandResult::new_hidden(response.message.clone()))
        }
    }
}