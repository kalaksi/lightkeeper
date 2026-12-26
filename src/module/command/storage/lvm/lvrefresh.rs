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
    name="storage-lvm-lvrefresh",
    version="0.0.1",
    description="Refreshes an LVM logical volume.",
    uses_sudo=true,
    settings={
    },
    access="write",
    include_for_mcp=true,
)]
pub struct LVRefresh {
}

impl Module for LVRefresh {
    fn new(_settings: &HashMap<String, String>) -> Self {
        LVRefresh {
        }
    }
}

impl CommandModule for LVRefresh {
    fn get_connector_spec(&self) -> Option<ModuleSpecification> {
        Some(ModuleSpecification::connector("ssh", "0.0.1"))
    }

    fn get_display_options(&self) -> frontend::DisplayOptions {
        frontend::DisplayOptions {
            category: String::from("storage"),
            parent_id: String::from("storage-lvm-logical-volume"),
            display_style: frontend::DisplayStyle::Icon,
            display_icon: String::from("refresh"),
            display_text: String::from("Refresh"),
            depends_on_value: vec![String::from("Refresh needed")],
            ..Default::default()
        }
    }

    fn get_connector_message(&self, host: Host, parameters: Vec<String>) -> Result<String, LkError> {
        let lv_path = parameters.get(0).ok_or_else(LkError::missing_parameter)?;
        if !string_validation::is_safe_path_argument(lv_path) {
            return Err(LkError::invalid_parameter("Invalid LV path", lv_path));
        }

        let mut command = ShellCommand::new();
        command.use_sudo = !host.is_root;

        if host.platform.is_same_or_greater(platform_info::Flavor::Debian, "9") ||
           host.platform.is_same_or_greater(platform_info::Flavor::Ubuntu, "20") ||
           host.platform.is_same_or_greater(platform_info::Flavor::RedHat, "7") ||
           host.platform.is_same_or_greater(platform_info::Flavor::CentOS, "7") ||
           host.platform.is_same_or_greater(platform_info::Flavor::AlmaLinux, "7") ||
           host.platform.is_same_or_greater(platform_info::Flavor::Rocky, "7") ||
           host.platform.is_same_or_greater(platform_info::Flavor::AmazonLinux, "2") ||
           host.platform.is_same_or_greater(platform_info::Flavor::NixOS, "20") {

            command.arguments(vec!["lvchange", "--refresh", "--", lv_path]);
            Ok(command.to_string())
        }
        else {
            Err(LkError::unsupported_platform())
        }

    }

    fn process_response(&self, _host: Host, response: &ResponseMessage) -> Result<CommandResult, String> {
        if response.return_code == 0 {
            Ok(CommandResult::new_info(String::new()))
        }
        else {
            Ok(CommandResult::new_error(response.message.clone()))
        }
    }
}