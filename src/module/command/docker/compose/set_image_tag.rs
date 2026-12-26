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
use crate::utils::ShellCommand;
use crate::utils::string_validation;
use lightkeeper_module::command_module;

#[command_module(
    name="docker-compose-set-image-tag",
    version="0.0.1",
    description="Changes service image tag in a compose-file. Parameters: compose-file, project, service, current image, new tag.",
    uses_sudo=true,
    access="write",
    include_for_mcp=true,
)]
pub struct SetImageTag {
}

impl Module for SetImageTag {
    fn new(_settings: &HashMap<String, String>) -> SetImageTag {
        SetImageTag {
        }
    }
}

impl CommandModule for SetImageTag {
    fn get_connector_spec(&self) -> Option<ModuleSpecification> {
        Some(ModuleSpecification::connector("ssh", "0.0.1"))
    }

    fn get_display_options(&self) -> frontend::DisplayOptions {
        frontend::DisplayOptions {
            category: String::from("docker-compose"),
            parent_id: String::from("docker-compose"),
            multivalue_level: 2,
            display_style: frontend::DisplayStyle::Icon,
            display_icon: String::from("tag"),
            display_text: String::from("Set image tag"),
            user_parameters: vec![frontend::UserInputField {
                label: String::from("New tag"),
                validator_regexp: String::from("^[a-zA-Z0-9_][a-zA-Z0-9_.-]{0,127}$"),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn get_connector_message(&self, host: Host, parameters: Vec<String>) -> Result<String, LkError> {
        let [compose_file, _project, service, image, new_tag] = parameters.as_slice() else {
            return Err(LkError::missing_parameter());
        };
        if !string_validation::is_safe_path_argument(compose_file) {
            return Err(LkError::invalid_parameter("Invalid compose file path", compose_file));
        }
        if !string_validation::is_ascii_alphanumeric_with(service, "._-") || string_validation::begins_with_dash(service) {
            return Err(LkError::invalid_parameter("Invalid service name", service));
        }
        if image.starts_with("sha256:") {
            return Err(LkError::invalid_parameter("Container uses an image ID instead of a name. Run Up first", image));
        }

        let is_valid_tag = |tag: &str| {
            !tag.is_empty() && tag.len() <= 128 && !tag.starts_with(['.', '-'])
                && string_validation::is_ascii_alphanumeric_with(tag, "._-")
        };
        let (repository, current_tag) = match image.rsplit_once(':') {
            Some((repository, tag)) if !tag.contains('/') => (repository, tag),
            _ => (image.as_str(), ""),
        };
        if repository.is_empty() || string_validation::begins_with_dash(repository) ||
           !string_validation::is_ascii_alphanumeric_with(repository, "._-/:") ||
           (!current_tag.is_empty() && !is_valid_tag(current_tag)) {
            return Err(LkError::invalid_parameter("Unsupported image", image));
        }
        if !is_valid_tag(new_tag) || new_tag == current_tag {
            return Err(LkError::invalid_parameter("Invalid new tag", new_tag));
        }

        let sed_program = Self::sed_program(service, image, &format!("{repository}:{new_tag}"));
        let mut command = ShellCommand::new();
        command.use_sudo = !host.is_root;

        if host.platform.os == platform_info::OperatingSystem::Linux {
            // Dry run first so that the file is changed only if exactly one line matches.
            command.arguments(vec![
                "sh", "-c",
                "sed -E -n -e \"$1\" -- \"$2\" | grep -c . | grep -qx 1 && sed -E -i --follow-symlinks -e \"$1\" -- \"$2\"",
                "sh", &sed_program, compose_file,
            ]);
        }
        else {
            return Err(LkError::unsupported_platform())
        }
        Ok(command.to_string())
    }

    fn process_response(&self, _host: Host, response: &connection::ResponseMessage) -> Result<CommandResult, String> {
        if response.return_code == 0 {
            Ok(CommandResult::new_info(String::from("Image tag changed. Run Up to apply.")))
        }
        else if response.message.trim().is_empty() {
            Err(String::from("Current image was not found exactly once under the service. \
                              If the file was already changed, run Up first."))
        }
        else {
            Err(response.message.clone())
        }
    }
}

impl SetImageTag {
    /// Service block ends at the next line with same or lower indentation. Only image-key directly under a service
    /// in the services-section is changed. Changed lines are printed.
    pub fn sed_program(service: &str, image: &str, new_image: &str) -> String {
        let service_pattern = service.replace('.', "\\.");
        let image_pattern = image.replace('.', "\\.");
        let service_blocks = (1..=8).map(|indent| format!(
            "/^ {{{indent}}}{service_pattern}:[[:space:]]*(#.*)?$/,/^ {{0,{indent}}}[^ #]/ \
             s|^( {{{}}}image:[[:space:]]+)([\"']?){image_pattern}\\2([[:space:]]*(#.*)?)$|\
             \\1\\2{new_image}\\2\\3|w /dev/stdout",
            indent * 2
        )).collect::<Vec<_>>().join("\n");
        format!("/^services:/,/^[^ #]/ {{\n{service_blocks}\n}}")
    }
}
