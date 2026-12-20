/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};
#[cfg(any(feature = "gui", feature = "core"))]
use std::io::Write;
#[cfg(any(feature = "gui", feature = "core"))]
use std::os::unix::prelude::PermissionsExt;
#[cfg(any(feature = "gui", feature = "core"))]
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
#[cfg(any(feature = "gui", feature = "core"))]
use std::{fs, io};

use serde::{Deserialize, Serialize};
use serde_yaml;

use crate::enums::{CoreTransportPreference, EditMode};
use crate::error::LkError;
#[cfg(any(feature = "gui", feature = "core"))]
use crate::file_handler;
use crate::host::HostSetting;
use crate::mcp_access::{McpAccessGlobal, McpAccessHostOverride};
use crate::module::PlatformInfo;
use crate::secrets_manager;
use crate::secrets_manager::{Secret, SecretStore};

#[cfg(any(feature = "gui", feature = "core"))]
const MAIN_CONFIG_FILE: &str = "config.yml";
#[cfg(any(feature = "gui", feature = "core"))]
const HOSTS_FILE: &str = "hosts.yml";
#[cfg(any(feature = "gui", feature = "core"))]
const GROUPS_FILE: &str = "groups.yml";
#[cfg(any(feature = "gui", feature = "core"))]
const CORE_CONNECTION_FILE: &str = "core-connection.yml";
#[cfg(any(feature = "gui", feature = "core"))]
const CONFIG_BACKUP_SUFFIX: &str = ".prev";
pub const DEFAULT_GROUPS_CONFIG: &str = include_str!("../groups.example.yml");
pub const DEFAULT_MAIN_CONFIG: &str = include_str!("../config.example.yml");
pub const DEFAULT_HOSTS_CONFIG: &str = include_str!("../hosts.example.yml");

/// Plaintext connector secrets keyed by the fingerprinted placeholders that `prepare_host_secrets` leaves in config.
pub type RuntimeSecrets = HashMap<String, Secret>;

/// Randomly keyed per process so that fingerprints can't be compared against precomputed values.
static SECRET_FINGERPRINT_HASHER: OnceLock<RandomState> = OnceLock::new();
pub const INTERNAL: &str = "internal";
pub const INTERNAL_SIMPLE: &str = "internal-simple";
pub const MIGRATION_VERSION: u16 = 8;

#[derive(Serialize, Debug, Deserialize, Default, Clone)]
#[serde(deny_unknown_fields)]
pub struct Configuration {
    #[serde(default)]
    pub preferences: Preferences,
    #[serde(default)]
    pub display_options: DisplayOptions,
    #[serde(default)]
    pub news: NewsConfig,
    #[serde(default, skip_serializing_if = "Configuration::is_default")]
    pub mcp_access: McpAccessGlobal,
    // Obsolete field:
    #[serde(default, skip_serializing_if = "Configuration::always")]
    pub cache_settings: Option<serde_yaml::Value>,
    #[serde(default)]
    pub schema_version: Option<u16>,
    /// Configuration errors. Will be shown to the user in the UI.
    #[serde(skip)]
    pub config_errors: Vec<String>,
}

#[derive(Serialize, Debug, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NewsFeed {
    pub name: String,
    pub url: String,
    #[serde(default = "DisplayOptions::default_to_true")]
    pub enabled: bool,
}

#[derive(Serialize, Debug, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NewsConfig {
    /// When false, polling and status-bar news are off.
    #[serde(default = "DisplayOptions::default_to_true")]
    pub enabled: bool,
    /// Seconds between feed polls. 0 disables polling (manual refresh still works).
    #[serde(default = "NewsConfig::default_refresh_interval")]
    pub refresh_interval: u64,
    #[serde(default = "NewsConfig::default_feeds")]
    pub feeds: Vec<NewsFeed>,
}

impl NewsConfig {
    pub fn default_refresh_interval() -> u64 {
        Self::default().refresh_interval
    }

    pub fn default_feeds() -> Vec<NewsFeed> {
        Self::default().feeds
    }
}

impl Default for NewsConfig {
    fn default() -> Self {
        get_default_main_config().news
    }
}

impl Default for Preferences {
    fn default() -> Self {
        let default_main_config = get_default_main_config();
        default_main_config.preferences
    }
}

impl Preferences {
    pub fn default_secrets_backend() -> String {
        String::from("keyring")
    }
}

#[derive(Serialize, Debug, Deserialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct NotificationPreferences {
    /// Outbound master switch. On by default. Desktop tray is a GUI-local setting.
    #[serde(default = "DisplayOptions::default_to_true")]
    pub enabled: bool,
    /// Desktop tray notification. Stored in the local GUI config; core ignores this.
    #[serde(default = "DisplayOptions::default_to_true")]
    pub tray: bool,
    #[serde(default)]
    pub webhook_enabled: bool,
    #[serde(default)]
    pub webhook_url: String,
    #[serde(default)]
    pub webhook_secret: String,
    #[serde(default)]
    pub slack_mattermost_enabled: bool,
    #[serde(default)]
    pub slack_mattermost_url: String,
    #[serde(default)]
    pub discord_enabled: bool,
    #[serde(default)]
    pub discord_url: String,
    #[serde(default)]
    pub matrix_enabled: bool,
    #[serde(default)]
    pub matrix_homeserver: String,
    #[serde(default)]
    pub matrix_access_token: String,
    #[serde(default)]
    pub matrix_room_id: String,
    /// Minimum `to_level` that triggers a notification (Criticality name). Default Warning.
    #[serde(default = "NotificationPreferences::default_min_criticality")]
    pub min_criticality: String,
}

impl NotificationPreferences {
    fn default_min_criticality() -> String {
        String::from("Warning")
    }

    pub fn outbound_enabled(&self) -> bool {
        self.enabled && self.webhook_enabled && !self.webhook_url.is_empty()
    }
}

impl Default for NotificationPreferences {
    fn default() -> Self {
        Self {
            enabled: true,
            tray: true,
            webhook_enabled: false,
            webhook_url: String::new(),
            webhook_secret: String::new(),
            slack_mattermost_enabled: false,
            slack_mattermost_url: String::new(),
            discord_enabled: false,
            discord_url: String::new(),
            matrix_enabled: false,
            matrix_homeserver: String::new(),
            matrix_access_token: String::new(),
            matrix_room_id: String::new(),
            min_criticality: Self::default_min_criticality(),
        }
    }
}

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(deny_unknown_fields)]
pub struct Groups {
    pub groups: BTreeMap<String, ConfigGroup>,
}

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(deny_unknown_fields)]
pub struct Hosts {
    pub hosts: BTreeMap<String, HostSettings>,
    /// Used in testing to skip collecting platform info.
    /// Could be used as an optimization in normal operations too.
    #[serde(default, skip_serializing_if = "Configuration::always")]
    pub predefined_platforms: BTreeMap<String, PlatformInfo>,
    #[serde(default, skip_serializing_if = "Configuration::is_default")]
    pub certificate_monitors: Vec<String>,
}

