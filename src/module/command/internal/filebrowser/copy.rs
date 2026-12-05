/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::HashMap;
use crate::error::LkError;
use super::download;
use crate::frontend;
use crate::host::*;
use crate::module::connection::ResponseMessage;
use crate::module::*;
use crate::module::command::{UIAction, *};
use crate::utils::ShellCommand;
use crate::utils::string_validation;
use lightkeeper_module::command_module;

#[command_module(
    name="_internal-filebrowser-copy",
    version="0.0.1",
    description="Copy files or directories on the remote host with rsync.",
    uses_sudo=true,
    access="write",
    exclude_from_mcp=true,
)]
pub struct FileBrowserCopy {
}

impl Module for FileBrowserCopy {
    fn new(_settings: &HashMap<String, String>) -> Self {
        FileBrowserCopy {
        }
    }
}

impl CommandModule for FileBrowserCopy {
    fn get_connector_spec(&self) -> Option<ModuleSpecification> {
        Some(ModuleSpecification::connector("ssh", "0.0.1"))
    }

    fn get_display_options(&self) -> frontend::DisplayOptions {
        frontend::DisplayOptions {
            display_style: frontend::DisplayStyle::Hidden,
            display_icon: String::from("edit-copy"),
            display_text: String::from("Copy files"),
            parent_id: String::from("_internal-filebrowser-ls"),
            action: UIAction::FollowOutput,
            ..Default::default()
        }
    }

    fn get_connector_message(&self, host: Host, parameters: Vec<String>) -> Result<String, LkError> {
        let mut command = ShellCommand::new();
        command.use_sudo = host.should_use_sudo();

        if host.platform.os == platform_info::OperatingSystem::Linux {
            if parameters.len() < 2 {
                return Err(LkError::other("Destination and at least one source path required"));
            }
            let destination = parameters.first().ok_or(LkError::other("No destination specified"))?;
            let sources = &parameters[1..];
            if !string_validation::is_safe_path_argument(destination) {
                return Err(LkError::invalid_parameter("Invalid destination", destination));
            }
            for source in sources {
                if !string_validation::is_safe_path_argument(source) {
                    return Err(LkError::invalid_parameter("Invalid source path", source));
                }
            }
            let dest = if destination.ends_with('/') {
                destination.clone()
            }
            else {
                format!("{}/", destination)
            };

            // Directory paths from the file browser end with '/'. 
            // Strip it so rsync copies whole directories instead of just their contents.
            let trimmed_sources: Vec<String> = sources.iter()
                .map(|source| {
                    let trimmed = source.trim_end_matches('/');
                    if trimmed.is_empty() { source.clone() } else { trimmed.to_string() }
                })
                .collect();

            let mut args: Vec<&str> = vec![
                // Try to keep output format more stable.
                "env", "LANG=C", "LC_ALL=C",
                "rsync", "-av", "--info=progress2", "--stats", "--ignore-existing", download::RSYNC_OUT_FORMAT,
                "--",
            ];
            args.extend(trimmed_sources.iter().map(String::as_str));
            args.push(dest.as_str());
            command.arguments(args);
            Ok(command.to_string())
        }
        else {
            Err(LkError::unsupported_platform())
        }
    }

    fn process_response(&self, _host: Host, response: &ResponseMessage) -> Result<CommandResult, String> {
        if response.is_partial {
            Ok(download::process_rsync_partial_response(response, "Copying"))
        }
        else {
            Ok(download::process_rsync_final_response(response, "Copy"))
        }
    }
}
