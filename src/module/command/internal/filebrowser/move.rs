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
use crate::utils::sh_single_quoted;
use crate::utils::string_validation;
use lightkeeper_module::command_module;

#[command_module(
    name="_internal-filebrowser-move",
    version="0.0.1",
    description="Move files or directories on the remote host.",
    uses_sudo=true,
    access="write",
    exclude_from_mcp=true,
)]
pub struct FileBrowserMove {
}

impl Module for FileBrowserMove {
    fn new(_settings: &HashMap<String, String>) -> Self {
        FileBrowserMove {
        }
    }
}

impl CommandModule for FileBrowserMove {
    fn get_connector_spec(&self) -> Option<ModuleSpecification> {
        Some(ModuleSpecification::connector("ssh", "0.0.1"))
    }

    fn get_display_options(&self) -> frontend::DisplayOptions {
        frontend::DisplayOptions {
            display_style: frontend::DisplayStyle::Hidden,
            display_icon: String::from("edit-cut"),
            display_text: String::from("Move files"),
            parent_id: String::from("_internal-filebrowser-ls"),
            action: UIAction::FollowOutput,
            ..Default::default()
        }
    }

    fn get_connector_message(&self, host: Host, parameters: Vec<String>) -> Result<String, LkError> {
        if host.platform.os != platform_info::OperatingSystem::Linux {
            return Err(LkError::unsupported_platform());
        }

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

        let sudo = if host.should_use_sudo() { "sudo " } else { "" };
        let dest = match destination.ends_with('/') {
            true => destination.clone(),
            false => format!("{}/", destination),
        };

        // Directory paths from the file browser end with '/'. 
        // Strip it so rsync copies whole directories instead of just their contents.
        let quoted_sources = sources.iter()
            .map(|source| {
                let trimmed = source.trim_end_matches('/');
                let source = if trimmed.is_empty() { source.as_str() } else { trimmed };
                sh_single_quoted(source)
            })
            .collect::<Vec<_>>()
            .join(" ");

        // If every source is on the same filesystem as the destination, use a single mv.
        // If any source is on a different filesystem, use a single rsync instead.
        // One `stat` of every path. `stat -c` is missing on some BusyBox builds; both
        // GNU and BusyBox print a "Device:" line (LANG=C keeps GNU from translating it).
        // A newline in a path can make `stat` emit a fake "Device:" line and break this
        // check. The quoted path is still passed through correctly to mv, rsync, and find.
        let out_format = sh_single_quoted(download::RSYNC_OUT_FORMAT);
        let script = format!(
            concat!(
                "same_fs() {{ ",
                    "first=; ",
                    "while read -r key value _; do ",
                        "[ \"$key\" = \"Device:\" ] || continue; ",
                        "if [ -z \"$first\" ]; then first=$value; ",
                        "elif [ \"$value\" != \"$first\" ]; then return 1; fi; ",
                    "done; ",
                    "[ -n \"$first\" ] || return 2; ",
                "}}; ",
                "dst={dest}; ",
                "out=$({sudo}env LANG=C LC_ALL=C stat -- \"$dst\" {quoted_sources}) || exit 1; ",
                "printf '%s\\n' \"$out\" | same_fs; ",
                "case $? in 0) need_rsync=0 ;; 1) need_rsync=1 ;; *) exit 1 ;; esac; ",
                "if [ \"$need_rsync\" = 0 ]; then ",
                    "{sudo}mv -n -- {quoted_sources} \"$dst\" || exit $?; ",
                "else ",
                    // `--` stops option parsing so a path starting with '-' can never be
                    // treated as an rsync flag. Paths are absolute, so the ':' in any name
                    // always follows a '/' and is never mistaken for a host:path remote spec.
                    "{sudo}env LANG=C LC_ALL=C rsync -av --info=progress2 --stats ",
                    "--ignore-existing --remove-source-files {out_format} -- {quoted_sources} \"$dst\" || exit $?; ",
                    // --remove-source-files only removes files, leaving empty source
                    // directories behind, so clean those up to complete the move.
                    // Prefer -exec rmdir over -empty/-delete: both are missing on some
                    // BusyBox finds. -depth visits children first; rmdir skips non-empty.
                    "{sudo}find -- {quoted_sources} -depth -type d -exec rmdir {{}} \\; 2>/dev/null || true; ",
                "fi"
            ),
            dest = sh_single_quoted(&dest),
            sudo = sudo,
            quoted_sources = quoted_sources,
            out_format = out_format,
        );

        Ok(script)
    }

    fn process_response(&self, _host: Host, response: &ResponseMessage) -> Result<CommandResult, String> {
        if response.is_partial {
            Ok(download::process_rsync_partial_response(response, "Moving"))
        }
        else {
            Ok(download::process_rsync_final_response(response, "Move"))
        }
    }
}