#[derive(Serialize, Debug, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct EditorPreferences {
    pub edit_mode: EditMode,
    #[serde(default = "EditorPreferences::default_font_size")]
    pub font_size: u32,
    #[serde(default = "EditorPreferences::default_word_wrap")]
    pub word_wrap: bool,
}

impl EditorPreferences {
    fn default_font_size() -> u32 {
        12
    }

    fn default_word_wrap() -> bool {
        true
    }
}

impl Default for EditorPreferences {
    fn default() -> Self {
        Self {
            edit_mode: EditMode::default(),
            font_size: EditorPreferences::default_font_size(),
            word_wrap: EditorPreferences::default_word_wrap(),
        }
    }
}

/// Desktop-owned SSH identity for reaching lightkeeper-core.
/// Password / key-passphrase may be plaintext (lab) or `keyring:` placeholders (desktop keyring).
#[derive(Serialize, Debug, Deserialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CoreConnectionProfile {
    /// Resolvable SSH hostname or IP (libssh2 does not apply OpenSSH `Host` aliases).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub host: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// Optional remote core socket path. When unset, discovered over SSH.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_socket_path: Option<String>,
    #[serde(default, skip_serializing_if = "Configuration::is_default")]
    pub transport: CoreTransportPreference,
    #[serde(default, skip_serializing_if = "Configuration::is_default")]
    pub auto_connect: bool,
    /// Password or `keyring:` placeholder. Empty / unset means not used (try key or agent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private_key_path: Option<String>,
    /// Passphrase or `keyring:` placeholder for `private_key_path`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private_key_passphrase: Option<String>,
    /// SSH-agent identity comment filter (same as ssh connector `agent_key_identifier`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_key_identifier: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub saved_core_addresses: Vec<String>,
}

impl Default for CoreConnectionProfile {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: None,
            username: None,
            remote_socket_path: None,
            transport: CoreTransportPreference::default(),
            auto_connect: false,
            password: None,
            private_key_path: None,
            private_key_passphrase: None,
            agent_key_identifier: None,
            saved_core_addresses: Vec::new(),
        }
    }
}

impl CoreConnectionProfile {
    pub fn is_configured(&self) -> bool {
        !self.host.is_empty()
    }

    #[cfg(any(feature = "gui", feature = "core"))]
    pub fn read(config_dir: &str) -> io::Result<Self> {
        let config_dir = if config_dir.is_empty() {
            file_handler::get_config_dir()
        }
        else {
            Path::new(config_dir).to_path_buf()
        };
        let path = config_dir.join(CORE_CONNECTION_FILE);
        if !path.exists() {
            return Ok(Self::default());
        }

        log::info!("Reading core connection profile from {}", path.display());
        let contents = fs::read_to_string(path)?;
        serde_yaml::from_str(&contents).map_err(|error| io::Error::new(io::ErrorKind::Other, error.to_string()))
    }

    #[cfg(any(feature = "gui", feature = "core"))]
    pub fn write(&self, config_dir: &str) -> io::Result<()> {
        let config_dir = if config_dir.is_empty() {
            file_handler::get_config_dir()
        }
        else {
            Path::new(config_dir).to_path_buf()
        };
        fs::create_dir_all(&config_dir)?;
        let path = config_dir.join(CORE_CONNECTION_FILE);
        let contents = serde_yaml::to_string(self).map_err(|error| io::Error::new(io::ErrorKind::Other, error.to_string()))?;
        fs::write(&path, contents)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        log::info!("Updated core connection profile {}", path.display());
        Ok(())
    }
}

#[derive(Serialize, Debug, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    #[serde(default)]
    pub use_sandbox_mode: bool,
    pub refresh_hosts_on_start: bool,
    /// Interval in seconds for refreshing monitors of hosts that allow it. 0 disables auto-refresh.
    #[serde(default)]
    pub auto_refresh_interval: u64,
    /// Interval in seconds for refreshing certificate monitors. 0 disables auto-refresh.
    #[serde(default)]
    pub cert_monitor_refresh_interval: u64,
    pub use_remote_editor: bool,
    pub sudo_remote_editor: bool,
    pub remote_text_editor: String,
    /// Command to run when launching a text editor. "internal" is a special value that uses the internal editor.
    pub text_editor: String,
    /// Command to run when launching a terminal. "internal" is a special value that uses the internal terminal.
    pub terminal: String,
    pub terminal_args: Vec<String>,
    /// Local desktop secrets backend for new writes: "keyring" or "plaintext". Remote core forces secretsfile in-session.
    #[serde(default = "Preferences::default_secrets_backend")]
    pub secrets_backend: String,
    #[serde(default = "DisplayOptions::default_to_true")]
    pub close_to_tray: bool,
    /// Obsolete for UI; mirrored from `notifications.tray` when saving. Kept for older configs.
    #[serde(default = "DisplayOptions::default_to_true")]
    pub show_monitor_notifications: bool,
    #[serde(default)]
    pub notifications: NotificationPreferences,
    #[serde(default)]
    pub show_charts: bool,
    #[serde(default = "DisplayOptions::default_to_true")]
    pub show_chart_threshold_lines: bool,
    /// Lightkeeper Pro license key.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub license_key: String,
    #[serde(default)]
    pub editor_preferences: EditorPreferences,
    // Obsolete. Moved to core-connection.yml.
    #[serde(default, skip_serializing_if = "Configuration::always")]
    pub saved_core_addresses: Vec<String>,
    #[serde(default, skip_serializing_if = "Configuration::always")]
    pub core_connection: CoreConnectionProfile,
}

