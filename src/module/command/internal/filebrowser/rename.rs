/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::HashMap;
use std::path::Path;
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
    name="_internal-filebrowser-rename",
    version="0.0.1",
    description="Rename a file or directory on the remote host.",
    uses_sudo=true,
    access="write",
    exclude_from_mcp=true,
)]
pub struct FileBrowserRename {
}

impl Module for FileBrowserRename {
    fn new(_settings: &HashMap<String, String>) -> Self {
        FileBrowserRename {}
    }
}

impl CommandModule for FileBrowserRename {
    fn get_connector_spec(&self) -> Option<ModuleSpecification> {
        Some(ModuleSpecification::connector("ssh", "0.0.1"))
    }

    fn get_display_options(&self) -> frontend::DisplayOptions {
        frontend::DisplayOptions {
            display_style: frontend::DisplayStyle::Hidden,
            display_icon: String::from("edit-rename"),
            display_text: String::from("Rename file or directory"),
            parent_id: String::from("_internal-filebrowser-ls"),
            ..Default::default()
        }
    }

    fn get_connector_message(&self, host: Host, parameters: Vec<String>) -> Result<String, LkError> {
        if host.platform.os != platform_info::OperatingSystem::Linux {
            return Err(LkError::unsupported_platform());
        }

        let old_path = parameters.first().ok_or(LkError::other("No path specified"))?;
        let new_name = parameters.get(1).ok_or(LkError::other("No new name specified"))?;

        if !string_validation::is_safe_path_argument(old_path) {
            return Err(LkError::invalid_parameter("Invalid path", old_path));
        }
        if !string_validation::is_safe_path_segment(new_name) {
            return Err(LkError::invalid_parameter("Invalid new name", new_name));
        }

        let new_path = Path::new(old_path)
            .parent()
            .ok_or(LkError::other("Invalid path"))?
            .join(new_name);
        let new_path_str = new_path.to_string_lossy();

        let mut command = ShellCommand::new();
        command.use_sudo = host.should_use_sudo();
        command.arguments(vec!["mv", "-n", "--", old_path, &new_path_str]);

        Ok(command.to_string())
    }

    fn process_response(&self, _host: Host, response: &ResponseMessage) -> Result<CommandResult, String> {
        if response.return_code == 0 {
            Ok(CommandResult::new_hidden(response.message_increment.clone()))
        }
        else {
            let msg = if response.message.is_empty() {
                response.message_increment.clone()
            }
            else {
                response.message.clone()
            };
            Ok(CommandResult::new_error(if msg.is_empty() { "Rename failed" } else { &msg }))
        }
    }
}
