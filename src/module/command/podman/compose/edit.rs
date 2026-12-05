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
use crate::utils::string_validation;
use lightkeeper_module::command_module;

#[command_module(
    name="podman-compose-edit",
    version="0.0.1",
    description="Launches an editor for editing a compose-file.",
    access="write",
    exclude_from_mcp=true,
)]
pub struct Edit {
}

impl Module for Edit {
    fn new(_settings: &HashMap<String, String>) -> Edit {
        Edit {
        }
    }
}

impl CommandModule for Edit {
    fn get_connector_spec(&self) -> Option<ModuleSpecification> {
        Some(ModuleSpecification::connector("ssh", "0.0.1"))
    }

    fn get_display_options(&self) -> frontend::DisplayOptions {
        frontend::DisplayOptions {
            category: String::from("podman-compose"),
            parent_id: String::from("podman-compose"),
            multivalue_level: 1,
            display_style: frontend::DisplayStyle::Icon,
            display_icon: String::from("story-editor"),
            display_text: String::from("Edit compose-file"),
            action: UIAction::TextEditor,
            tab_title: String::from("Editor"),
            ..Default::default()
        }
    }

    fn get_connector_message(&self, _host: Host, parameters: Vec<String>) -> Result<String, LkError> {
        let compose_file = parameters.first().ok_or_else(LkError::missing_parameter)?.clone();
        if !string_validation::is_safe_path_argument(&compose_file) {
            return Err(LkError::invalid_parameter("Invalid compose file path", &compose_file));
        }
        Ok(compose_file)
    }
}