#[derive(Serialize, Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct DisplayOptions {
    #[serde(default)]
    pub qtquick_style: String,
    #[serde(default)]
    pub hide_info_notifications: bool,
    // Currently not writing everything in the config file since they are not user-configurable.
    #[serde(default, skip_serializing_if = "Configuration::always")]
    // TODO: could be a list and 'priority' removed.
    pub categories: HashMap<String, Category>,
    #[serde(default = "DisplayOptions::default_to_true")]
    pub show_status_bar: bool,
    #[serde(default, skip_serializing_if = "Configuration::always")]
    pub chart_categories: Vec<ChartCategory>,
    /// Obsolete. Moved to Preferences.
    #[serde(default, skip_serializing_if = "Configuration::always")]
    pub show_charts: bool,
    #[serde(default = "DisplayOptions::default_main_view_split_ratio")]
    pub main_view_split_ratio: f64,
    /// Desktop GUI only: categories that auto-expand to two grid rows when content overflows.
    /// Kept in the local main config; not written to a remote core.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub auto_expand_categories: Vec<String>,
}

impl Default for DisplayOptions {
    fn default() -> Self {
        let default_main_config = get_default_main_config();
        default_main_config.display_options
    }
}

impl DisplayOptions {
    pub fn default_to_true() -> bool {
        true
    }

    fn default_main_view_split_ratio() -> f64 {
        0.8
    }
}

#[derive(Serialize, Debug, Deserialize, Default, Clone)]
#[serde(deny_unknown_fields)]
pub struct Category {
    pub priority: u16,
    #[serde(default, skip_serializing_if = "Configuration::is_default")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Configuration::is_default")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Configuration::is_default")]
    pub command_order: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Configuration::is_default")]
    pub monitor_order: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Configuration::is_default")]
    pub collapsible_commands: Option<Vec<String>>,
}

#[derive(Serialize, Debug, Deserialize, Default, Clone)]
#[serde(deny_unknown_fields)]
pub struct ChartCategory {
    pub name: String,
    #[serde(default, skip_serializing_if = "Configuration::is_default")]
    pub monitors: Vec<String>,
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct HostSettings {
    #[serde(default)]
    pub groups: Vec<String>,
    #[serde(
        default = "HostSettings::default_address",
        skip_serializing_if = "HostSettings::is_default_address"
    )]
    pub address: String,
    #[serde(default, skip_serializing_if = "Configuration::is_default")]
    pub fqdn: String,
    #[serde(default = "DisplayOptions::default_to_true")]
    pub allow_auto_refresh: bool,
    #[serde(default, skip_serializing_if = "Configuration::is_default")]
    pub overrides: ConfigGroup,
    /// Effective configuration after merging everything. Will not be stored in config file, but is available in runtime.
    #[serde(default, skip_serializing_if = "Configuration::is_default")]
    pub effective: ConfigGroup,
    #[serde(default, skip_serializing_if = "Configuration::is_default")]
    pub mcp_access: McpAccessHostOverride,

    /// Deprecated.
    #[serde(default, skip_serializing_if = "Configuration::always")]
    pub monitors: BTreeMap<String, MonitorConfig>,
    /// Deprecated.
    #[serde(default, skip_serializing_if = "Configuration::always")]
    pub commands: BTreeMap<String, CommandConfig>,
    /// Deprecated.
    #[serde(default, skip_serializing_if = "Configuration::always")]
    pub connectors: BTreeMap<String, ConnectorConfig>,
    /// Deprecated.
    #[serde(default, skip_serializing_if = "Configuration::always")]
    pub settings: Vec<HostSetting>,
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
pub struct ConfigGroup {
    // Hashmap keys are always names/ids.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "Configuration::is_default")]
    pub monitors: BTreeMap<String, MonitorConfig>,
    #[serde(default, skip_serializing_if = "Configuration::is_default")]
    pub commands: BTreeMap<String, CommandConfig>,
    #[serde(default, skip_serializing_if = "Configuration::is_default")]
    pub custom_commands: Vec<CustomCommandConfig>,
    #[serde(default, skip_serializing_if = "Configuration::is_default")]
    pub connectors: BTreeMap<String, ConnectorConfig>,
    #[serde(default, skip_serializing_if = "Configuration::is_default")]
    pub host_settings: Vec<HostSetting>,
    #[serde(default, skip_serializing_if = "Configuration::is_default")]
    pub config_helper: ConfigHelperData,
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
pub struct ConfigHelperData {
    pub ignored_commands: Vec<String>,
    pub ignored_monitors: Vec<String>,
    pub ignored_connectors: Vec<String>,
}

impl HostSettings {
    pub fn default_address() -> String {
        String::from("0.0.0.0")
    }

    pub fn is_default_address(address: &String) -> bool {
        address.is_empty() || address == "0.0.0.0" || address == "::" || address == "[::]"
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MonitorConfig {
    #[serde(
        default = "MonitorConfig::default_version",
        skip_serializing_if = "Configuration::version_is_latest"
    )]
    pub version: String,
    #[serde(default = "MonitorConfig::default_enabled", skip_serializing_if = "MonitorConfig::is_enabled")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Configuration::is_default")]
    pub is_critical: Option<bool>,
    #[serde(default, skip_serializing_if = "Configuration::is_default")]
    pub settings: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub acknowledged: Vec<String>,
}

impl MonitorConfig {
    pub fn default_version() -> String {
        String::from("latest")
    }

    pub fn default_enabled() -> Option<bool> {
        Some(true)
    }

    pub fn is_enabled(enabled: &Option<bool>) -> bool {
        (*enabled).unwrap_or(true)
    }

    /// True when this override has nothing beyond defaults and can be dropped.
    pub fn is_empty_override(&self) -> bool {
        self.acknowledged.is_empty() && self.is_critical.is_none() && Self::is_enabled(&self.enabled) && self.settings.is_empty()
    }
}

impl Default for MonitorConfig {
    fn default() -> Self {
        MonitorConfig {
            version: MonitorConfig::default_version(),
            enabled: MonitorConfig::default_enabled(),
            is_critical: None,
            settings: BTreeMap::new(),
            acknowledged: Vec::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CommandConfig {
    #[serde(
        default = "CommandConfig::default_version",
        skip_serializing_if = "Configuration::version_is_latest"
    )]
    pub version: String,
    #[serde(default = "CommandConfig::default_enabled", skip_serializing_if = "CommandConfig::is_enabled")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Configuration::is_default")]
    pub settings: BTreeMap<String, String>,
}

impl CommandConfig {
    pub fn default_version() -> String {
        String::from("latest")
    }

    pub fn default_enabled() -> Option<bool> {
        Some(true)
    }

    pub fn is_enabled(enabled: &Option<bool>) -> bool {
        (*enabled).unwrap_or(true)
    }

