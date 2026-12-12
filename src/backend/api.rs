/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::HashMap;

use crate::command_handler::CommandButtonData;
use crate::configuration;
use crate::error::LkError;
use crate::frontend::HostDisplayData;

//
// Traits for command backend API and local backend API.
//

pub trait CommandBackend {
    fn stop(&mut self);
    fn refresh_host_monitors(&mut self, host_id: &str);
    fn commands_for_host(&self, host_id: &str) -> Result<HashMap<String, CommandButtonData>, LkError>;
    fn command_for_host(&self, host_id: &str, command_id: &str) -> Result<Option<CommandButtonData>, LkError>;
    fn custom_commands_for_host(&self, host_id: &str) -> Result<HashMap<String, configuration::CustomCommandConfig>, LkError>;
    fn all_host_categories(&self, host_id: &str) -> Result<Vec<String>, LkError>;
    fn execute_command(&mut self, host_id: &str, command_id: &str, parameters: &[String]) -> Result<u64, LkError>;
    fn interrupt_invocation(&self, invocation_id: u64);
    fn verify_host_key(&self, host_id: &str, connector_id: &str, key_id: &str);
    fn initialize_host(&mut self, host_id: &str);
    fn initialize_hosts(&mut self) -> Result<Vec<String>, LkError>;
    fn refresh_monitors_for_command(&mut self, host_id: &str, command_id: &str) -> Result<Vec<u64>, LkError>;
    fn refresh_monitors_of_category(&mut self, host_id: &str, category: &str) -> Result<Vec<u64>, LkError>;
    fn refresh_certificate_monitors(&mut self) -> Result<Vec<u64>, LkError>;
    fn resolve_text_editor_path(&mut self, host_id: &str, command_id: &str, parameters: &[String]) -> Result<Option<String>, LkError>;
    fn download_editable_file(&mut self, host_id: &str, command_id: &str, remote_file_path: &str) -> Result<(u64, String), LkError>;
    fn upload_file(&mut self, host_id: &str, command_id: &str, local_file_path: &str, force: bool) -> Result<u64, LkError>;
    fn upload_file_from_cache(&mut self, host_id: &str, command_id: &str, remote_file_path: &str, force: bool)
        -> Result<u64, LkError>;
    fn write_cached_file(&mut self, host_id: &str, remote_file_path: &str, new_contents: Vec<u8>) -> Result<(), LkError>;
    fn remove_cached_file(&mut self, host_id: &str, remote_file_path: &str) -> Result<(), LkError>;
    fn has_cached_file_changed(&self, host_id: &str, remote_file_path: &str, new_contents: &[u8]) -> Result<bool, LkError>;

    fn local_backend(&self) -> Option<&dyn LocalBackendApi> {
        None
    }

    fn update_preferences(&mut self, _preferences: &configuration::Preferences) {}
}

pub trait ConfigBackend {
    fn get_config(&self) -> Result<(configuration::Configuration, configuration::Hosts, configuration::Groups), LkError>;

    fn update_config(
        &self,
        main_config: configuration::Configuration,
        hosts: configuration::Hosts,
        groups: configuration::Groups,
    ) -> Result<(), LkError>;

    /// Applies written configuration to managers that don't run in this process (remote core).
    /// Returns host IDs whose state was reset, like local reload.
    fn apply_config(&self) -> Result<Vec<String>, LkError> {
        Ok(Vec::new())
    }

    fn is_remote(&self) -> bool {
        false
    }

    /// Stores the secret and returns the keyring placeholder to write into configuration.
    /// `source_id` is `host:<id>` or `group:<id>`. Secrets can't be read back, so UI uses replace-only edit.
    fn store_secret(&self, source_id: &str, module_id: &str, setting_key: &str, secret_value: &str) -> Result<String, LkError>;

    fn remove_secret(&self, source_id: &str, module_id: &str, setting_key: &str) -> Result<(), LkError>;
}

/// Send so a replaced backend can be stopped in the background.
pub trait MetricsBackend: Send {
    fn get_metrics(&mut self, host_id: &str, monitor_id: &str, start_time: i64, end_time: i64) -> Result<u64, LkError>;
    fn get_alerts(
        &mut self,
        host_id: &str,
        monitor_id: &str,
        search_text: &str,
        start_time: i64,
        end_time: i64,
    ) -> Result<u64, LkError>;

    /// Remote core applies preferences, ingests updates and manages its metrics server on its own side.
    fn apply_preferences(&mut self, _preferences: &configuration::Preferences) -> Result<(), LkError> {
        Ok(())
    }

    fn ingest_host_update(&mut self, _display_data: &HostDisplayData) {}

    fn stop(&mut self) -> Result<(), LkError> {
        Ok(())
    }
}

pub trait LocalBackendApi {
    fn remote_terminal_command(&self, host_id: &str, command_id: &str, parameters: &[String]) -> crate::utils::ShellCommand;
    fn open_external_terminal(&self, host_id: &str, command_id: &str, parameters: Vec<String>);
    fn remote_text_editor_command(&self, host_id: &str, remote_file_path: &str) -> crate::utils::ShellCommand;
    fn open_external_text_editor(&self, host_id: &str, command_id: &str, local_file_path: &str) -> Result<(), LkError>;
}
