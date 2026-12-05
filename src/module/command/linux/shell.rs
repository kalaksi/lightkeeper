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
use crate::enums;
use lightkeeper_module::command_module;

#[command_module(
    name="linux-shell",
    version="0.0.1",
    description="Opens a shell on a Linux host.",
    uses_sudo=true,
    settings={
        as_root => "Switch to root user after login. Default: false.",
    },
    access="write",
    exclude_from_mcp=true,
)]
pub struct Shell {
    pub as_root: bool,
}

impl Module for Shell {
    fn new(settings: &HashMap<String, String>) -> Self {
        Shell {
            as_root: settings.get("as_root").unwrap_or(&String::from("false")).parse::<bool>().unwrap_or(false),
        }
    }
}

impl CommandModule for Shell {
    fn get_connector_spec(&self) -> Option<ModuleSpecification> {
        Some(ModuleSpecification::connector("ssh", "0.0.1"))
    }

    fn get_display_options(&self) -> frontend::DisplayOptions {
        frontend::DisplayOptions {
            category: String::from("host"),
            display_style: frontend::DisplayStyle::Icon,
            display_icon: String::from("terminal"),
            display_text: String::from("Open shell"),
            depends_on_criticality: vec![enums::Criticality::Normal],
            action: UIAction::Terminal,
            tab_title: String::from("Host shell"),
            ..Default::default()
        }
    }

    fn get_connector_message(&self, host: Host, _parameters: Vec<String>) -> Result<String, LkError> {
        if host.platform.os != platform_info::OperatingSystem::Linux {
            return Err(LkError::unsupported_platform());
        }

        if self.as_root && host.should_use_sudo() {
            Ok(String::from("sudo -i"))
        }
        else {
            Ok(String::new())
        }
    }

    fn process_response(&self, _host: Host, response: &ResponseMessage) -> Result<CommandResult, String> {
        Ok(CommandResult::new_info(response.message.clone()))
    }
}