    /// True when this override has nothing beyond defaults and can be dropped.
    pub fn is_empty_override(&self) -> bool {
        Self::is_enabled(&self.enabled) && self.settings.is_empty()
    }
}

impl Default for CommandConfig {
    fn default() -> Self {
        CommandConfig {
            version: CommandConfig::default_version(),
            enabled: CommandConfig::default_enabled(),
            settings: BTreeMap::new(),
        }
    }
}

#[derive(Default, Serialize, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CustomCommandConfig {
    pub name: String,
    pub description: String,
    pub command: String,
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ConnectorConfig {
    #[serde(default, skip_serializing_if = "Configuration::is_default")]
    pub settings: BTreeMap<String, String>,
    /// Runtime-only. Set when the connector's secrets can't be resolved.
    #[serde(skip)]
    pub disabled: bool,
}

impl Configuration {
    #![cfg_attr(any(), rustfmt::skip)]
    #[cfg(any(feature = "gui", feature = "core"))]
    pub fn read(config_dir: &str) -> io::Result<(Configuration, Hosts, Groups)> {
        let config_dir = if config_dir.is_empty() {
            file_handler::get_config_dir()
        }
        else {
            Path::new(config_dir).to_path_buf()
        };

        let main_config_file_path = config_dir.join(MAIN_CONFIG_FILE);
        let hosts_file_path = config_dir.join(HOSTS_FILE);
        let groups_file_path = config_dir.join(GROUPS_FILE);
        let old_templates_file_path = config_dir.join("templates.yml");

        // If main configuration is missing, this is probably the first run, so create initial configurations.
        if fs::metadata(&main_config_file_path).is_err() {
            Self::write_initial_config(&config_dir)?;
        }
        else if fs::metadata(config_dir.join("templates.yml")).is_ok() {
            log::warn!("Old templates.yml configuration file found. Renaming old configuration files and reinitializing.");

            // This is the old groups.yml file. Rename old files with .old suffix and do a new init.
            fs::rename(&main_config_file_path, config_dir.join(format!("{}.old", MAIN_CONFIG_FILE)))?;
            fs::rename(&hosts_file_path, config_dir.join(format!("{}.old", HOSTS_FILE)))?;
            fs::rename(old_templates_file_path, config_dir.join("templates.yml.old"))?;

            Self::write_initial_config(&config_dir)?;
        }

        // Make sure directory is protected from reading by others.
        if let Err(error) = fs::set_permissions(&config_dir, fs::Permissions::from_mode(0o700)) {
            log::error!("Error while setting config directory permissions: {}", error);
        }

        Self::migrate_known_hosts_format(&config_dir);

        log::info!("Reading main configuration from {}", main_config_file_path.display());
        let config_contents = fs::read_to_string(main_config_file_path)?;

        let mut main_config = serde_yaml::from_str::<Configuration>(config_contents.as_str())
            .map_err(|error| io::Error::new(io::ErrorKind::Other, error.to_string()))?;
        let migrated_notifications =
            Self::migrate_legacy_notification_preferences(config_contents.as_str(), &mut main_config);

        // Display options like chart_categories are app defaults and omitted from config files.
        Self::apply_builtin_display_options(&mut main_config);

        log::info!("Reading host configuration from {}", hosts_file_path.display());
        let hosts_contents = fs::read_to_string(hosts_file_path)?;
        let mut hosts = serde_yaml::from_str::<Hosts>(hosts_contents.as_str())
            .map_err(|error| io::Error::new(io::ErrorKind::Other, error.to_string()))?;

        log::info!("Reading group configuration from {}", groups_file_path.display());
        let groups_contents = fs::read_to_string(groups_file_path)?;
        let mut all_groups = serde_yaml::from_str::<Groups>(groups_contents.as_str())
            .map_err(|error| io::Error::new(io::ErrorKind::Other, error.to_string()))?;

        let schema_outdated = Self::is_schema_outdated(main_config.schema_version);
        if schema_outdated {
            Self::upgrade_schema(&mut main_config, &mut all_groups);
        }
        if migrated_notifications || schema_outdated {
            // If writes fail, log errors but continue with the in-memory upgrade.
            let config_dir_string = config_dir.to_string_lossy().into_owned();
            if let Err(error) = Self::write_main_config(&config_dir_string, &main_config) {
                log::error!("Failed to write main configuration after schema upgrade: {}", error);
            }
            if schema_outdated {
                if let Err(error) = Self::write_groups_config(&config_dir_string, &all_groups) {
                    log::error!("Failed to write groups configuration after schema upgrade: {}", error);
                }
            }
        }

        // Check there are no invalid group references.
        let invalid_groups = hosts.hosts.values()
            .flat_map(|host_config| host_config.groups.clone())
            .filter(|group_id| !all_groups.groups.contains_key(group_id))
            .collect::<Vec<String>>();
        if !invalid_groups.is_empty() {
            let error_message = format!("Invalid group references: {}", invalid_groups.join(", "));
            return Err(io::Error::new(io::ErrorKind::Other, error_message));
        }

        // Merge config groups to form the final, effective config.
        // Keyring placeholders are left unresolved here; call prepare_host_secrets before
        // runtime connector setup. Only connectors receive the plaintext so config/UI paths do not hold it.
        for (_, host_config) in hosts.hosts.iter_mut() {
            host_config.effective = Self::get_effective_group_config(host_config, &all_groups.groups);

            // Old, deprecated host overrides.
            let old_overrides = ConfigGroup {
                commands: host_config.commands.clone(),
                monitors: host_config.monitors.clone(),
                connectors: host_config.connectors.clone(),
                custom_commands: Vec::new(),
                host_settings: host_config.settings.clone(),
                ..Default::default()
            };

            // New host overrides.
            host_config.overrides = Self::merge_group_config(&old_overrides, &host_config.overrides);

            // Clear old, deprecated settings.
            host_config.commands = BTreeMap::new();
            host_config.monitors = BTreeMap::new();
            host_config.connectors = BTreeMap::new();
            host_config.settings = Vec::new();
        }

        for (group_id, group) in &all_groups.groups {
            for (connector_id, connector) in &group.connectors {
                for (key, value) in &connector.settings {
                    if secrets_manager::uses_inactive_backend(value, secrets_manager::KEYRING_PREFIX) {
                        main_config.config_errors.push(format!(
                            "Secret '{}/{}/{}' uses an incompatible secrets backend and needs to be re-entered",
                            group_id, connector_id, key
                        ));
                    }
                }
            }
        }

        Ok((main_config, hosts, all_groups))
    }

    /// Looks up secret placeholders in `hosts.*.effective` connectors for runtime use.
    /// Placeholders get a fingerprint suffix so that config comparisons still notice changed secrets,
    /// while plaintext is returned separately and should only be handed to connectors.
    /// Connectors with secrets that can't be resolved are marked disabled. Returns errors paired with host IDs.
    pub fn prepare_host_secrets(hosts: &mut Hosts, secret_store: Arc<dyn SecretStore>) -> (RuntimeSecrets, Vec<(String, LkError)>) {
        let active_prefix = secret_store.identifier_prefix();
        let mut secrets = secrets_manager::SecretsManager::new(secret_store);
        let mut runtime_secrets = RuntimeSecrets::new();
        let mut errors = Vec::new();
        for (host_id, host_config) in hosts.hosts.iter_mut() {
            let host_errors = Self::prepare_effective_config_secrets(
                host_id,
                &mut host_config.effective,
                &mut secrets,
                &mut runtime_secrets,
                active_prefix,
            );
            errors.extend(host_errors.into_iter().map(|error| (host_id.clone(), error)));
        }
        (runtime_secrets, errors)
    }

    fn prepare_effective_config_secrets(
        host_id: &str,
        effective: &mut ConfigGroup,
        secrets: &mut secrets_manager::SecretsManager,
        runtime_secrets: &mut RuntimeSecrets,
        active_prefix: &str,
    ) -> Vec<LkError> {
        let hasher = SECRET_FINGERPRINT_HASHER.get_or_init(RandomState::new);
        let mut errors = Vec::new();
        for (connector_id, connector_config) in effective.connectors.iter_mut() {
            let mut resolved = Vec::new();
            let mut connector_errors = Vec::new();
            for (key, value) in connector_config.settings.iter() {
                let prefix = format!("Host {}, connector {} secret '{}'", host_id, connector_id, key);
                if let Some(lookup_key) = value.strip_prefix(active_prefix) {
                    match secrets.get(lookup_key) {
                        Ok(Some(secret)) => {
                            let tagged_placeholder = format!("{}#{:016x}", value, hasher.hash_one(&*secret));
                            resolved.push((key.clone(), tagged_placeholder, secret));
                        }
                        Ok(None) => connector_errors.push(format!("{} not found", prefix)),
                        Err(error) => connector_errors.push(format!("{} could not be read: {}", prefix, error)),
                    }
                }
                else if secrets_manager::uses_inactive_backend(value, active_prefix) {
                    connector_errors.push(format!("{} uses an incompatible secrets backend", prefix));
                }
            }

            if !connector_errors.is_empty() {
                for message in connector_errors {
                    log::error!("{}", message);
                    errors.push(LkError::other(message));
                }
                connector_config.disabled = true;
                continue;
            }

            for (key, tagged_placeholder, secret) in resolved {
                connector_config.settings.insert(key, tagged_placeholder.clone());
                runtime_secrets.insert(tagged_placeholder, secret);
            }
        }
        errors
    }

    /// Merge groups and host overrides. Does not drop disabled modules.
    pub fn merge_host_configuration(host_config: &HostSettings, all_groups: &BTreeMap<String, ConfigGroup>) -> ConfigGroup {
        let mut merged = ConfigGroup::default();

        for group_id in host_config.groups.iter() {
            match all_groups.get(group_id) {
                Some(group_config) => {
                    merged = Self::merge_group_config(&merged, group_config);
                }
                None => {
                    log::error!("Group {} not found when creating effective configuration", group_id);
                }
            }
        }

        // Old, deprecated host overrides.
        let old_overrides = ConfigGroup {
            commands: host_config.commands.clone(),
            monitors: host_config.monitors.clone(),
            connectors: host_config.connectors.clone(),
            custom_commands: Vec::new(),
            host_settings: host_config.settings.clone(),
            ..Default::default()
        };

        let all_overrides = Self::merge_group_config(&old_overrides, &host_config.overrides);
        Self::merge_group_config(&merged, &all_overrides)
    }

    /// Groups only (no host monitor/command overrides). Keeps disabled modules for override UI.
    pub fn get_group_baseline_config(host_config: &HostSettings, all_groups: &BTreeMap<String, ConfigGroup>) -> ConfigGroup {
        let mut merged = ConfigGroup::default();

        for group_id in host_config.groups.iter() {
            match all_groups.get(group_id) {
                Some(group_config) => {
                    merged = Self::merge_group_config(&merged, group_config);
                }
                None => {
                    log::error!("Group {} not found when creating group baseline configuration", group_id);
                }
            }
        }

        merged
    }

    /// Effective config for runtime: merged groups + overrides, with disabled modules removed.
    pub fn get_effective_group_config(host_config: &HostSettings, all_groups: &BTreeMap<String, ConfigGroup>) -> ConfigGroup {
        let mut effective_config = Self::merge_host_configuration(host_config, all_groups);
        Self::strip_disabled_modules(&mut effective_config);
        effective_config
    }

    fn strip_disabled_modules(config: &mut ConfigGroup) {
        config.monitors.retain(|_, monitor| MonitorConfig::is_enabled(&monitor.enabled));
        config.commands.retain(|_, command| CommandConfig::is_enabled(&command.enabled));
    }

    /// Merges configuration groups, second parameter will overwrite conflicting contents from first.
    pub fn merge_group_config(first_config: &ConfigGroup, second_config: &ConfigGroup) -> ConfigGroup {
        let mut result = first_config.clone();

        second_config.monitors.iter().for_each(|(monitor_id, new_config)| {
            let mut merged_config = first_config.monitors.get(monitor_id).cloned().unwrap_or_default();
            merged_config.settings.extend(new_config.settings.clone());
            merged_config.enabled = new_config.enabled.clone();
            if new_config.is_critical.is_some() {
                merged_config.is_critical = new_config.is_critical;
            }
            for entry in new_config.acknowledged.iter() {
                if !merged_config.acknowledged.contains(entry) {
                    merged_config.acknowledged.push(entry.clone());
                }
            }
            result.monitors.insert(monitor_id.clone(), merged_config);
        });

        second_config.commands.iter().for_each(|(command_id, new_config)| {
            let mut merged_config = first_config.commands.get(command_id).cloned().unwrap_or_default();
            merged_config.settings.extend(new_config.settings.clone());
            merged_config.version = new_config.version.clone();
            merged_config.enabled = new_config.enabled.clone();
            result.commands.insert(command_id.clone(), merged_config);
        });

        second_config.connectors.iter().for_each(|(connector_id, new_config)| {
            let mut merged_config = first_config.connectors.get(connector_id).cloned().unwrap_or_default();
            merged_config.settings.extend(new_config.settings.clone());
            result.connectors.insert(connector_id.clone(), merged_config);
        });

        second_config.custom_commands.iter().for_each(|new_config| {
            result.custom_commands.push(new_config.clone());
        });

        if second_config.host_settings.len() > 0 {
            result.host_settings = second_config.host_settings.clone();
        }

        result
    }

    /// Pre-v1 configs stored tray alerts in `show_monitor_notifications` and had no `notifications` block.
    /// Older notification configs used a non-empty webhook URL as the enable switch.
    #[cfg(any(feature = "gui", feature = "core"))]
    fn migrate_legacy_notification_preferences(config_contents: &str, main_config: &mut Configuration) -> bool {
        let Ok(root) = serde_yaml::from_str::<serde_yaml::Value>(config_contents) else {
            return false;
        };
        let notifications = root
            .get("preferences")
            .and_then(|preferences| preferences.get("notifications"));
        if notifications.is_none() {
            main_config.preferences.notifications.enabled = true;
            main_config.preferences.notifications.tray = main_config.preferences.show_monitor_notifications;
            return true;
        }
        let has_webhook_enabled = notifications
            .and_then(|settings| settings.get("webhook_enabled"))
            .is_some();
        if !has_webhook_enabled && !main_config.preferences.notifications.webhook_url.is_empty() {
            main_config.preferences.notifications.webhook_enabled = true;
            return true;
        }
        false
    }

    /// Rewrites `[host]:22` entries in known_hosts to plain `host` format
    /// to match OpenSSH convention (bracketed format is only for non-standard ports).
    #[cfg(any(feature = "gui", feature = "core"))]
    fn migrate_known_hosts_format(config_dir: &Path) {
        let known_hosts_path = config_dir.join("known_hosts");
        let contents = match fs::read_to_string(&known_hosts_path) {
            Ok(contents) => contents,
            Err(_) => return,
        };

        let mut changed = false;
        let migrated: String = contents.lines().map(|line| {
            if let Some(rest) = line.strip_prefix('[') {
                if let Some(pos) = rest.find("]:22 ") {
                    changed = true;
                    return format!("{}{}", &rest[..pos], &rest[pos + 4..]);
                }
            }
            line.to_string()
        }).collect::<Vec<_>>().join("\n");

        if changed {
            let migrated = if contents.ends_with('\n') {
                format!("{}\n", migrated)
            }
            else {
                migrated
            };
            if let Err(error) = fs::write(&known_hosts_path, migrated) {
                log::error!("Failed to migrate known_hosts: {}", error);
            }
            else {
                log::info!("Migrated known_hosts entries from [host]:22 to plain host format");
            }
        }
    }

    #[cfg(any(feature = "gui", feature = "core"))]
    pub fn write_initial_config(config_dir: &PathBuf) -> io::Result<()> {
        let main_config_file_path = config_dir.join(MAIN_CONFIG_FILE);
        let hosts_file_path = config_dir.join(HOSTS_FILE);
        let groups_file_path = config_dir.join(GROUPS_FILE);

        fs::create_dir_all(config_dir)?;

        let main_config_file = fs::OpenOptions::new().write(true).create_new(true).open(main_config_file_path.clone());
        match main_config_file {
            Ok(mut file) => {
                if let Err(error) = file.write_all(DEFAULT_MAIN_CONFIG.as_bytes()) {
                    let message = format!(
                        "Failed to write main configuration file {}: {}",
                        main_config_file_path.to_string_lossy(),
                        error
                    );
                    return Err(io::Error::new(io::ErrorKind::Other, message));
                }
                else {
                    log::info!("Created new main configuration file {}", main_config_file_path.to_string_lossy());
                }
            }
            Err(error) => {
                let message = format!(
                    "Failed to create main configuration file {}: {}",
                    main_config_file_path.to_string_lossy(),
                    error
                );
                return Err(io::Error::new(io::ErrorKind::Other, message));
            }
        }

        let hosts_config_file = fs::OpenOptions::new().write(true).create_new(true).open(hosts_file_path.clone());
        match hosts_config_file {
            Ok(mut file) => {
                if let Err(error) = file.write_all(DEFAULT_HOSTS_CONFIG.as_bytes()) {
                    let message = format!("Failed to write host configuration file {}: {}", hosts_file_path.to_string_lossy(), error);
                    return Err(io::Error::new(io::ErrorKind::Other, message));
                }
                else {
                    fs::set_permissions(&hosts_file_path, fs::Permissions::from_mode(0o600))?;
                    log::info!("Created new host configuration file {}", hosts_file_path.to_string_lossy());
                }
            }
            Err(error) => {
                let message = format!(
                    "Failed to create host configuration file {}: {}",
                    hosts_file_path.to_string_lossy(),
                    error
                );
                return Err(io::Error::new(io::ErrorKind::Other, message));
            }
        }

        let groups_config_file = fs::OpenOptions::new().write(true).create_new(true).open(groups_file_path.clone());
        match groups_config_file {
            Ok(mut file) => {
                if let Err(error) = file.write_all(DEFAULT_GROUPS_CONFIG.as_bytes()) {
                    let message = format!(
                        "Failed to write group configuration file {}: {}",
                        groups_file_path.to_string_lossy(),
                        error
                    );
                    return Err(io::Error::new(io::ErrorKind::Other, message));
                }
                else {
                    fs::set_permissions(&groups_file_path, fs::Permissions::from_mode(0o600))?;
                    log::info!("Created new group configuration file {}", groups_file_path.to_string_lossy());
                }
            }
            Err(error) => {
                let message = format!(
                    "Failed to create group configuration file {}: {}",
                    groups_file_path.to_string_lossy(),
                    error
                );
                return Err(io::Error::new(io::ErrorKind::Other, message));
            }
        }

        Ok(())
    }

    /// Writes the hosts.yml configuration file.
    #[cfg(any(feature = "gui", feature = "core"))]
    pub fn write_hosts_config(config_dir: &String, hosts: &Hosts) -> io::Result<()> {
        let config_dir = if config_dir.is_empty() {
            file_handler::get_config_dir()
        }
        else {
            Path::new(config_dir).to_path_buf()
        };

        let hosts_file_path = config_dir.join(HOSTS_FILE);
        let hosts_config_file = fs::OpenOptions::new().write(true).truncate(true).open(hosts_file_path.clone());
        match hosts_config_file {
            Ok(mut file) => {
                let mut sanitized_hosts = hosts.clone();
                sanitized_hosts
                    .hosts
                    .values_mut()
                    .for_each(|host| host.effective = ConfigGroup::default());

                let hosts_config = serde_yaml::to_string(&sanitized_hosts)
                    .map_err(|error| io::Error::new(io::ErrorKind::Other, error.to_string()))?;

                if let Err(error) = file.write_all(hosts_config.as_bytes()) {
                    let message = format!("Failed to write host configuration file {}: {}", hosts_file_path.to_string_lossy(), error);
                    return Err(io::Error::new(io::ErrorKind::Other, message));
                }
                else {
                    fs::set_permissions(&hosts_file_path, fs::Permissions::from_mode(0o600))?;
                    log::info!("Updated host configuration file {}", hosts_file_path.to_string_lossy());
                }
            }
            Err(error) => {
                let message = format!("Failed to open host configuration file {}: {}", hosts_file_path.to_string_lossy(), error);
                return Err(io::Error::new(io::ErrorKind::Other, message));
            }
        }

        Ok(())
    }

    /// Writes the groups.yml configuration file.
    #[cfg(any(feature = "gui", feature = "core"))]
    pub fn write_groups_config(config_dir: &String, groups: &Groups) -> io::Result<()> {
        let config_dir = if config_dir.is_empty() {
            file_handler::get_config_dir()
        }
        else {
            Path::new(config_dir).to_path_buf()
        };

        let groups_file_path = config_dir.join(GROUPS_FILE);
        let groups_config_file = fs::OpenOptions::new().write(true).truncate(true).open(groups_file_path.clone());
        match groups_config_file {
            Ok(mut file) => {
                let groups_config = serde_yaml::to_string(groups)
                    .map_err(|error| io::Error::new(io::ErrorKind::Other, error.to_string()))?;

                if let Err(error) = file.write_all(groups_config.as_bytes()) {
                    let message = format!(
                        "Failed to write group configuration file {}: {}",
                        groups_file_path.to_string_lossy(),
                        error
                    );
                    return Err(io::Error::new(io::ErrorKind::Other, message));
                }
                else {
                    fs::set_permissions(&groups_file_path, fs::Permissions::from_mode(0o600))?;
                    log::info!("Updated group configuration file {}", groups_file_path.to_string_lossy());
                }
            }
            Err(error) => {
                let message = format!(
                    "Failed to open group configuration file {}: {}",
                    groups_file_path.to_string_lossy(),
                    error
                );
                return Err(io::Error::new(io::ErrorKind::Other, message));
            }
        }

        Ok(())
    }

    /// Writes the config.yml configuration file.
    #[cfg(any(feature = "gui", feature = "core"))]
    pub fn write_main_config(config_dir: &String, config: &Configuration) -> io::Result<()> {
        let config_dir = if config_dir.is_empty() {
            file_handler::get_config_dir()
        }
        else {
            Path::new(config_dir).to_path_buf()
        };

        let main_config_file_path = config_dir.join(MAIN_CONFIG_FILE);
        let main_config_file = fs::OpenOptions::new().write(true).truncate(true).open(main_config_file_path.clone());
        match main_config_file {
            Ok(mut file) => {
                // Display options are currently not really user-configurable.
                let mut actual_display_options = get_default_main_config().display_options;
                // Exceptions. Allow some to be configurable.
                actual_display_options.show_status_bar = config.display_options.show_status_bar;
                actual_display_options.main_view_split_ratio = config.display_options.main_view_split_ratio;
                actual_display_options.auto_expand_categories = config.display_options.auto_expand_categories.clone();

                let config_without_display_options = Configuration {
                    preferences: config.preferences.clone(),
                    news: config.news.clone(),
                    mcp_access: config.mcp_access.clone(),
                    cache_settings: config.cache_settings.clone(),
                    display_options: actual_display_options,
                    schema_version: config.schema_version.clone(),
                    config_errors: Vec::new(),
                };

                let main_config = serde_yaml::to_string(&config_without_display_options)
                    .map_err(|error| io::Error::new(io::ErrorKind::Other, error.to_string()))?;

                if let Err(error) = file.write_all(main_config.as_bytes()) {
                    let message = format!(
                        "Failed to write main configuration file {}: {}",
                        main_config_file_path.to_string_lossy(),
                        error
                    );
                    return Err(io::Error::new(io::ErrorKind::Other, message));
                }
                else {
                    log::info!("Updated main configuration file {}", main_config_file_path.to_string_lossy());
                }
            }
            Err(error) => {
                let message = format!(
                    "Failed to open main configuration file {}: {}",
                    main_config_file_path.to_string_lossy(),
                    error
                );
                return Err(io::Error::new(io::ErrorKind::Other, message));
            }
        }

        Ok(())
    }

    /// Backs up all three config files, writes them, then re-reads to validate.
    /// Restores backups if any write or validation fails. Clears backups on success.
    #[cfg(any(feature = "gui", feature = "core"))]
    pub fn write_all_configs_transactional(
        config_dir: &String,
        main: &Configuration,
        hosts: &Hosts,
        groups: &Groups,
    ) -> io::Result<()> {
        Self::backup_config_files(config_dir)?;
        if let Err(error) = (|| {
            Self::write_main_config(config_dir, main)?;
            Self::write_hosts_config(config_dir, hosts)?;
            Self::write_groups_config(config_dir, groups)?;
            Ok(())
        })() {
            if let Err(restore_error) = Self::restore_config_backups(config_dir) {
                log::error!("Failed to restore configuration backups: {}", restore_error);
            }
            return Err(error);
        }

        if let Err(error) = Self::read(config_dir) {
            if let Err(restore_error) = Self::restore_config_backups(config_dir) {
                log::error!("Failed to restore configuration backups: {}", restore_error);
            }
            return Err(error);
        }

        if let Err(error) = Self::clear_config_backups(config_dir) {
            log::warn!("Failed to clear configuration backups: {}", error);
        }
        Ok(())
    }

    /// Creates `.prev` for config.yml, hosts.yml, and groups.yml. Fails if any live file is missing.
    #[cfg(any(feature = "gui", feature = "core"))]
    pub fn backup_config_files(config_dir: &String) -> io::Result<()> {
        let config_dir = Self::resolve_config_dir(config_dir);
        for name in [MAIN_CONFIG_FILE, HOSTS_FILE, GROUPS_FILE] {
            let source = config_dir.join(name);
            if !source.exists() {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("Cannot backup missing config file {}", name),
                ));
            }
        }
        for name in [MAIN_CONFIG_FILE, HOSTS_FILE, GROUPS_FILE] {
            let source = config_dir.join(name);
            fs::copy(&source, config_dir.join(format!("{}{}", name, CONFIG_BACKUP_SUFFIX)))?;
        }
        Ok(())
    }

    /// Restores all three `.prev` backups. Fails if any backup is missing (no partial restore).
    #[cfg(any(feature = "gui", feature = "core"))]
    pub fn restore_config_backups(config_dir: &String) -> io::Result<()> {
        let config_dir = Self::resolve_config_dir(config_dir);
        for name in [MAIN_CONFIG_FILE, HOSTS_FILE, GROUPS_FILE] {
            let backup = config_dir.join(format!("{}{}", name, CONFIG_BACKUP_SUFFIX));
            if !backup.exists() {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("Cannot restore missing backup for {}", name),
                ));
            }
        }
        for name in [MAIN_CONFIG_FILE, HOSTS_FILE, GROUPS_FILE] {
            let backup = config_dir.join(format!("{}{}", name, CONFIG_BACKUP_SUFFIX));
            fs::copy(&backup, config_dir.join(name))?;
        }
        Ok(())
    }

    #[cfg(any(feature = "gui", feature = "core"))]
    pub fn clear_config_backups(config_dir: &String) -> io::Result<()> {
        let config_dir = Self::resolve_config_dir(config_dir);
        for name in [MAIN_CONFIG_FILE, HOSTS_FILE, GROUPS_FILE] {
            let backup = config_dir.join(format!("{}{}", name, CONFIG_BACKUP_SUFFIX));
            match fs::remove_file(&backup) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    #[cfg(any(feature = "gui", feature = "core"))]
    fn resolve_config_dir(config_dir: &String) -> PathBuf {
        if config_dir.is_empty() {
            file_handler::get_config_dir()
        }
        else {
            Path::new(config_dir).to_path_buf()
        }
    }

    /// Helps keep the configuration up-to-date.
    pub fn upgrade_schema(main_config: &mut Configuration, groups_config: &mut Groups) {
        let default_groups = get_default_config_groups();
        let mut schema_version = main_config.schema_version.unwrap_or_else(|| 1);
        let old_version = schema_version;

        while schema_version < MIGRATION_VERSION {
            // NOTE: Default config groups should rarely be removed since they are used in older schema upgrades.
            match schema_version {
                1 => {
                    groups_config
                        .groups
                        .entry(String::from("nixos"))
                        .or_insert(default_groups.groups["nixos"].to_owned());
                },
                // Remove linux-filebrowser-ls, which now doesn't need to be added explicitly.
                2 => {
                    groups_config
                        .groups
                        .entry(String::from("linux"))
                        .or_insert(default_groups.groups["linux"].to_owned())
                        .commands
                        .remove("linux-filebrowser-ls");
                },
                // Remove deprecated ssh monitoring module from all groups.
                3 => {
                    for group in groups_config.groups.values_mut() {
                        group.monitors.remove("ssh");
                    }
                },
                4 => {
                    for name in ["podman", "podman-compose"] {
                        if let Some(default_group) = default_groups.groups.get(name) {
                            groups_config
                                .groups
                                .entry((*name).to_string())
                                .or_insert_with(|| default_group.clone());
                        }
                        else {
                            return;
                        }
                    }
                }
                5 => {
                    if let Some(default_group) = default_groups.groups.get("haproxy") {
                        groups_config
                            .groups
                            .entry(String::from("haproxy"))
                            .or_insert_with(|| default_group.clone());
                    }
                    else {
                        return;
                    }
                }
                6 => {
                    // Avoid UI file-picker heuristic for settings ending in "_path".
                    if let Some(group) = groups_config.groups.get_mut("haproxy") {
                        if let Some(monitor) = group.monitors.get_mut("haproxy") {
                            if let Some(value) = monitor.settings.remove("socket_path") {
                                monitor.settings.entry(String::from("socket_file")).or_insert(value);
                            }
                        }
                    }
                }
                7 => {
                    // Prefer host + storage + network over the legacy linux bundle.
                    // Leave "linux" unchanged so existing hosts keep working.
                    for name in ["host", "storage", "network"] {
                        if let Some(default_group) = default_groups.groups.get(name) {
                            groups_config
                                .groups
                                .entry((*name).to_string())
                                .or_insert_with(|| default_group.clone());
                        }
                        else {
                            return;
                        }
                    }

                    // Surface default descriptions (e.g. linux deprecation) when unset.
                    for (name, default_group) in default_groups.groups.iter() {
                        if default_group.description.is_empty() {
                            continue;
                        }
                        if let Some(group) = groups_config.groups.get_mut(name) {
                            if group.description.is_empty() {
                                group.description = default_group.description.clone();
                            }
                        }
                    }
                }
                // 8 used to have a config change that was then reconsidered.
                // Don't reuse the version number.
                8 => {}
                _ => {}
            }

            schema_version += 1;
        }

        if old_version < schema_version {
            main_config.schema_version = Some(schema_version);

            log::info!("Upgraded configuration schema from version {} to {}", old_version, schema_version);
        }
    }

    pub fn is_schema_outdated(schema_version: Option<u16>) -> bool {
        if let Some(version) = schema_version {
            version < MIGRATION_VERSION
        }
        else {
            true
        }
    }

    fn is_default<T: Default + PartialEq>(t: &T) -> bool {
        t == &T::default()
    }

    fn always<T>(_t: &T) -> bool {
        true
    }

    /// Fills display options that are defined by the app and not stored in config files
    /// (`categories`, `chart_categories`, etc.), keeping the few user-editable fields.
    pub fn apply_builtin_display_options(main_config: &mut Configuration) {
        let mut display_options = get_default_main_config().display_options;
        display_options.show_status_bar = main_config.display_options.show_status_bar;
        display_options.main_view_split_ratio = main_config.display_options.main_view_split_ratio;
        display_options.auto_expand_categories = main_config.display_options.auto_expand_categories.clone();
        main_config.display_options = display_options;
    }

    pub fn version_is_latest(version: &str) -> bool {
        version == "latest"
    }
}

pub fn get_default_config_groups() -> Groups {
    serde_yaml::from_str(DEFAULT_GROUPS_CONFIG).expect("Default groups configuration is invalid YAML")
}

pub fn get_default_main_config() -> Configuration {
    serde_yaml::from_str(DEFAULT_MAIN_CONFIG).expect("Default main configuration is invalid YAML")
}
