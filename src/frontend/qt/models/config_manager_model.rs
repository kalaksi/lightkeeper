/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

extern crate qmetaobject;

use qmetaobject::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::str::FromStr;
use crate::backend::ConfigBackend;
use crate::error::LkError;
use crate::secrets_manager;
use crate::utils::{update_check, VersionNumber};
use crate::{
    configuration::{self, ConfigGroup, Configuration, Groups, HostSettings, Hosts},
    enums::EditMode,
    mcp_access::{
        self, HostModuleCatalog, McpAccessGlobal, McpAccessHostOverride, McpAccessMode, McpModulesMode,
    },
    module::{Metadata, ModuleAccess, ModuleFactory, ModuleSpecification, ModuleType},
};


#[allow(non_snake_case)]
#[derive(QObject, Default)]
#[allow(dead_code)]
pub struct ConfigManagerModel {
    base: qt_base_class!(trait QObject),

    //
    // Signals
    //
    error: qt_signal!(message: QString),
    hostConfigurationChanged: qt_signal!(),
    showChartsChanged: qt_signal!(),
    showChartThresholdLinesChanged: qt_signal!(),
    autoExpandCategoriesChanged: qt_signal!(),
    updateCheckChanged: qt_signal!(),

    //
    // Common
    //
    showStatusBar: qt_property!(bool; READ showStatusBar),
    // Called only from QML.
    showCharts: qt_property!(bool; READ showCharts WRITE setShowCharts NOTIFY showChartsChanged),
    // Called only from QML.
    showChartThresholdLines: qt_property!(bool; READ showChartThresholdLines WRITE setShowChartThresholdLines NOTIFY showChartThresholdLinesChanged),
    showInfoNotifications: qt_property!(bool; READ showInfoNotifications),
    mainViewSplitRatio: qt_property!(f64; READ getMainViewSplitRatio WRITE setMainViewSplitRatio),
    autoExpandCategories: qt_property!(QStringList; READ getAutoExpandCategories NOTIFY autoExpandCategoriesChanged),
    isAutoExpandCategory: qt_method!(fn(&self, category: QString) -> bool),
    setAutoExpandCategory: qt_method!(fn(&mut self, category: QString, enabled: bool)),
    latestReleaseVersion: qt_property!(QString; READ getLatestReleaseVersion NOTIFY updateCheckChanged),
    updateAvailable: qt_property!(bool; READ isUpdateAvailable NOTIFY updateCheckChanged),
    isSandboxed: qt_method!(fn(&self) -> bool),
    isDevBuild: qt_method!(fn(&self) -> bool),
    getVersion: qt_method!(fn(&self) -> QString),
    getCurrentWorkDir: qt_method!(fn(&self) -> QString),
    startUpdateCheck: qt_method!(fn(&mut self)),

    //
    // Preferences
    //
    getPreferences: qt_method!(fn(&self) -> QVariantMap),
    setPreferences: qt_method!(fn(&self, preferences: QVariantMap)),
    setLicenseKey: qt_method!(fn(&mut self, license_key: QString)),

    //
    // MCP access (Preferences MCP tab)
    //
    getMcpAccessState: qt_method!(fn(&self) -> QString),
    setMcpAccessState: qt_method!(fn(&mut self, state_json: QString) -> bool),
    refreshMcpAccessState: qt_method!(fn(&self, state_json: QString) -> QString),
    getMcpEffectiveModuleSettings: qt_method!(fn(&self, host_id: QString, state_json: QString, module_type: QString) -> QString),
    getMcpHostEditorModules: qt_method!(fn(&self, host_id: QString, state_json: QString) -> QString),

    //
    // Certificate monitoring
    //
    getCertificateMonitors: qt_method!(fn(&self) -> QStringList),
    addCertificateMonitor: qt_method!(fn(&self, address: QString)),
    removeCertificateMonitor: qt_method!(fn(&self, address: QString)),

    getNewsConfigJson: qt_method!(fn(&self) -> QString),
    setNewsConfigJson: qt_method!(fn(&mut self, config_json: QString) -> bool),

    getSavedCoreAddresses: qt_method!(fn(&self) -> QStringList),
    addSavedCoreAddress: qt_method!(fn(&self, address: QString)),
    getCoreConnection: qt_method!(fn(&self) -> QVariantMap),
    getMcpClientConfig: qt_method!(fn(&self) -> QString),
    setCoreConnection: qt_method!(fn(&self, profile: QVariantMap)),
    storeCoreSecret: qt_method!(fn(&self, setting_key: QString, secret_value: QString) -> QVariantMap),
    removeCoreSecret: qt_method!(fn(&self, setting_key: QString)),
    secretsFieldInfo: qt_method!(fn(&self, config_value: QString) -> QString),
    coreSecretsFieldInfo: qt_method!(fn(&self, config_value: QString) -> QString),
    secretsBackendWarning: qt_method!(fn(&self, config_value: QString) -> QString),
    coreSecretsBackendWarning: qt_method!(fn(&self, config_value: QString) -> QString),

    //
    // Host configuration
    //
    addHost: qt_method!(fn(&self, host_name: QString)),
    removeHost: qt_method!(fn(&self, host_name: QString)),
    /// Returns HostSettings as JSON string, since it doesn't seem to be possible to return custom QObjects directly.
    getHostSettings: qt_method!(fn(&self, host_name: QString) -> QString),
    setHostSettings: qt_method!(fn(&self, old_host_name: QString, new_host_name: QString, host_settings_json: QString)),
    beginHostConfiguration: qt_method!(fn(&self)),
    cancelHostConfiguration: qt_method!(fn(&self)),
    endHostConfiguration: qt_method!(fn(&self)),

    getSelectedGroups: qt_method!(fn(&self, host_name: QString) -> QStringList),
    getAvailableGroups: qt_method!(fn(&self, host_name: QString) -> QStringList),
    getGroupDescription: qt_method!(fn(&self, group_name: QString) -> QString),
    updateHostGroups: qt_method!(fn(&self, host_name: QString, groups: QStringList)),

    //
    // Custom commands
    //
    getCustomCommands: qt_method!(fn(&self, host_name: QString) -> QStringList),
    updateCustomCommands: qt_method!(fn(&self, host_name: QString, custom_commands_json: QStringList)),

    //
    // Group configuration
    //
    updateGroupModules: qt_method!(fn(&self,
        group_id: QString,
        connector_settings: QString,
        monitor_settings: QString,
        command_settings: QString
    )),
    writeGroupConfiguration: qt_method!(fn(&self)),

    get_all_groups: qt_method!(fn(&self) -> QStringList),
    addGroup: qt_method!(fn(&self, group_id: QString)),
    removeGroup: qt_method!(fn(&self, group_id: QString)),
    compareToDefault: qt_method!(fn(&self, group_name: QString) -> QStringList),
    ignoreFromConfigHelper: qt_method!(fn(&self, group_name: QString, commands: QStringList, monitors: QStringList, connectors: QStringList)),

    //
    // Group configuration: modules (module IDs are unique across types)
    //
    getUnselectedModuleIds: qt_method!(fn(&self, selected_groups: QStringList, module_type: QString) -> QStringList),
    getGroupModuleIds: qt_method!(fn(&self, group_name: QString, module_type: QString) -> QStringList),
    getModuleDescription: qt_method!(fn(&self, module_id: QString) -> QString),
    moduleRequiresSudo: qt_method!(fn(&self, module_id: QString) -> bool),
    addGroupModule: qt_method!(fn(&self, group_name: QString, module_id: QString, module_type: QString)),
    getGroupModuleSettings: qt_method!(fn(&self, group_id: QString, module_id: QString) -> QStringList),
    getHostModuleSettings: qt_method!(fn(&self, host_id: QString, module_id: QString) -> QStringList),
    prepareHostSecretOverride: qt_method!(fn(&self, inherited_value: QString) -> QString),
    getEffectiveModuleSettings: qt_method!(fn(&self, host_id: QString, grouplist: QStringList, module_type: QString) -> QString),
    getHostCategoryModuleSettings: qt_method!(fn(&self, host_id: QString, category: QString, module_type: QString) -> QString),
    updateHostCategoryModuleSettings: qt_method!(fn(&self, host_id: QString, monitor_settings: QString, command_settings: QString)),
    storeGroupSecret: qt_method!(
        fn(&self, group_id: QString, module_id: QString, setting_key: QString, secret_value: QString) -> QVariantMap
    ),
    removeGroupSecret: qt_method!(fn(&self, group_id: QString, module_id: QString, setting_key: QString)),
    storeHostSecret: qt_method!(
        fn(&self, host_id: QString, module_id: QString, setting_key: QString, secret_value: QString) -> QVariantMap
    ),
    discardHostSecret: qt_method!(
        fn(&self, host_id: QString, module_id: QString, setting_key: QString, config_value: QString)
    ),
    removeHostSecret: qt_method!(fn(&self, host_id: QString, module_id: QString, setting_key: QString)),
    checkConfigErrors: qt_method!(fn(&self) -> QStringList),


    config_dir: String,
    core_connection: configuration::CoreConnectionProfile,
    main_config: Configuration,
    hosts_config: Hosts,
    hosts_config_backup: Option<Hosts>,
    groups_config: Groups,
    groups_config_backup: Option<Groups>,
    module_metadatas: Vec<Metadata>,
    module_factory: ModuleFactory,
    config_backend: Option<Box<dyn ConfigBackend>>,
    latest_release_version: QString,
}

#[allow(non_snake_case)]
impl ConfigManagerModel {
    pub fn new(
        config_dir: String,
        main_config: Configuration,
        hosts_config: Hosts,
        groups_config: Groups,
        module_metadatas: Vec<Metadata>,
        config_backend: Box<dyn ConfigBackend>,
    ) -> Self {
        let core_connection = configuration::CoreConnectionProfile::read(&config_dir).unwrap_or_else(|error| {
            ::log::error!("Failed to read core connection profile: {}", error);
            Default::default()
        });

        ConfigManagerModel {
            config_dir: config_dir,
            core_connection,
            main_config: main_config,
            hosts_config: hosts_config,
            groups_config: groups_config,
            module_metadatas: module_metadatas,
            module_factory: ModuleFactory::new(),
            config_backend: Some(config_backend),
            ..Default::default()
        }
    }

    pub fn set_config_backend(
        &mut self,
        backend: Box<dyn ConfigBackend>,
        (main_config, hosts_config, groups_config): (Configuration, Hosts, Groups),
    ) {
        let previous_show_charts = self.main_config.preferences.show_charts;
        let previous_auto_expand = self.main_config.display_options.auto_expand_categories.clone();
        self.main_config = self.with_local_desktop_preferences(main_config);
        self.hosts_config = hosts_config;
        self.groups_config = groups_config;
        self.config_backend = Some(backend);
        self.apply_preference_restrictions();
        if self.main_config.preferences.show_charts != previous_show_charts {
            self.showChartsChanged();
        }
        if self.main_config.display_options.auto_expand_categories != previous_auto_expand {
            self.autoExpandCategoriesChanged();
        }
    }

    pub fn hosts_config(&self) -> &Hosts {
        &self.hosts_config
    }

    pub fn main_config_ref(&self) -> &Configuration {
        &self.main_config
    }

    pub fn core_connection_profile(&self) -> configuration::CoreConnectionProfile {
        self.core_connection.clone()
    }

    pub fn reload_configuration(&mut self) -> Result<(Configuration, Hosts, Vec<String>), LkError> {
        ::log::info!("Reloading configuration...");
        let config_backend = self.config_backend.as_ref().unwrap();
        let reset_hosts = config_backend.apply_config()?;
        let (main_config, hosts_config, groups_config) = config_backend.get_config()?;
        let previous_show_charts = self.main_config.preferences.show_charts;
        let previous_auto_expand = self.main_config.display_options.auto_expand_categories.clone();
        self.main_config = self.with_local_desktop_preferences(main_config);
        self.hosts_config = hosts_config.clone();
        self.groups_config = groups_config;
        self.apply_preference_restrictions();
        if self.main_config.preferences.show_charts != previous_show_charts {
            self.showChartsChanged();
        }
        if self.main_config.display_options.auto_expand_categories != previous_auto_expand {
            self.autoExpandCategoriesChanged();
        }
        Ok((self.main_config.clone(), hosts_config, reset_hosts))
    }

    /// Desktop-only settings always come from the local config: launch prefs (so a remote core can't
    /// make the desktop run arbitrary commands), status-bar news, tray notifications, and GUI display tweaks.
    fn with_local_desktop_preferences(&self, mut main_config: Configuration) -> Configuration {
        match Configuration::read(&self.config_dir) {
            Ok((local_config, _, _)) => {
                {
                    let preferences = &mut main_config.preferences;
                    preferences.text_editor = local_config.preferences.text_editor;
                    preferences.terminal = local_config.preferences.terminal;
                    preferences.terminal_args = local_config.preferences.terminal_args;
                    preferences.secrets_backend = Self::sanitize_local_secrets_backend(
                        &local_config.preferences.secrets_backend,
                    );
                    preferences.notifications.tray = local_config.preferences.notifications.tray;
                    preferences.show_monitor_notifications = local_config.preferences.notifications.tray;
                }
                main_config.display_options.auto_expand_categories =
                    local_config.display_options.auto_expand_categories;
                main_config.news = local_config.news;
            }
            Err(error) => {
                ::log::error!("Failed to read local configuration, using internal editor and terminal: {}", error);
                let preferences = &mut main_config.preferences;
                preferences.text_editor = configuration::INTERNAL.to_string();
                preferences.terminal = configuration::INTERNAL.to_string();
                preferences.terminal_args = Vec::new();
                preferences.secrets_backend = configuration::Preferences::default_secrets_backend();
                preferences.notifications.tray = true;
                preferences.show_monitor_notifications = true;
                main_config.display_options.auto_expand_categories = Vec::new();
                // News is desktop-only; never keep a remote core's news settings.
                main_config.news = configuration::NewsConfig::default();
            }
        }
        main_config
    }

    fn is_remote_config_backend(&self) -> bool {
        self.config_backend.as_ref().map(|backend| backend.is_remote()).unwrap_or(false)
    }

    fn allow_external_text_editor(&self) -> bool {
        !self.main_config.preferences.use_sandbox_mode && !self.is_remote_config_backend()
    }

    fn allow_external_terminal(&self) -> bool {
        !self.main_config.preferences.use_sandbox_mode
    }

    fn allow_secrets_backend_choice(&self) -> bool {
        !self.is_remote_config_backend()
    }

    fn sanitize_local_secrets_backend(backend: &str) -> String {
        if backend == secrets_manager::PLAINTEXT_BACKEND {
            secrets_manager::PLAINTEXT_BACKEND.to_string()
        }
        else {
            secrets_manager::KEYRING_BACKEND.to_string()
        }
    }

    /// Backend used for new module/host/group secret writes this session.
    fn effective_secrets_backend(&self) -> &'static str {
        if self.is_remote_config_backend() {
            secrets_manager::SECRETSFILE_BACKEND
        }
        else if self.main_config.preferences.secrets_backend == secrets_manager::PLAINTEXT_BACKEND {
            secrets_manager::PLAINTEXT_BACKEND
        }
        else {
            secrets_manager::KEYRING_BACKEND
        }
    }

    /// Backend used for core-connection SSH secrets (always local desktop store).
    fn effective_core_secrets_backend(&self) -> &'static str {
        if self.main_config.preferences.secrets_backend == secrets_manager::PLAINTEXT_BACKEND {
            secrets_manager::PLAINTEXT_BACKEND
        }
        else {
            secrets_manager::KEYRING_BACKEND
        }
    }

    /// Session-only restrictions (sandbox / remote core). Does not overwrite the user's local desktop prefs file.
    fn apply_preference_restrictions(&mut self) {
        if !self.allow_external_text_editor() {
            if self.main_config.preferences.text_editor != configuration::INTERNAL
                && self.main_config.preferences.text_editor != configuration::INTERNAL_SIMPLE
            {
                self.main_config.preferences.text_editor = configuration::INTERNAL.to_string();
            }
        }
        if !self.allow_external_terminal() {
            self.main_config.preferences.terminal = configuration::INTERNAL.to_string();
            self.main_config.preferences.terminal_args = Vec::new();
        }
        // secrets_backend stays as the local keyring/plaintext choice; effective_secrets_backend()
        // returns secretsfile while a remote config backend is active.
        self.main_config.preferences.secrets_backend =
            Self::sanitize_local_secrets_backend(&self.main_config.preferences.secrets_backend);
    }

    /// Desktop preferences are stored locally also when the configuration backend is a remote core.
    fn write_local_desktop_preferences(&mut self) {
        let result = Configuration::read(&self.config_dir).and_then(|(mut local_config, _, _)| {
            // Launch prefs and secrets backend stay on the desktop; remote WriteConfig omits or overrides them.
            local_config.preferences.text_editor = self.main_config.preferences.text_editor.clone();
            local_config.preferences.secrets_backend = self.main_config.preferences.secrets_backend.clone();
            local_config.preferences.terminal = self.main_config.preferences.terminal.clone();
            local_config.preferences.terminal_args = self.main_config.preferences.terminal_args.clone();
            local_config.preferences.notifications.tray = self.main_config.preferences.notifications.tray;
            local_config.preferences.show_monitor_notifications = self.main_config.preferences.notifications.tray;
            local_config.display_options.auto_expand_categories =
                self.main_config.display_options.auto_expand_categories.clone();
            Configuration::write_main_config(&self.config_dir, &local_config)
        });
        if let Err(error) = result {
            self.error(QString::from(format!("Failed to write local preferences: {}", error)));
        }
    }

    fn getPreferences(&self) -> QVariantMap {
        let allow_external_text_editor = self.allow_external_text_editor();
        let allow_external_terminal = self.allow_external_terminal();
        let allow_secrets_backend_choice = self.allow_secrets_backend_choice();

        let mut preferences = QVariantMap::default();
        preferences.insert("refreshHostsOnStart".into(), self.main_config.preferences.refresh_hosts_on_start.into());
        let auto_refresh_interval = self.main_config.preferences.auto_refresh_interval as i32;
        preferences.insert("autoRefreshInterval".into(), auto_refresh_interval.into());
        let cert_monitor_refresh_interval = self.main_config.preferences.cert_monitor_refresh_interval as i32;
        preferences.insert("certMonitorRefreshInterval".into(), cert_monitor_refresh_interval.into());
        preferences.insert("useRemoteEditor".into(), self.main_config.preferences.use_remote_editor.into());
        preferences.insert("remoteTextEditor".into(), QString::from(self.main_config.preferences.remote_text_editor.clone()).into());
        preferences.insert("sudoRemoteEditor".into(), self.main_config.preferences.sudo_remote_editor.into());
        preferences.insert("textEditor".into(), QString::from(self.main_config.preferences.text_editor.clone()).into());
        preferences.insert("terminal".into(), QString::from(self.main_config.preferences.terminal.clone()).into());
        preferences.insert("terminalArgs".into(), QString::from(self.main_config.preferences.terminal_args.join(" ")).into());
        preferences.insert("allowExternalTextEditor".into(), allow_external_text_editor.into());
        preferences.insert("allowExternalTerminal".into(), allow_external_terminal.into());
        preferences.insert("textEditorHelp".into(), QString::from(if allow_external_text_editor {
            "The text editor to use when editing files locally. Integrated editor is always used with flatpak."
        } else if self.main_config.preferences.use_sandbox_mode {
            "The text editor to use when editing files locally. Only integrated editors are available in flatpak."
        } else {
            "The text editor to use when editing files locally. Only integrated editors are available with remote core."
        }).into());
        preferences.insert("terminalHelp".into(), QString::from(if allow_external_terminal {
            "Terminal to use when launching a remote shell. 'internal' is always used with flatpak."
        } else {
            "Terminal to use when launching a remote shell. Only 'internal' is available in flatpak."
        }).into());
        preferences.insert("secretsBackend".into(), QString::from(self.effective_secrets_backend()).into());
        preferences.insert("allowSecretsBackendChoice".into(), allow_secrets_backend_choice.into());
        preferences.insert(
            "secretsBackendHelp".into(),
            QString::from("Backend used to store configuration secrets such as passwords.").into(),
        );
        preferences.insert(
            "secretsBackendInfo".into(),
            QString::from(concat!(
                "Desktop keyring: stores secrets in the OS/desktop secret service.\n\n",
                "plaintext: stores secrets in configuration files (not recommended).\n\n",
                "Lightkeeper: Lightkeeper's secret store (internal encrypted file).\n\n",
                "Existing secrets are not moved when you change backend. Re-enter them to use the new one.\n",
                "Lightkeeper Core supports only \"Lightkeeper\" which uses an encrypted file stored to ",
                "core's data directory.",
            ))
            .into(),
        );
        preferences.insert("closeToTray".into(), self.main_config.preferences.close_to_tray.into());
        preferences.insert(
            "notificationsEnabled".into(),
            self.main_config.preferences.notifications.enabled.into(),
        );
        preferences.insert("notificationsTray".into(), self.main_config.preferences.notifications.tray.into());
        preferences.insert(
            "notificationsWebhookEnabled".into(),
            self.main_config.preferences.notifications.webhook_enabled.into(),
        );
        preferences.insert(
            "notificationsWebhookUrl".into(),
            QString::from(self.main_config.preferences.notifications.webhook_url.clone()).into(),
        );
        preferences.insert(
            "notificationsWebhookSecret".into(),
            QString::from(self.main_config.preferences.notifications.webhook_secret.clone()).into(),
        );
        preferences.insert(
            "notificationsSlackMattermostEnabled".into(),
            self.main_config.preferences.notifications.slack_mattermost_enabled.into(),
        );
        preferences.insert(
            "notificationsSlackMattermostUrl".into(),
            QString::from(self.main_config.preferences.notifications.slack_mattermost_url.clone()).into(),
        );
        preferences.insert(
            "notificationsDiscordEnabled".into(),
            self.main_config.preferences.notifications.discord_enabled.into(),
        );
        preferences.insert(
            "notificationsDiscordUrl".into(),
            QString::from(self.main_config.preferences.notifications.discord_url.clone()).into(),
        );
        preferences.insert(
            "notificationsMatrixEnabled".into(),
            self.main_config.preferences.notifications.matrix_enabled.into(),
        );
        preferences.insert(
            "notificationsMatrixHomeserver".into(),
            QString::from(self.main_config.preferences.notifications.matrix_homeserver.clone()).into(),
        );
        preferences.insert(
            "notificationsMatrixAccessToken".into(),
            QString::from(self.main_config.preferences.notifications.matrix_access_token.clone()).into(),
        );
        preferences.insert(
            "notificationsMatrixRoomId".into(),
            QString::from(self.main_config.preferences.notifications.matrix_room_id.clone()).into(),
        );
        preferences.insert(
            "notificationsMinCriticality".into(),
            QString::from(self.main_config.preferences.notifications.min_criticality.clone()).into(),
        );
        // Mirrored for older UI paths; tray is controlled by notifications.tray.
        preferences.insert("showMonitorNotifications".into(), self.main_config.preferences.notifications.tray.into());

        preferences.insert("showStatusBar".into(), self.main_config.display_options.show_status_bar.into());
        preferences.insert("showCharts".into(), self.main_config.preferences.show_charts.into());
        preferences.insert("showChartThresholdLines".into(), self.main_config.preferences.show_chart_threshold_lines.into());
        preferences.insert("licenseKey".into(), QString::from(self.main_config.preferences.license_key.clone()).into());

        let mut editor_preferences = QVariantMap::default();
        editor_preferences.insert("editMode".into(), QString::from(self.main_config.preferences.editor_preferences.edit_mode.to_string()).into());
        editor_preferences.insert("fontSize".into(), (self.main_config.preferences.editor_preferences.font_size as i32).into());
        editor_preferences.insert("wordWrap".into(), self.main_config.preferences.editor_preferences.word_wrap.into());
        preferences.insert("editorPreferences".into(), editor_preferences.into());

        preferences
    }

    fn setPreferences(&mut self, preferences: QVariantMap) {
        self.main_config.preferences.refresh_hosts_on_start = preferences.value("refreshHostsOnStart".into(), false.into()).to_bool();
        let auto_refresh_interval = self.main_config.preferences.auto_refresh_interval as i32;
        self.main_config.preferences.auto_refresh_interval =
            preferences.value("autoRefreshInterval".into(), auto_refresh_interval.into()).to_int().max(0) as u64;
        let cert_monitor_refresh_interval = self.main_config.preferences.cert_monitor_refresh_interval as i32;
        self.main_config.preferences.cert_monitor_refresh_interval =
            preferences.value("certMonitorRefreshInterval".into(), cert_monitor_refresh_interval.into()).to_int().max(0) as u64;
        self.main_config.preferences.use_remote_editor = preferences.value("useRemoteEditor".into(), false.into()).to_bool();
        self.main_config.preferences.remote_text_editor = preferences.value("remoteTextEditor".into(), QString::from("vim").into()).to_qbytearray().to_string();
        self.main_config.preferences.sudo_remote_editor = preferences.value("sudoRemoteEditor".into(), false.into()).to_bool();
        let text_editor = preferences.value("textEditor".into(), QString::from("kate").into()).to_qbytearray().to_string();
        self.main_config.preferences.text_editor = text_editor;
        self.main_config.preferences.terminal = preferences.value("terminal".into(), QString::from("xterm").into()).to_qbytearray().to_string();
        self.main_config.preferences.terminal_args = preferences.value("terminalArgs".into(), QString::from("-e").into()).to_qbytearray().to_string()
                                                                .split(' ').map(|arg| arg.to_string()).collect();
        if self.allow_secrets_backend_choice() {
            let secrets_backend = preferences
                .value(
                    "secretsBackend".into(),
                    QString::from(configuration::Preferences::default_secrets_backend()).into(),
                )
                .to_qbytearray()
                .to_string();
            self.main_config.preferences.secrets_backend = Self::sanitize_local_secrets_backend(&secrets_backend);
        }
        self.apply_preference_restrictions();
        self.main_config.preferences.close_to_tray = preferences.value("closeToTray".into(), true.into()).to_bool();
        self.main_config.preferences.notifications.enabled =
            preferences.value("notificationsEnabled".into(), true.into()).to_bool();
        self.main_config.preferences.notifications.tray =
            preferences.value("notificationsTray".into(), true.into()).to_bool();
        self.main_config.preferences.notifications.webhook_enabled =
            preferences.value("notificationsWebhookEnabled".into(), false.into()).to_bool();
        self.main_config.preferences.notifications.webhook_url = preferences
            .value("notificationsWebhookUrl".into(), QString::from("").into())
            .to_qbytearray()
            .to_string();
        self.main_config.preferences.notifications.webhook_secret = preferences
            .value("notificationsWebhookSecret".into(), QString::from("").into())
            .to_qbytearray()
            .to_string();
        self.main_config.preferences.notifications.slack_mattermost_enabled =
            preferences.value("notificationsSlackMattermostEnabled".into(), false.into()).to_bool();
        self.main_config.preferences.notifications.slack_mattermost_url = preferences
            .value("notificationsSlackMattermostUrl".into(), QString::from("").into())
            .to_qbytearray()
            .to_string();
        self.main_config.preferences.notifications.discord_enabled =
            preferences.value("notificationsDiscordEnabled".into(), false.into()).to_bool();
        self.main_config.preferences.notifications.discord_url = preferences
            .value("notificationsDiscordUrl".into(), QString::from("").into())
            .to_qbytearray()
            .to_string();
        self.main_config.preferences.notifications.matrix_enabled =
            preferences.value("notificationsMatrixEnabled".into(), false.into()).to_bool();
        self.main_config.preferences.notifications.matrix_homeserver = preferences
            .value("notificationsMatrixHomeserver".into(), QString::from("").into())
            .to_qbytearray()
            .to_string();
        self.main_config.preferences.notifications.matrix_access_token = preferences
            .value("notificationsMatrixAccessToken".into(), QString::from("").into())
            .to_qbytearray()
            .to_string();
        self.main_config.preferences.notifications.matrix_room_id = preferences
            .value("notificationsMatrixRoomId".into(), QString::from("").into())
            .to_qbytearray()
            .to_string();
        let min_criticality = preferences
            .value("notificationsMinCriticality".into(), QString::from("Warning").into())
            .to_qbytearray()
            .to_string();
        self.main_config.preferences.notifications.min_criticality = if min_criticality.is_empty() {
            String::from("Warning")
        }
        else {
            min_criticality
        };
        self.main_config.preferences.show_monitor_notifications = self.main_config.preferences.notifications.tray;
        let show_charts = preferences.value("showCharts".into(), false.into()).to_bool();
        if self.main_config.preferences.show_charts != show_charts {
            self.main_config.preferences.show_charts = show_charts;
            self.showChartsChanged();
        }
        let show_chart_threshold_lines =
            preferences.value("showChartThresholdLines".into(), true.into()).to_bool();
        if self.main_config.preferences.show_chart_threshold_lines != show_chart_threshold_lines {
            self.main_config.preferences.show_chart_threshold_lines = show_chart_threshold_lines;
            self.showChartThresholdLinesChanged();
        }

        self.main_config.display_options.show_status_bar = preferences.value("showStatusBar".into(), true.into()).to_bool();

        let editor_prefs_variant = preferences.value("editorPreferences".into(), QVariant::default());
        if !editor_prefs_variant.is_null() {
            let editor_prefs_map = editor_prefs_variant.to_qvariantmap();
            let edit_mode_str = editor_prefs_map.value("editMode".into(), QString::from("regular").into()).to_qbytearray().to_string();
            self.main_config.preferences.editor_preferences.edit_mode = EditMode::from_str(&edit_mode_str).unwrap_or(EditMode::Regular);
            let font_size = editor_prefs_map.value("fontSize".into(), 12.into()).to_int();
            if font_size > 0 {
                self.main_config.preferences.editor_preferences.font_size = font_size as u32;
            }
            self.main_config.preferences.editor_preferences.word_wrap =
                editor_prefs_map.value("wordWrap".into(), true.into()).to_bool();
        }

        self.write_local_desktop_preferences();
        if let Err(error) = self.config_backend.as_mut().unwrap()
            .update_config(self.main_config.clone(), self.hosts_config.clone(), self.groups_config.clone())
        {
            self.error(QString::from(error.to_string()));
        }
    }

    fn getMcpAccessState(&self) -> QString {
        let state = self.mcp_access_state_from_config();
        QString::from(serde_json::to_string(&state).unwrap_or_else(|_| "{}".to_string()))
    }

    /// Applies MCP access edits in memory. Persist with `setPreferences` / `update_config` afterward.
    fn setMcpAccessState(&mut self, state_json: QString) -> bool {
        let Ok(state) = serde_json::from_str::<McpAccessState>(&state_json.to_string()) else {
            self.error(QString::from("Invalid MCP access state JSON".to_string()));
            return false;
        };

        let Ok(default_mode) = parse_mcp_access_mode(&state.default_mode) else {
            self.error(QString::from("Invalid MCP default access".to_string()));
            return false;
        };
        let Ok(default_modules) = parse_mcp_modules_mode(&state.default_modules) else {
            self.error(QString::from("Invalid MCP default modules".to_string()));
            return false;
        };

        let mut host_updates: Vec<(String, McpAccessHostOverride)> = Vec::new();
        for host_row in &state.hosts {
            if !self.hosts_config.hosts.contains_key(&host_row.host_id) {
                continue;
            }
            let override_config = match parse_mcp_access_host(host_row) {
                Ok(value) => value,
                Err(message) => {
                    self.error(QString::from(message));
                    return false;
                }
            };
            host_updates.push((host_row.host_id.clone(), override_config));
        }

        self.main_config.mcp_access.enabled = state.enabled;
        self.main_config.mcp_access.default_mode = default_mode;
        self.main_config.mcp_access.default_modules = default_modules;
        for (host_id, override_config) in host_updates {
            let Some(host) = self.hosts_config.hosts.get_mut(&host_id) else {
                continue;
            };
            host.mcp_access = override_config;
        }
        true
    }

    fn refreshMcpAccessState(&self, state_json: QString) -> QString {
        let Ok(mut state) = serde_json::from_str::<McpAccessState>(&state_json.to_string()) else {
            return QString::from("{}");
        };
        let Ok(global) = mcp_global_from_state(&state) else {
            return QString::from("{}");
        };
        for host_row in &mut state.hosts {
            let Some(host_settings) = self.hosts_config.hosts.get(&host_row.host_id) else {
                continue;
            };
            let override_config = mcp_override_from_draft_row(host_row);
            let (enabled_count, total_count) =
                self.mcp_module_counts(&global, &override_config, host_settings);
            host_row.enabled_count = enabled_count;
            host_row.total_count = total_count;
        }
        QString::from(serde_json::to_string(&state).unwrap_or_else(|_| "{}".to_string()))
    }

    /// MCP-filtered effective module settings (same JSON shape as `getEffectiveModuleSettings`).
    fn getMcpEffectiveModuleSettings(
        &self,
        host_id: QString,
        state_json: QString,
        module_type: QString,
    ) -> QString {
        let host_id = host_id.to_string();
        let Ok(state) = serde_json::from_str::<McpAccessState>(&state_json.to_string()) else {
            return QString::from("{}");
        };
        let Ok(global) = mcp_global_from_state(&state) else {
            return QString::from("{}");
        };
        let Some(host_settings) = self.hosts_config.hosts.get(&host_id) else {
            return QString::from("{}");
        };
        let override_config = match state.hosts.iter().find(|host| host.host_id == host_id) {
            Some(host) => mcp_override_from_draft_row(host),
            None => host_settings.mcp_access.clone(),
        };
        let effective = Configuration::get_effective_group_config(host_settings, &self.groups_config.groups);
        let catalog = self.mcp_catalog_from_effective(&effective);
        let resolved = mcp_access::resolve_effective_host(&global, &override_config, &catalog);

        let modules_settings: HashMap<String, Vec<ModuleSetting>> = match Self::parse_module_type(&module_type) {
            ModuleType::Monitor => effective
                .monitors
                .iter()
                .filter(|(module_id, _)| resolved.monitors.contains(*module_id))
                .map(|(module_id, module_config)| {
                    (
                        module_id.clone(),
                        module_config
                            .settings
                            .iter()
                            .map(|(key, value)| ModuleSetting {
                                key: key.clone(),
                                value: value.clone(),
                                description: "".into(),
                                enabled: true,
                                is_secret: false,
                                inherited_value: String::new(),
                                inherited_enabled: false,
                            })
                            .collect(),
                    )
                })
                .collect(),
            ModuleType::Command => effective
                .commands
                .iter()
                .filter(|(module_id, _)| resolved.commands.contains(*module_id))
                .map(|(module_id, module_config)| {
                    (
                        module_id.clone(),
                        module_config
                            .settings
                            .iter()
                            .map(|(key, value)| ModuleSetting {
                                key: key.clone(),
                                value: value.clone(),
                                description: "".into(),
                                enabled: true,
                                is_secret: false,
                                inherited_value: String::new(),
                                inherited_enabled: false,
                            })
                            .collect(),
                    )
                })
                .collect(),
            _ => HashMap::new(),
        };
        QString::from(serde_json::to_string(&modules_settings).unwrap_or_else(|_| "{}".to_string()))
    }

    /// Flat MCP module editor view for one host (Configure… dialog).
    fn getMcpHostEditorModules(&self, host_id: QString, state_json: QString) -> QString {
        let host_id = host_id.to_string();
        let Ok(state) = serde_json::from_str::<McpAccessState>(&state_json.to_string()) else {
            return QString::from("{}");
        };
        let Ok(global) = mcp_global_from_state(&state) else {
            return QString::from("{}");
        };
        let Some(host_settings) = self.hosts_config.hosts.get(&host_id) else {
            return QString::from("{}");
        };
        let override_config = match state.hosts.iter().find(|host| host.host_id == host_id) {
            Some(host) => mcp_override_from_draft_row(host),
            None => host_settings.mcp_access.clone(),
        };
        let effective = Configuration::get_effective_group_config(host_settings, &self.groups_config.groups);
        let catalog = self.mcp_catalog_from_effective(&effective);
        let modules_mode = mcp_access::resolve_host_modules_mode(&global, &override_config);
        let mode = mcp_access::resolve_host_mode(&global, &override_config);

        let (monitors, add_monitors) = self.mcp_editor_module_list(
            true,
            &catalog,
            mode,
            modules_mode,
            &override_config.disabled_monitors,
            &override_config.extra_monitors,
        );
        let (commands, add_commands) = self.mcp_editor_module_list(
            false,
            &catalog,
            mode,
            modules_mode,
            &override_config.disabled_commands,
            &override_config.extra_commands,
        );

        let (enabled_count, total_count) =
            self.mcp_module_counts(&global, &override_config, host_settings);
        QString::from(
            serde_json::to_string(&McpHostEditor {
                enabled_count,
                total_count,
                monitors,
                commands,
                add_monitors,
                add_commands,
            })
            .unwrap_or_else(|_| "{}".to_string()),
        )
    }

    fn mcp_editor_module_list(
        &self,
        is_monitor: bool,
        catalog: &HostModuleCatalog,
        mode: McpAccessMode,
        modules_mode: McpModulesMode,
        disabled: &[String],
        extras: &[String],
    ) -> (Vec<McpEditorModule>, Vec<String>) {
        let catalog_map = if is_monitor {
            &catalog.monitors
        }
        else {
            &catalog.commands
        };
        let disabled: HashSet<&str> = disabled.iter().map(String::as_str).collect();
        let extras_set: HashSet<&str> = extras.iter().map(String::as_str).collect();

        let mut modules = Vec::new();
        let mut listed = HashSet::new();

        if modules_mode == McpModulesMode::FollowHost {
            let mut ids: Vec<_> = catalog_map.keys().cloned().collect();
            ids.sort();
            for module_id in ids {
                let Some(entry) = self.mcp_editor_module_entry(
                    &module_id,
                    is_monitor,
                    catalog,
                    mode,
                    modules_mode,
                    &disabled,
                    &extras_set,
                ) else {
                    continue;
                };
                listed.insert(module_id);
                modules.push(entry);
            }
        }

        for module_id in extras {
            if listed.contains(module_id) {
                continue;
            }
            if let Some(entry) = self.mcp_editor_module_entry(
                module_id,
                is_monitor,
                catalog,
                mode,
                modules_mode,
                &disabled,
                &extras_set,
            ) {
                listed.insert(module_id.clone());
                modules.push(entry);
            }
        }

        let mut addable: Vec<String> = catalog_map
            .keys()
            .filter(|id| !listed.contains(*id) && !extras_set.contains(id.as_str()))
            .cloned()
            .collect();
        addable.sort();
        (modules, addable)
    }

    fn mcp_editor_module_entry(
        &self,
        module_id: &str,
        is_monitor: bool,
        catalog: &HostModuleCatalog,
        mode: McpAccessMode,
        modules_mode: McpModulesMode,
        disabled: &HashSet<&str>,
        extras: &HashSet<&str>,
    ) -> Option<McpEditorModule> {
        let access = if is_monitor {
            catalog.monitors.get(module_id).copied()
        }
        else {
            catalog.commands.get(module_id).copied()
        };
        let is_extra = extras.contains(module_id);
        let is_inherited = modules_mode == McpModulesMode::FollowHost && access.is_some() && !is_extra;
        if !is_inherited && !is_extra {
            return None;
        }
        let module_metadata = self.module_metadatas.iter().find(|metadata| metadata.module_spec.id == module_id);
        let sudo = module_metadata.is_some_and(|metadata| metadata.uses_sudo);
        let sensitive = module_metadata.is_some_and(|metadata| metadata.sensitive);
        let Some(access) = access else {
            let access = self
                .module_metadatas
                .iter()
                .find(|metadata| metadata.module_spec.id == module_id)
                .and_then(|metadata| metadata.access)
                .unwrap_or(ModuleAccess::Write);
            return Some(McpEditorModule {
                id: module_id.to_string(),
                access: access.as_str().to_string(),
                sudo,
                sensitive,
                source: String::from("extra"),
                enabled: !disabled.contains(module_id),
                blocked_reason: Some(String::from("not on host")),
            });
        };
        let blocked_reason = if !mode.allows_module_access(access) {
            Some(String::from("access"))
        }
        else {
            None
        };
        Some(McpEditorModule {
            id: module_id.to_string(),
            access: access.as_str().to_string(),
            sudo,
            sensitive,
            source: if is_extra {
                String::from("extra")
            }
            else {
                String::from("inherited")
            },
            enabled: !disabled.contains(module_id),
            blocked_reason,
        })
    }

    fn mcp_access_state_from_config(&self) -> McpAccessState {
        let global = &self.main_config.mcp_access;
        let hosts = self
            .hosts_config
            .hosts
            .iter()
            .map(|(host_id, host_settings)| {
                let (enabled_count, total_count) =
                    self.mcp_module_counts(global, &host_settings.mcp_access, host_settings);
                let override_config = &host_settings.mcp_access;
                McpAccessHost {
                    host_id: host_id.clone(),
                    mode: override_config.mode.map(|mode| mode.as_str().to_string()),
                    modules: override_config
                        .modules
                        .map(|mode| mcp_modules_mode_as_str(mode).to_string()),
                    enabled_count,
                    total_count,
                    disabled_monitors: override_config.disabled_monitors.clone(),
                    disabled_commands: override_config.disabled_commands.clone(),
                    extra_monitors: override_config.extra_monitors.clone(),
                    extra_commands: override_config.extra_commands.clone(),
                }
            })
            .collect();
        McpAccessState {
            enabled: global.enabled,
            default_mode: global.default_mode.as_str().to_string(),
            default_modules: mcp_modules_mode_as_str(global.default_modules).to_string(),
            hosts,
        }
    }

    fn mcp_module_counts(
        &self,
        global: &McpAccessGlobal,
        host_override: &McpAccessHostOverride,
        host_settings: &HostSettings,
    ) -> (u32, u32) {
        let effective = Configuration::get_effective_group_config(host_settings, &self.groups_config.groups);
        let catalog = self.mcp_catalog_from_effective(&effective);
        let total = (catalog.monitors.len() + catalog.commands.len()) as u32;
        let resolved = mcp_access::resolve_effective_host(global, host_override, &catalog);
        let enabled = (resolved.monitors.len() + resolved.commands.len()) as u32;
        (enabled, total)
    }

    fn mcp_catalog_from_effective(&self, effective: &ConfigGroup) -> HostModuleCatalog {
        let metadata_for = |module_id: &str| {
            self.module_metadatas
                .iter()
                .find(|metadata| metadata.module_spec.id == module_id)
        };
        let access_for = |module_id: &str| {
            metadata_for(module_id)
                .and_then(|metadata| metadata.access)
                .unwrap_or(ModuleAccess::Write)
        };
        let mut monitors = HashMap::new();
        for id in effective.monitors.keys() {
            if metadata_for(id).is_some_and(|metadata| metadata.exclude_from_mcp) {
                continue;
            }
            monitors.insert(id.clone(), access_for(id));
        }
        let mut commands = HashMap::new();
        for id in effective.commands.keys() {
            if metadata_for(id).is_some_and(|metadata| metadata.exclude_from_mcp) {
                continue;
            }
            let spec = ModuleSpecification::command(id, "latest");
            let mcp_compatible = self
                .module_factory
                .new_command(&spec, &BTreeMap::new())
                .map(|command| command.get_display_options().action.is_allowed_for_mcp())
                .unwrap_or(false);
            if !mcp_compatible {
                continue;
            }
            commands.insert(id.clone(), access_for(id));
        }
        HostModuleCatalog { monitors, commands }
    }

    fn addHost(&mut self, host_name: QString) {
        let host_name = host_name.to_string();
        let config = HostSettings {
            groups: vec![
                String::from("defaults"),
                String::from("host"),
                String::from("storage"),
                String::from("network"),
                String::from("systemd-service"),
                String::from("docker"),
                String::from("docker-compose"),
            ],
            allow_auto_refresh: true,
            overrides: ConfigGroup {
                host_settings: vec![crate::host::HostSetting::UseSudo],
                ..Default::default()
            },
            ..Default::default()
        };
        self.hosts_config.hosts.insert(host_name, config);
    }

    fn removeHost(&mut self, host_name: QString) {
        let host_name = host_name.to_string();
        ::log::info!("Removing host {}", host_name);
        self.hosts_config.hosts.remove(&host_name);
    }

    fn getCertificateMonitors(&self) -> QStringList {
        QStringList::from_iter(self.hosts_config.certificate_monitors.clone())
    }

    fn addCertificateMonitor(&mut self, domain: QString) {
        if self.hosts_config.certificate_monitors.iter().any(|monitor_domain| monitor_domain == &domain.to_string()) {
            return;
        }

        self.hosts_config.certificate_monitors.push(domain.to_string());

        if let Err(error) = self.config_backend.as_mut().unwrap()
            .update_config(self.main_config.clone(), self.hosts_config.clone(), self.groups_config.clone())
        {
            self.error(QString::from(error.to_string()));
        }
    }

    fn removeCertificateMonitor(&mut self, domain: QString) {
        self.hosts_config.certificate_monitors.retain(|monitor_domain| monitor_domain != &domain.to_string());

        if let Err(error) = self.config_backend.as_mut().unwrap()
            .update_config(self.main_config.clone(), self.hosts_config.clone(), self.groups_config.clone())
        {
            self.error(QString::from(error.to_string()));
        }
    }

    fn getNewsConfigJson(&self) -> QString {
        QString::from(serde_json::to_string(&self.main_config.news).unwrap_or_else(|_| String::from("{}")))
    }

    fn setNewsConfigJson(&mut self, config_json: QString) -> bool {
        let Ok(config) = serde_json::from_str::<configuration::NewsConfig>(&config_json.to_string()) else {
            return false;
        };
        self.main_config.news = config;
        // News is a desktop UI feature; always persist to the local main config file.
        if let Err(error) = Configuration::write_main_config(&self.config_dir, &self.main_config) {
            self.error(QString::from(format!("Failed to write news configuration: {}", error)));
            return false;
        }
        true
    }

    fn getSavedCoreAddresses(&self) -> QStringList {
        QStringList::from_iter(self.core_connection.saved_core_addresses.clone())
    }

    fn addSavedCoreAddress(&mut self, address: QString) {
        let address = address.to_string();
        if address.is_empty() {
            return;
        }

        if self.core_connection.saved_core_addresses.iter().any(|existing| existing == &address)
        {
            return;
        }

        self.core_connection.saved_core_addresses.push(address);

        if let Err(error) = self.core_connection.write(&self.config_dir) {
            self.error(QString::from(error.to_string()));
        }
    }

    /// Returns a pretty-printed `mcpServers` JSON snippet for MCP clients such as Cursor or Claude Desktop.
    fn getMcpClientConfig(&self) -> QString {
        let profile = &self.core_connection;
        let mut env = serde_json::Map::new();

        if profile.host.is_empty() {
            let socket_path = crate::file_handler::get_data_dir()
                .map(|data_dir| data_dir.join("mcp.sock").to_string_lossy().to_string())
                .unwrap_or_else(|_| "/path/to/lightkeeper/data/mcp.sock".to_string());
            env.insert("LIGHTKEEPER_MCP_SOCKET".into(), socket_path.into());
        }
        else {
            let socket_path = profile
                .remote_socket_path
                .as_deref()
                .and_then(|path| {
                    let path = std::path::Path::new(path);
                    match path.file_name().and_then(|name| name.to_str()) {
                        Some("mcp.sock") => Some(path.to_string_lossy().into_owned()),
                        Some("core.sock") => Some(path.with_file_name("mcp.sock").to_string_lossy().into_owned()),
                        _ => None,
                    }
                })
                .unwrap_or_else(|| "/path/to/lightkeeper-core/data/mcp.sock".to_string());

            env.insert("LIGHTKEEPER_MCP_SSH_HOST".into(), profile.host.clone().into());
            if let Some(port) = profile.port.filter(|port| *port != 22) {
                env.insert("LIGHTKEEPER_MCP_SSH_PORT".into(), port.to_string().into());
            }
            env.insert("LIGHTKEEPER_MCP_SSH_USER".into(), "lightkeeper-mcp".into());
            env.insert("LIGHTKEEPER_MCP_SSH_KEY_FILE".into(), "".into());
            env.insert("LIGHTKEEPER_MCP_SOCKET".into(), socket_path.into());

            let host_key = crate::backend::ssh_auth::known_host_key(&profile.host, profile.port.unwrap_or(22), None);
            env.insert("LIGHTKEEPER_MCP_SSH_HOST_KEY".into(), host_key.unwrap_or_default().into());
        }

        let config = serde_json::json!({
            "mcpServers": {
                "lightkeeper": {
                    "command": "lightkeeper-mcp",
                    "env": env,
                }
            }
        });
        QString::from(serde_json::to_string_pretty(&config).unwrap_or_default())
    }

    fn getCoreConnection(&self) -> QVariantMap {
        let profile = &self.core_connection;
        let mut map = QVariantMap::default();
        map.insert("host".into(), QString::from(profile.host.clone()).into());
        map.insert(
            "port".into(),
            QString::from(profile.port.map(|port| port.to_string()).unwrap_or_default()).into(),
        );
        map.insert(
            "username".into(),
            QString::from(profile.username.clone().unwrap_or_default()).into(),
        );
        map.insert(
            "remoteSocketPath".into(),
            QString::from(profile.remote_socket_path.clone().unwrap_or_default()).into(),
        );
        map.insert("autoConnect".into(), profile.auto_connect.into());
        map.insert(
            "password".into(),
            QString::from(profile.password.clone().unwrap_or_default()).into(),
        );
        map.insert(
            "privateKeyPath".into(),
            QString::from(profile.private_key_path.clone().unwrap_or_default()).into(),
        );
        map.insert(
            "privateKeyPassphrase".into(),
            QString::from(profile.private_key_passphrase.clone().unwrap_or_default()).into(),
        );
        map.insert(
            "agentKeyIdentifier".into(),
            QString::from(profile.agent_key_identifier.clone().unwrap_or_default()).into(),
        );
        map
    }

    fn setCoreConnection(&mut self, profile_map: QVariantMap) {
        let mut profile = core_connection_from_variant_map(&profile_map);
        profile.saved_core_addresses = self.core_connection.saved_core_addresses.clone();
        self.core_connection = profile;
        if let Err(error) = self.core_connection.write(&self.config_dir) {
            self.error(QString::from(error.to_string()));
        }
    }

    fn secretsFieldInfo(&self, config_value: QString) -> QString {
        QString::from(Self::secrets_field_info_text(
            &config_value.to_string(),
            self.effective_secrets_backend(),
        ))
    }

    fn coreSecretsFieldInfo(&self, config_value: QString) -> QString {
        QString::from(Self::secrets_field_info_text(
            &config_value.to_string(),
            self.effective_core_secrets_backend(),
        ))
    }

    fn secretsBackendWarning(&self, config_value: QString) -> QString {
        QString::from(Self::secrets_backend_mismatch_warning(
            &config_value.to_string(),
            self.effective_secrets_backend(),
        ))
    }

    fn coreSecretsBackendWarning(&self, config_value: QString) -> QString {
        QString::from(Self::secrets_backend_mismatch_warning(
            &config_value.to_string(),
            self.effective_core_secrets_backend(),
        ))
    }

    fn secrets_backend_label(backend: &str) -> String {
        match backend {
            secrets_manager::KEYRING_BACKEND => String::from("Desktop keyring"),
            secrets_manager::SECRETSFILE_BACKEND => String::from("Lightkeeper"),
            secrets_manager::PLAINTEXT_BACKEND => String::from("plaintext"),
            other => other.to_string(),
        }
    }

    /// Empty when the config value already matches the active write backend (or is unset).
    fn secrets_backend_mismatch_warning(config_value: &str, effective_backend: &str) -> String {
        if config_value.is_empty() {
            return String::new();
        }
        let stored = secrets_manager::detect_secret_backend(config_value);
        if stored == effective_backend {
            String::new()
        }
        else {
            format!(
                "Currently stored with {}. New save will use {}.",
                Self::secrets_backend_label(stored),
                Self::secrets_backend_label(effective_backend),
            )
        }
    }

    fn secrets_field_info_text(config_value: &str, effective_backend: &str) -> String {
        let mut text = format!(
            "Currently using: {}.\n\nSecrets use the backend configured in Preferences.",
            Self::secrets_backend_label(effective_backend),
        );
        let warning = Self::secrets_backend_mismatch_warning(config_value, effective_backend);
        if !warning.is_empty() {
            text.push_str("\n\n");
            text.push_str(&warning);
        }
        text
    }

    fn storeCoreSecret(&self, setting_key: QString, secret_value: QString) -> QVariantMap {
        // Desktop keyring only; remote core host SSH credentials must not go to remote core.
        let setting_key = setting_key.to_string();
        let secret_value = secret_value.to_string();
        let backend = self.effective_core_secrets_backend();
        let store = crate::secrets_manager::KeyringSecretStore;
        self.secret_store_result(
            &setting_key,
            Self::config_value_for_secret(
                backend,
                &secret_value,
                || {
                    crate::backend::ssh_auth::store_core_secret(&store, &setting_key, &secret_value)
                        .map_err(|error| error.to_ui_message())
                },
                || {
                    crate::backend::ssh_auth::remove_core_secret(&store, &setting_key)
                        .map_err(|error| error.to_ui_message())
                },
            ),
        )
    }

    fn removeCoreSecret(&self, setting_key: QString) {
        if let Err(error) = crate::backend::ssh_auth::remove_core_secret(
            &crate::secrets_manager::KeyringSecretStore,
            &setting_key.to_string(),
        ) {
            ::log::warn!("Failed to remove core secret: {}", error.to_ui_message());
            self.error(QString::from(format!("Failed to remove secret: {}", error.to_ui_message())));
        }
    }

    fn showStatusBar(&self) -> bool {
        self.main_config.display_options.show_status_bar
    }

    fn showCharts(&self) -> bool {
        self.main_config.preferences.show_charts
    }

    fn setShowCharts(&mut self, show_charts: bool) {
        if self.main_config.preferences.show_charts != show_charts {
            self.main_config.preferences.show_charts = show_charts;
            self.showChartsChanged();

            let config_backend = self.config_backend.as_mut().unwrap();
            if let Err(error) = config_backend
                .update_config(self.main_config.clone(), self.hosts_config.clone(), self.groups_config.clone())
                .and_then(|_| config_backend.apply_config().map(|_| ()))
            {
                self.error(QString::from(error.to_string()));
            }
        }
    }

    /// Persists the key. Apply with `LK.reload()` afterward, like `setPreferences`.
    fn setLicenseKey(&mut self, license_key: QString) {
        let license_key = license_key.to_string().split_whitespace().collect::<String>();
        if self.main_config.preferences.license_key != license_key {
            let previous = self.main_config.preferences.license_key.clone();
            self.main_config.preferences.license_key = license_key;
            if let Err(error) = self.config_backend.as_mut().unwrap()
                .update_config(self.main_config.clone(), self.hosts_config.clone(), self.groups_config.clone())
            {
                self.main_config.preferences.license_key = previous;
                self.error(QString::from(error.to_string()));
            }
        }
    }

    fn showChartThresholdLines(&self) -> bool {
        self.main_config.preferences.show_chart_threshold_lines
    }

    fn setShowChartThresholdLines(&mut self, show_chart_threshold_lines: bool) {
        if self.main_config.preferences.show_chart_threshold_lines != show_chart_threshold_lines {
            self.main_config.preferences.show_chart_threshold_lines = show_chart_threshold_lines;
            self.showChartThresholdLinesChanged();

            if let Err(error) = self.config_backend.as_mut().unwrap()
                .update_config(self.main_config.clone(), self.hosts_config.clone(), self.groups_config.clone())
            {
                self.error(QString::from(error.to_string()));
            }
        }
    }

    fn getMainViewSplitRatio(&self) -> f64 {
        self.main_config.display_options.main_view_split_ratio
    }

    fn setMainViewSplitRatio(&mut self, value: f64) {
        self.main_config.display_options.main_view_split_ratio = value.clamp(0.2, 0.9);

        if let Err(error) = self.config_backend.as_mut().unwrap()
            .update_config(self.main_config.clone(), self.hosts_config.clone(), self.groups_config.clone())
        {
            self.error(QString::from(error.to_string()));
        }
    }

    fn getAutoExpandCategories(&self) -> QStringList {
        QStringList::from_iter(self.main_config.display_options.auto_expand_categories.clone())
    }

    fn isAutoExpandCategory(&self, category: QString) -> bool {
        let category = category.to_string();
        self.main_config.display_options.auto_expand_categories.iter().any(|name| name == &category)
    }

    fn setAutoExpandCategory(&mut self, category: QString, enabled: bool) {
        let category = category.to_string();
        let categories = &mut self.main_config.display_options.auto_expand_categories;
        let currently_enabled = categories.iter().any(|name| name == &category);

        if enabled == currently_enabled {
            return;
        }

        if enabled {
            categories.push(category);
            categories.sort();
        }
        else {
            categories.retain(|name| name != &category);
        }

        self.autoExpandCategoriesChanged();
        self.write_local_desktop_preferences();
    }

    fn showInfoNotifications(&self) -> bool {
        self.main_config.preferences.show_monitor_notifications
    }

    fn isSandboxed(&self) -> bool {
        self.main_config.preferences.use_sandbox_mode
    }

    fn isDevBuild(&self) -> bool {
        cfg!(debug_assertions)
    }

    fn getVersion(&self) -> QString {
        QString::from(env!("CARGO_PKG_VERSION"))
    }

    fn getLatestReleaseVersion(&self) -> QString {
        self.latest_release_version.clone()
    }

    fn isUpdateAvailable(&self) -> bool {
        let latest = self.latest_release_version.to_string();
        if latest.is_empty() {
            return false;
        }
        VersionNumber::from_string(&latest) > VersionNumber::from_string(env!("CARGO_PKG_VERSION"))
    }

    fn startUpdateCheck(&mut self) {
        let (cached, fresh) = update_check::load_cache();
        if let Some(version) = cached {
            self.latest_release_version = QString::from(version);
            self.updateCheckChanged();
        }
        if fresh {
            return;
        }

        let self_ptr = QPointer::from(&*self);
        let finish = qmetaobject::queued_callback(move |version: Option<String>| {
            if let Some(version) = version {
                if let Some(self_pinned) = self_ptr.as_pinned() {
                    self_pinned.borrow_mut().latest_release_version = QString::from(version);
                    self_pinned.borrow().updateCheckChanged();
                }
            }
        });
        std::thread::spawn(move || {
            finish(update_check::fetch_and_store());
        });
    }

    fn getCurrentWorkDir(&self) -> QString {
        QString::from(std::env::current_dir().unwrap().to_string_lossy().to_string())
    }

    /// Updates preferences.use_sandbox_mode. Returns true if value was changed and was written to config.
    pub fn setSandboxed(&mut self, use_sandbox_mode: bool) -> bool {
        if self.main_config.preferences.use_sandbox_mode != use_sandbox_mode {
            self.main_config.preferences.use_sandbox_mode = use_sandbox_mode;
            self.apply_preference_restrictions();

            self.write_local_desktop_preferences();
            if let Err(error) = self.config_backend.as_mut().unwrap()
                .update_config(self.main_config.clone(), self.hosts_config.clone(), self.groups_config.clone())
            {
                self.error(QString::from(error.to_string()));
                false
            }
            else {
                true
            }
        }
        else {
            false
        }
    }

    fn beginHostConfiguration(&mut self) {
        self.hosts_config_backup = Some(self.hosts_config.clone());
        self.groups_config_backup = Some(self.groups_config.clone());
    }

    fn cancelHostConfiguration(&mut self) {
        self.hosts_config = self.hosts_config_backup.take()
            // Too risky to continue without restoring config.
            .expect("Tried to cancel host configuration, but no config to restore");
        self.groups_config = self.groups_config_backup.take()
            .expect("Tried to cancel host configuration, but no group config to restore");
    }

    // TODO: this is wrong way around, shouldn't modify config directly. 
    // Maybe ditch the state in here and update everything in batch from UI like it's done like with updateCustomCommands()?
    // OTOH, doing less in JS is better...
    fn endHostConfiguration(&mut self) {
        self.hosts_config_backup = None;
        self.groups_config_backup = None;
        if let Err(error) = self.config_backend.as_mut().unwrap()
            .update_config(self.main_config.clone(), self.hosts_config.clone(), self.groups_config.clone())
        {
            self.error(QString::from(error.to_string()));
        }
        self.hostConfigurationChanged();
    }

    fn writeGroupConfiguration(&mut self) {
        // While a host dialog is open, hosts_config may contain a draft entry (e.g. "new-host-id").
        // Keep group edits in memory until endHostConfiguration() so OK/Cancel own the session.
        if self.hosts_config_backup.is_some() {
            return;
        }
        if let Err(error) = self.config_backend.as_mut().unwrap()
            .update_config(self.main_config.clone(), self.hosts_config.clone(), self.groups_config.clone())
        {
            self.error(QString::from(error.to_string()));
        }
    }

    fn getHostSettings(&self, host_name: QString) -> QString {
        let host_name = host_name.to_string();
        let host_settings = self.hosts_config.hosts.get(&host_name).unwrap_or(&Default::default()).clone();

        QString::from(serde_json::to_string(&host_settings).unwrap())
    }

    fn setHostSettings(&mut self, old_host_name: QString, new_host_name: QString, host_settings_json: QString) {
        let old_host_name = old_host_name.to_string();
        let new_host_name = new_host_name.to_string();
        let new_settings: HostSettings = serde_json::from_str(&host_settings_json.to_string()).unwrap();

        if old_host_name != new_host_name {
            let host_config = self.hosts_config.hosts.remove(&old_host_name).unwrap();
            self.hosts_config.hosts.insert(new_host_name.clone(), host_config);
        }


        if let Some(host_config) = self.hosts_config.hosts.get_mut(&new_host_name) {
            host_config.address = new_settings.address;
            host_config.fqdn = new_settings.fqdn;
            host_config.allow_auto_refresh = new_settings.allow_auto_refresh;
            // Keep monitor/command overrides, including acknowledgements. The host settings dialog does not edit them.
            host_config.overrides.connectors = new_settings.overrides.connectors;
            host_config.overrides.host_settings = new_settings.overrides.host_settings;
        }
    }

    fn get_all_groups(&self) -> QStringList {
        let mut all_groups = self.groups_config.groups.keys().cloned().collect::<Vec<String>>();
        all_groups.sort();
        all_groups.into_iter().map(QString::from).collect()
    }

    fn addGroup(&mut self, group_name: QString) {
        let group_name = group_name.to_string();
        self.groups_config.groups.insert(group_name, Default::default());
    }

    fn removeGroup(&mut self, group_name: QString) {
        let group_name = group_name.to_string();
        self.groups_config.groups.remove(&group_name);
    }

    fn getSelectedGroups(&self, host_name: QString) -> QStringList {
        let host_name = host_name.to_string();
        let host_settings = self.hosts_config.hosts.get(&host_name).cloned().unwrap_or_default();

        host_settings.groups.into_iter().map(QString::from).collect()
    }

    fn getAvailableGroups(&self, host_name: QString) -> QStringList {
        let host_name = host_name.to_string();
        let host_settings = self.hosts_config.hosts.get(&host_name).cloned().unwrap_or_default();

        let all_groups = self.groups_config.groups.keys().collect::<Vec<&String>>();
        let mut available_groups = all_groups.iter()
            .filter(|group| !host_settings.groups.contains(group))
            .map(|group| group.to_string())
            .collect::<Vec<String>>();

        available_groups.sort();
        available_groups.into_iter().map(QString::from).collect()
    }

    fn getGroupDescription(&self, group_name: QString) -> QString {
        let group_name = group_name.to_string();
        self.groups_config.groups.get(&group_name)
            .map(|group| QString::from(group.description.as_str()))
            .unwrap_or_default()
    }

    fn updateHostGroups(&mut self, host_id: QString, groups: QStringList) {
        let host_id = host_id.to_string();
        let groups = groups.into_iter().map(|group| group.to_string()).collect::<Vec<String>>();

        let host_settings = self.hosts_config.hosts.get_mut(&host_id).unwrap();
        host_settings.groups = groups;
    }

    /// Returns list of JSON strings representing CustomCommandConfig.
    fn getCustomCommands(&self, host_name: QString) -> QStringList {
        let host_name = host_name.to_string();
        let host_settings = self.hosts_config.hosts.get(&host_name).cloned().unwrap_or_default();

        let custom_commands_json = host_settings.effective.custom_commands.iter()
            // `example-command`` used to be in default config, but isn't anymore.
            // TODO: clean up at some point.
            .filter(|command| !(command.name == "example-command" && command.command == "ls -l ~"))
            .map(|command| serde_json::to_string(command).unwrap());

        QStringList::from_iter(custom_commands_json)
    }

    fn updateCustomCommands(&mut self, host_name: QString, custom_commands_json: QStringList) {
        let host_name = host_name.to_string();
        let custom_commands = custom_commands_json.into_iter()
            .map(|json| serde_json::from_str::<configuration::CustomCommandConfig>(&json.to_string()).unwrap())
            .collect::<Vec<configuration::CustomCommandConfig>>();

        let host_settings = self.hosts_config.hosts.get_mut(&host_name).unwrap();
        host_settings.overrides.custom_commands = custom_commands.clone();
        host_settings.effective.custom_commands = custom_commands;
    }

    /// Persists acknowledgment and returns the updated host settings on success.
    pub fn set_monitor_entry_acknowledged(
        &mut self,
        host_id: &str,
        monitor_id: &str,
        entry_id: &str,
        acknowledged: bool,
    ) -> Option<configuration::HostSettings> {
        {
            let Some(host_settings) = self.hosts_config.hosts.get_mut(host_id) else {
                return None;
            };

            let monitor_config = host_settings.overrides.monitors
                .entry(monitor_id.to_string())
                .or_insert_with(configuration::MonitorConfig::default);

            if acknowledged {
                if !monitor_config.acknowledged.iter().any(|entry| entry == entry_id) {
                    monitor_config.acknowledged.push(entry_id.to_string());
                }
            }
            else {
                monitor_config.acknowledged.retain(|entry| entry != entry_id);
            }

            if monitor_config.is_empty_override() {
                host_settings.overrides.monitors.remove(monitor_id);
            }

            host_settings.effective = Configuration::get_effective_group_config(
                host_settings,
                &self.groups_config.groups,
            );
        }

        let config_backend = self.config_backend.as_mut().unwrap();
        if let Err(error) = config_backend
            .update_config(self.main_config.clone(), self.hosts_config.clone(), self.groups_config.clone())
            .and_then(|_| config_backend.apply_config().map(|_| ()))
        {
            self.error(QString::from(error.to_string()));
            return None;
        }

        self.hosts_config.hosts.get(host_id).cloned()
    }

    fn parse_module_type(q: &QString) -> ModuleType {
        ModuleType::from_str(&q.to_string())
            .expect("invalid module type: must be connector, monitor, or command")
    }

    /// Modules of given type that don't already belong to the group.
    fn getUnselectedModuleIds(&self, selected_groups: QStringList, module_type: QString) -> QStringList {
        let selected_groups = selected_groups.into_iter().map(|group| group.to_string()).collect::<Vec<String>>();
        let module_type = Self::parse_module_type(&module_type);

        let mut unselected = self.module_metadatas.iter()
            .filter(|metadata| metadata.module_spec.module_type == module_type)
            .map(|metadata| metadata.module_spec.id.clone())
            .filter(|id| !selected_groups.contains(id))
            .collect::<Vec<String>>();

        unselected.sort();

        QStringList::from_iter(unselected)
    }

    fn getGroupModuleIds(&self, group_name: QString, module_type: QString) -> QStringList {
        let group_name = group_name.to_string();
        let group = self.groups_config.groups.get(&group_name).cloned().unwrap_or_default();
        let mut keys: Vec<String> = match Self::parse_module_type(&module_type) {
            ModuleType::Connector => group.connectors.into_keys().collect(),
            ModuleType::Monitor => group.monitors.into_keys().collect(),
            ModuleType::Command => group.commands.into_keys().collect(),
            _ => return QStringList::default(),
        };

        keys.sort();

        QStringList::from_iter(keys)
    }

    fn getModuleDescription(&self, module_id: QString) -> QString {
        let module_id = module_id.to_string();
        let description = self.module_metadatas.iter()
            .find(|metadata| metadata.module_spec.id == module_id)
            .map(|metadata| metadata.description.clone())
            .unwrap_or_default();

        QString::from(description)
    }

    fn moduleRequiresSudo(&self, module_id: QString) -> bool {
        let module_id = module_id.to_string();
        self.module_metadatas.iter()
            .find(|metadata| metadata.module_spec.id == module_id)
            .map(|metadata| metadata.uses_sudo)
            .unwrap_or(false)
    }

    fn addGroupModule(&mut self, group_name: QString, module_id: QString, module_type: QString) {
        let group_name = group_name.to_string();
        let module_id = module_id.to_string();
        let module_type = Self::parse_module_type(&module_type);
        let group = self.groups_config.groups.get_mut(&group_name).unwrap();
        match module_type {
            ModuleType::Connector => { group.connectors.insert(module_id, Default::default()); }
            ModuleType::Monitor => { group.monitors.insert(module_id, Default::default()); }
            ModuleType::Command => { group.commands.insert(module_id, Default::default()); }
            _ => {}
        }
    }

    /// Returns a list of JSON serialized `ModuleSetting`. Includes all setting keys (settings + secrets).
    fn getGroupModuleSettings(&self, group_id: QString, module_id: QString) -> QStringList {
        let group_id = group_id.to_string();
        let module_id = module_id.to_string();

        let metadata = match self.module_metadatas.iter().find(|m| m.module_spec.id == module_id) {
            Some(metadata) => metadata,
            None => return QStringList::default(),
        };

        let group = self.groups_config.groups.get(&group_id).cloned().unwrap_or_default();
        let group_settings = match metadata.module_spec.module_type {
            ModuleType::Connector => group.connectors.get(&module_id).cloned().unwrap_or_default().settings,
            ModuleType::Monitor => group.monitors.get(&module_id).cloned().unwrap_or_default().settings,
            ModuleType::Command => group.commands.get(&module_id).cloned().unwrap_or_default().settings,
            _ => return QStringList::default(),
        };

        QStringList::from_iter(
            Self::build_module_settings(metadata, &group_settings, None)
                .into_iter()
                .map(|setting| serde_json::to_string(&setting).unwrap()),
        )
    }

    /// Host overrides for one module: metadata + inherited group baseline (monitors/commands).
    fn getHostModuleSettings(&self, host_id: QString, module_id: QString) -> QStringList {
        let host_id = host_id.to_string();
        let module_id = module_id.to_string();

        let metadata = match self.module_metadatas.iter().find(|m| m.module_spec.id == module_id) {
            Some(metadata) => metadata,
            None => return QStringList::default(),
        };

        let host = self.hosts_config.hosts.get(&host_id).cloned().unwrap_or_default();
        let empty_settings = BTreeMap::new();
        let settings = match metadata.module_spec.module_type {
            ModuleType::Monitor => {
                let baseline = Self::group_baseline_for_host(&host, &self.groups_config);
                let override_settings = host.overrides.monitors.get(&module_id)
                    .map(|c| &c.settings)
                    .unwrap_or(&empty_settings);
                Self::build_module_settings(
                    metadata,
                    override_settings,
                    baseline.monitors.get(&module_id).map(|c| &c.settings),
                )
            },
            ModuleType::Command => {
                let baseline = Self::group_baseline_for_host(&host, &self.groups_config);
                let override_settings = host.overrides.commands.get(&module_id)
                    .map(|c| &c.settings)
                    .unwrap_or(&empty_settings);
                Self::build_module_settings(
                    metadata,
                    override_settings,
                    baseline.commands.get(&module_id).map(|c| &c.settings),
                )
            },
            ModuleType::Connector => {
                let override_settings = host.overrides.connectors.get(&module_id)
                    .map(|c| &c.settings)
                    .unwrap_or(&empty_settings);
                Self::build_module_settings(metadata, override_settings, None)
            },
            _ => return QStringList::default(),
        };

        QStringList::from_iter(
            settings.into_iter().map(|setting| serde_json::to_string(&setting).unwrap()),
        )
    }

    /// Config value to use when enabling a host override of an inherited secret.
    fn prepareHostSecretOverride(&self, inherited_value: QString) -> QString {
        let value = inherited_value.to_string();
        if secrets_manager::is_stored_secrets_backend(secrets_manager::detect_secret_backend(&value)) {
            // Don't reuse a group stored placeholder as a host override.
            QString::from("")
        }
        else {
            inherited_value
        }
    }

    /// Returns a map with module IDs as keys and array of ModuleSettings as values.
    fn getEffectiveModuleSettings(&self, host_id: QString, grouplist: QStringList, module_type: QString) -> QString {
        let host_id = host_id.to_string();
        let grouplist = grouplist.into_iter().map(|group| group.to_string()).collect::<Vec<String>>();

        let mut new_host_config = self.hosts_config.hosts.get(&host_id).cloned().unwrap_or_default();
        new_host_config.groups = grouplist;
        let effective_config = Configuration::get_effective_group_config(&new_host_config, &self.groups_config.groups);

        let modules_settings: HashMap<String, Vec<ModuleSetting>> = match Self::parse_module_type(&module_type) {
            ModuleType::Connector => effective_config.connectors.iter().map(|(module_id, module_config)| {
                (module_id.clone(), module_config.settings.iter().map(|(key, value)| {
                    ModuleSetting {
                        key: key.clone(),
                        value: value.clone(),
                        description: "".into(),
                        enabled: true,
                        is_secret: false,
                        inherited_value: String::new(),
                        inherited_enabled: false,
                    }
                }).collect::<Vec<ModuleSetting>>())
            }).collect(),
            ModuleType::Monitor => effective_config.monitors.iter().map(|(module_id, module_config)| {
                (module_id.clone(), module_config.settings.iter().map(|(key, value)| {
                    ModuleSetting {
                        key: key.clone(),
                        value: value.clone(),
                        description: "".into(),
                        enabled: true,
                        is_secret: false,
                        inherited_value: String::new(),
                        inherited_enabled: false,
                    }
                }).collect::<Vec<ModuleSetting>>())
            }).collect(),
            ModuleType::Command => effective_config.commands.iter().map(|(module_id, module_config)| {
                (module_id.clone(), module_config.settings.iter().map(|(key, value)| {
                    ModuleSetting {
                        key: key.clone(),
                        value: value.clone(),
                        description: "".into(),
                        enabled: true,
                        is_secret: false,
                        inherited_value: String::new(),
                        inherited_enabled: false,
                    }
                }).collect::<Vec<ModuleSetting>>())
            }).collect(),
            _ => HashMap::new(),
        };

        QString::from(serde_json::to_string(&modules_settings).unwrap())
    }

    /// Monitor/command settings for modules in `category`, for host-override editing.
    /// Lists group-baseline modules; `enabled` is whether the module is in effective (active) config.
    fn getHostCategoryModuleSettings(&self, host_id: QString, category: QString, module_type: QString) -> QString {
        let host_id = host_id.to_string();
        let category = category.to_string();
        let host = self.hosts_config.hosts.get(&host_id).cloned().unwrap_or_default();
        let baseline = Self::group_baseline_for_host(&host, &self.groups_config);
        let effective = Configuration::get_effective_group_config(&host, &self.groups_config.groups);
        let empty_settings = BTreeMap::new();

        let modules_settings: HashMap<String, HostModuleConfig> = match Self::parse_module_type(&module_type) {
            ModuleType::Monitor => baseline.monitors.iter()
                .filter(|(module_id, _)| self.module_category(module_id, ModuleType::Monitor).as_deref() == Some(category.as_str()))
                .filter_map(|(module_id, _)| {
                    let metadata = self.module_metadatas.iter().find(|m| m.module_spec.id == *module_id)?;
                    let override_settings = host.overrides.monitors.get(module_id)
                        .map(|c| &c.settings)
                        .unwrap_or(&empty_settings);
                    let baseline_settings = baseline.monitors.get(module_id).map(|c| &c.settings);
                    Some((module_id.clone(), HostModuleConfig {
                        enabled: effective.monitors.contains_key(module_id),
                        settings: Self::build_module_settings(
                            metadata,
                            override_settings,
                            baseline_settings,
                        ),
                    }))
                })
                .collect(),
            ModuleType::Command => baseline.commands.iter()
                .filter(|(module_id, _)| self.module_category(module_id, ModuleType::Command).as_deref() == Some(category.as_str()))
                .filter_map(|(module_id, _)| {
                    let metadata = self.module_metadatas.iter().find(|m| m.module_spec.id == *module_id)?;
                    let override_settings = host.overrides.commands.get(module_id)
                        .map(|c| &c.settings)
                        .unwrap_or(&empty_settings);
                    let baseline_settings = baseline.commands.get(module_id).map(|c| &c.settings);
                    Some((module_id.clone(), HostModuleConfig {
                        enabled: effective.commands.contains_key(module_id),
                        settings: Self::build_module_settings(
                            metadata,
                            override_settings,
                            baseline_settings,
                        ),
                    }))
                })
                .collect(),
            _ => HashMap::new(),
        };

        QString::from(serde_json::to_string(&modules_settings).unwrap())
    }

    /// Updates host-level override settings for the given modules. Does not add/remove modules from groups.
    /// Every enabled setting is stored as an override (switch = override intent).
    fn updateHostCategoryModuleSettings(&mut self, host_id: QString, monitor_settings_json: QString, command_settings_json: QString) {
        let host_id = host_id.to_string();
        let monitor_settings = serde_json::from_str::<HashMap<String, HostModuleConfig>>(&monitor_settings_json.to_string())
            .unwrap_or_default();
        let command_settings = serde_json::from_str::<HashMap<String, HostModuleConfig>>(&command_settings_json.to_string())
            .unwrap_or_default();

        {
            let Some(host_config) = self.hosts_config.hosts.get_mut(&host_id) else {
                return;
            };

            for (module_id, config) in monitor_settings {
                let enabled_settings: BTreeMap<String, String> = config.settings.into_iter()
                    .filter(|setting| setting.enabled)
                    .map(|setting| (setting.key, setting.value))
                    .collect();

                let monitor = host_config.overrides.monitors.entry(module_id.clone()).or_default();
                monitor.settings = enabled_settings;
                monitor.enabled = Some(config.enabled);

                if monitor.is_empty_override() {
                    host_config.overrides.monitors.remove(&module_id);
                }
            }

            for (module_id, config) in command_settings {
                let enabled_settings: BTreeMap<String, String> = config.settings.into_iter()
                    .filter(|setting| setting.enabled)
                    .map(|setting| (setting.key, setting.value))
                    .collect();

                let command = host_config.overrides.commands.entry(module_id.clone()).or_default();
                command.settings = enabled_settings;
                command.enabled = Some(config.enabled);

                if command.is_empty_override() {
                    host_config.overrides.commands.remove(&module_id);
                }
            }
        }

        if let Some(host_config) = self.hosts_config.hosts.get(&host_id) {
            let effective = Configuration::get_effective_group_config(host_config, &self.groups_config.groups);
            self.hosts_config.hosts.get_mut(&host_id).unwrap().effective = effective;
        }
    }

    /// Effective config from the host's groups only (no host monitor/command overrides).
    /// Keeps disabled modules so the host-override dialog can list and re-enable them.
    fn group_baseline_for_host(host: &HostSettings, groups: &Groups) -> ConfigGroup {
        Configuration::get_group_baseline_config(host, &groups.groups)
    }

    fn module_category(&self, module_id: &str, module_type: ModuleType) -> Option<String> {
        match module_type {
            ModuleType::Monitor => {
                let spec = ModuleSpecification::monitor(module_id, "latest");
                self.module_factory
                    .new_monitor(&spec, &BTreeMap::new())
                    .map(|monitor| monitor.get_display_options().category)
            },
            ModuleType::Command => {
                let spec = ModuleSpecification::command(module_id, "latest");
                self.module_factory
                    .new_command(&spec, &BTreeMap::new())
                    .map(|command| command.get_display_options().category)
            },
            _ => None,
        }
    }

    /// Turns UI `(secret, backend)` into the config string (placeholder, plaintext, or empty).
    fn config_value_for_secret(
        backend: &str,
        secret_value: &str,
        store: impl FnOnce() -> Result<String, String>,
        clear: impl FnOnce() -> Result<(), String>,
    ) -> Result<String, String> {
        if secret_value.is_empty() || backend == secrets_manager::PLAINTEXT_BACKEND {
            // Clear managed entry only when nothing will replace it in the active store.
            if let Err(error) = clear() {
                ::log::warn!("Failed to clear previous managed secret: {}", error);
            }
            return Ok(if secret_value.is_empty() {
                String::new()
            }
            else {
                secret_value.to_string()
            });
        }
        if !secrets_manager::is_stored_secrets_backend(backend) {
            return Err(format!("Unknown secrets backend '{}'", backend));
        }
        store()
    }

    fn secret_store_result(&self, setting_key: &str, result: Result<String, String>) -> QVariantMap {
        let mut map = QVariantMap::default();
        match result {
            Ok(value) => {
                map.insert("ok".into(), true.into());
                map.insert("value".into(), QString::from(value).into());
            },
            Err(message) => {
                ::log::warn!("{} ({})", message, setting_key);
                self.error(QString::from(message));
                map.insert("ok".into(), false.into());
                map.insert("value".into(), QString::from("").into());
            }
        }
        map
    }

    fn store_secret(
        &self,
        source_id: &str,
        module_id: &str,
        setting_key: &str,
        secret_value: &str,
    ) -> QVariantMap {
        let backend = self.effective_secrets_backend();
        let backend_ref = self.config_backend.as_ref().unwrap();
        self.secret_store_result(
            setting_key,
            Self::config_value_for_secret(
                backend,
                secret_value,
                || {
                    backend_ref
                        .store_secret(source_id, module_id, setting_key, secret_value)
                        .map_err(|error| format!("Failed to store secret: {}", error))
                },
                || {
                    backend_ref
                        .remove_secret(source_id, module_id, setting_key)
                        .map_err(|error| error.to_string())
                },
            ),
        )
    }

    fn remove_secret(&self, source_id: &str, module_id: &str, setting_key: &str) {
        if let Err(e) = self.config_backend.as_ref().unwrap().remove_secret(source_id, module_id, setting_key) {
            ::log::warn!("Failed to remove secret for {} {}: {}", module_id, setting_key, e);
            self.error(QString::from(format!("Failed to remove secret: {}", e)));
        }
    }

    fn storeGroupSecret(
        &self,
        group_id: QString,
        module_id: QString,
        setting_key: QString,
        secret_value: QString,
    ) -> QVariantMap {
        let source_id = format!("group:{}", group_id.to_string());
        self.store_secret(
            &source_id,
            &module_id.to_string(),
            &setting_key.to_string(),
            &secret_value.to_string(),
        )
    }

    fn removeGroupSecret(&self, group_id: QString, module_id: QString, setting_key: QString) {
        let source_id = format!("group:{}", group_id.to_string());
        self.remove_secret(&source_id, &module_id.to_string(), &setting_key.to_string())
    }

    fn storeHostSecret(
        &self,
        host_id: QString,
        module_id: QString,
        setting_key: QString,
        secret_value: QString,
    ) -> QVariantMap {
        let source_id = format!("host:{}", host_id.to_string());
        self.store_secret(
            &source_id,
            &module_id.to_string(),
            &setting_key.to_string(),
            &secret_value.to_string(),
        )
    }

    fn discardHostSecret(
        &self,
        host_id: QString,
        module_id: QString,
        setting_key: QString,
        config_value: QString,
    ) {
        let config_value = config_value.to_string();
        if config_value.is_empty() {
            return;
        }
        if !secrets_manager::is_stored_secrets_backend(secrets_manager::detect_secret_backend(&config_value)) {
            return;
        }
        let source_id = format!("host:{}", host_id.to_string());
        self.remove_secret(&source_id, &module_id.to_string(), &setting_key.to_string())
    }

    fn removeHostSecret(&self, host_id: QString, module_id: QString, setting_key: QString) {
        let source_id = format!("host:{}", host_id.to_string());
        self.remove_secret(&source_id, &module_id.to_string(), &setting_key.to_string())
    }

    /// Returns a list of configuration errors, if any.
    fn checkConfigErrors(&self) -> QStringList {
        QStringList::from_iter(self.main_config.config_errors.iter().map(|e| QString::from(e.as_str())))
    }

    /// Settings should contain JSON serialized hashmaps. Module ID as key and list of ModuleSetting as value.
    fn updateGroupModules(&mut self,
        group_id: QString,
        connector_settings_json: QString,
        monitor_settings_json: QString,
        command_settings_json: QString,
    ) {
        let group_id = group_id.to_string();
        let connector_settings = serde_json::from_str::<HashMap<String, Vec<ModuleSetting>>>(&connector_settings_json.to_string()).unwrap();
        let monitor_settings = serde_json::from_str::<HashMap<String, Vec<ModuleSetting>>>(&monitor_settings_json.to_string()).unwrap();
        let command_settings = serde_json::from_str::<HashMap<String, Vec<ModuleSetting>>>(&command_settings_json.to_string()).unwrap();

        let group = self.groups_config.groups.get_mut(&group_id).unwrap();
        let previous_connectors: Vec<String> = group.connectors.keys().cloned().collect();
        let previous_monitors: Vec<String> = group.monitors.keys().cloned().collect();
        let previous_commands: Vec<String> = group.commands.keys().cloned().collect();

        group.connectors.clear();
        for (module_id, settings) in connector_settings {
            let settings = settings.into_iter()
                .filter(|setting| setting.enabled)
                .map(|setting| (setting.key, setting.value))
                .collect::<BTreeMap<String, String>>();

            group.connectors.entry(module_id).or_insert(Default::default()).settings = settings;
        }

        group.monitors.clear();
        for (module_id, settings) in monitor_settings {
            let settings = settings.into_iter()
                .filter(|setting| setting.enabled)
                .map(|setting| (setting.key, setting.value))
                .collect::<BTreeMap<String, String>>();

            group.monitors.entry(module_id).or_insert(Default::default()).settings = settings;
        }

        group.commands.clear();
        for (module_id, settings) in command_settings {
            let settings = settings.into_iter()
                .filter(|setting| setting.enabled)
                .map(|setting| (setting.key, setting.value))
                .collect::<BTreeMap<String, String>>();

            group.commands.entry(module_id).or_insert(Default::default()).settings = settings;
        }

        // Intentionally removed modules should not be re-offered by ConfigHelper on next launch.
        // Only default-group modules are offered, so only those need ignoring.
        if let Some(defaults) = configuration::get_default_config_groups().groups.get(&group_id) {
            for module_id in previous_connectors.into_iter().filter(|id| !group.connectors.contains_key(id)) {
                if defaults.connectors.contains_key(&module_id)
                    && !group.config_helper.ignored_connectors.contains(&module_id)
                {
                    group.config_helper.ignored_connectors.push(module_id);
                }
            }
            for module_id in previous_monitors.into_iter().filter(|id| !group.monitors.contains_key(id)) {
                if defaults.monitors.contains_key(&module_id)
                    && !group.config_helper.ignored_monitors.contains(&module_id)
                {
                    group.config_helper.ignored_monitors.push(module_id);
                }
            }
            for module_id in previous_commands.into_iter().filter(|id| !group.commands.contains_key(id)) {
                if defaults.commands.contains_key(&module_id)
                    && !group.config_helper.ignored_commands.contains(&module_id)
                {
                    group.config_helper.ignored_commands.push(module_id);
                }
            }
        }
    }

    pub fn missing_default_modules(&self, group_name: &str) -> QStringList {
        self.compareToDefault(QString::from(group_name))
    }

    fn compareToDefault(&self, group_name: QString) -> QStringList {
        let group_name = group_name.to_string();
        let mut result = QStringList::default();

        let group_settings = match self.groups_config.groups.get(&group_name) {
            Some(group_settings) => group_settings,
            // Don't return anything if group doesn't exist.
            None => return result,
        };
        let config_helper_data = &group_settings.config_helper;
        let default_groups = configuration::get_default_config_groups();
        let default_settings = default_groups.groups.get(&group_name).unwrap();

        let new_commands = default_settings.commands.keys()
            .filter(|id| !group_settings.commands.contains_key(*id) && !config_helper_data.ignored_commands.contains(*id))
            .map(|id| (id, self.getModuleDescription(QString::from(id.clone()))))
            .filter(|(_, description)| !description.is_empty())
            .collect::<Vec<_>>();

        let new_monitors = default_settings.monitors.keys()
            .filter(|id| !group_settings.monitors.contains_key(*id) && !config_helper_data.ignored_monitors.contains(*id))
            .map(|id| (id, self.getModuleDescription(QString::from(id.clone()))))
            .filter(|(_, description)| !description.is_empty())
            .collect::<Vec<_>>();

        let new_connectors = default_settings.connectors.keys()
            .filter(|id| !group_settings.connectors.contains_key(*id) && !config_helper_data.ignored_connectors.contains(*id))
            .map(|id| (id, self.getModuleDescription(QString::from(id.clone()))))
            .filter(|(_, description)| !description.is_empty())
            .collect::<Vec<_>>();

        for (id, description) in new_commands {
            result.push(QString::from(format!("Command: {},{}", id, description)));
        }
        for (id, description) in new_monitors {
            result.push(QString::from(format!("Monitor: {},{}", id, description)));
        }
        for (id, description) in new_connectors {
            result.push(QString::from(format!("Connector: {},{}", id, description)));
        }
        result
    }

    fn ignoreFromConfigHelper(&mut self, group_name: QString, commands: QStringList, monitors: QStringList, connectors: QStringList) {
        let group_name = group_name.to_string();
        if let Some(group_settings) = self.groups_config.groups.get_mut(&group_name) {
            for module_id in commands.into_iter().map(|id| id.to_string()) {
                if !group_settings.config_helper.ignored_commands.contains(&module_id) {
                    group_settings.config_helper.ignored_commands.push(module_id);
                }
            }
            for module_id in monitors.into_iter().map(|id| id.to_string()) {
                if !group_settings.config_helper.ignored_monitors.contains(&module_id) {
                    group_settings.config_helper.ignored_monitors.push(module_id);
                }
            }
            for module_id in connectors.into_iter().map(|id| id.to_string()) {
                if !group_settings.config_helper.ignored_connectors.contains(&module_id) {
                    group_settings.config_helper.ignored_connectors.push(module_id);
                }
            }
        }
    }

    fn build_module_settings(
        metadata: &Metadata,
        settings: &BTreeMap<String, String>,
        inherited: Option<&BTreeMap<String, String>>,
    ) -> Vec<ModuleSetting> {

        let empty = BTreeMap::new();
        let inherited_map = inherited.unwrap_or(&empty);

        let mut full_settings: Vec<(&String, &String)> = metadata
            .settings
            .iter()
            .chain(metadata.secrets.iter())
            .collect();
        // Thresholds first (warning / error / critical), then other keys alphabetically.
        full_settings.sort_by_key(|(key, _)| Self::module_setting_sort_key(key));

        full_settings
            .into_iter()
            .map(|(setting_key, description)| {
                let inherited_enabled = inherited
                    .map(|m| m.contains_key(setting_key))
                    .unwrap_or(false);
                let inherited_value = if inherited_enabled {
                    inherited_map.get(setting_key).cloned().unwrap_or_default()
                } else {
                    String::new()
                };
                let is_secret = metadata.secrets.contains_key(setting_key);
                let mut enabled = settings.contains_key(setting_key);
                let value = if enabled {
                    settings.get(setting_key).cloned().unwrap_or_default()
                } else if inherited_enabled {
                    inherited_value.clone()
                } else {
                    String::new()
                };
                // Empty secret values are unset (e.g. after a clear that left `password: ""` in config).
                if is_secret && enabled && value.is_empty() {
                    enabled = false;
                }
                ModuleSetting {
                    key: setting_key.clone(),
                    value,
                    inherited_value,
                    inherited_enabled,
                    description: description.clone(),
                    enabled,
                    is_secret,
                }
            })
            .collect()
    }

    /// `warning_threshold` / `error_threshold` / `critical_threshold`, optionally prefixed (e.g. `age_`, `snapshot_`).
    /// Mirrored in ModuleSettingsDialog.qml (`isAlertThresholdKey`) for the settings section separator.
    fn alert_threshold_level(key: &str) -> Option<u8> {
        if key == "warning_threshold" || key.ends_with("_warning_threshold") {
            Some(0)
        } else if key == "error_threshold" || key.ends_with("_error_threshold") {
            Some(1)
        } else if key == "critical_threshold" || key.ends_with("_critical_threshold") {
            Some(2)
        } else {
            None
        }
    }

    fn module_setting_sort_key(key: &str) -> (u8, String) {
        let group = Self::alert_threshold_level(key).unwrap_or(10);
        (group, key.to_lowercase())
    }
}

#[derive(Serialize, Deserialize, Default, Clone)]
#[allow(non_snake_case)]
struct HostModuleConfig {
    #[serde(default = "HostModuleConfig::default_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub settings: Vec<ModuleSetting>,
}

impl HostModuleConfig {
    fn default_enabled() -> bool {
        true
    }
}

#[derive(Serialize, Deserialize, Default, Clone)]
#[allow(non_snake_case)]
struct ModuleSetting {
    pub key: String,
    pub value: String,
    pub enabled: bool,
    // These are not used during deserialization.
    #[serde(default)]
    pub description: String,
    #[serde(rename = "isSecret", default)]
    pub is_secret: bool,
    /// Group-derived value for host-override editing (ignored when deserializing saves).
    #[serde(rename = "inheritedValue", default)]
    pub inherited_value: String,
    /// Whether the setting is enabled in the group baseline.
    #[serde(rename = "inheritedEnabled", default)]
    pub inherited_enabled: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct McpAccessState {
    enabled: bool,
    #[serde(rename = "defaultMode")]
    default_mode: String,
    #[serde(rename = "defaultModules")]
    default_modules: String,
    hosts: Vec<McpAccessHost>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct McpAccessHost {
    #[serde(rename = "hostId")]
    host_id: String,
    /// `null` / omitted / `"default"` means inherit global default access.
    #[serde(default)]
    mode: Option<String>,
    /// `null` / omitted / `"default"` means inherit global default modules.
    #[serde(default)]
    modules: Option<String>,
    #[serde(rename = "enabledCount", default)]
    enabled_count: u32,
    #[serde(rename = "totalCount", default)]
    total_count: u32,
    #[serde(rename = "disabledMonitors", default, skip_serializing_if = "Vec::is_empty")]
    disabled_monitors: Vec<String>,
    #[serde(rename = "disabledCommands", default, skip_serializing_if = "Vec::is_empty")]
    disabled_commands: Vec<String>,
    #[serde(rename = "extraMonitors", default, skip_serializing_if = "Vec::is_empty")]
    extra_monitors: Vec<String>,
    #[serde(rename = "extraCommands", default, skip_serializing_if = "Vec::is_empty")]
    extra_commands: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct McpHostEditor {
    #[serde(rename = "enabledCount")]
    enabled_count: u32,
    #[serde(rename = "totalCount")]
    total_count: u32,
    monitors: Vec<McpEditorModule>,
    commands: Vec<McpEditorModule>,
    #[serde(rename = "addMonitors")]
    add_monitors: Vec<String>,
    #[serde(rename = "addCommands")]
    add_commands: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct McpEditorModule {
    id: String,
    access: String,
    sudo: bool,
    sensitive: bool,
    /// `inherited` or `extra`
    source: String,
    enabled: bool,
    #[serde(rename = "blockedReason", skip_serializing_if = "Option::is_none")]
    blocked_reason: Option<String>,
}

fn parse_mcp_access_mode(value: &str) -> Result<McpAccessMode, ()> {
    match value {
        "off" => Ok(McpAccessMode::Off),
        "read_only" => Ok(McpAccessMode::ReadOnly),
        "read_write" => Ok(McpAccessMode::ReadWrite),
        _ => Err(()),
    }
}

fn parse_mcp_modules_mode(value: &str) -> Result<McpModulesMode, ()> {
    match value {
        "follow_host" => Ok(McpModulesMode::FollowHost),
        "none" => Ok(McpModulesMode::None),
        _ => Err(()),
    }
}

fn mcp_modules_mode_as_str(mode: McpModulesMode) -> &'static str {
    match mode {
        McpModulesMode::FollowHost => "follow_host",
        McpModulesMode::None => "none",
    }
}

fn mcp_global_from_state(state: &McpAccessState) -> Result<McpAccessGlobal, ()> {
    Ok(McpAccessGlobal {
        enabled: state.enabled,
        socket_group: McpAccessGlobal::default().socket_group,
        default_mode: parse_mcp_access_mode(&state.default_mode)?,
        default_modules: parse_mcp_modules_mode(&state.default_modules)?,
    })
}

fn parse_mcp_access_host(row: &McpAccessHost) -> Result<McpAccessHostOverride, String> {
    let mode = match row.mode.as_deref() {
        None | Some("default") | Some("") => None,
        Some(value) => Some(parse_mcp_access_mode(value).map_err(|_| {
            format!("Invalid MCP access for host '{}'", row.host_id)
        })?),
    };
    let modules = match row.modules.as_deref() {
        None | Some("default") | Some("") => None,
        Some(value) => Some(parse_mcp_modules_mode(value).map_err(|_| {
            format!("Invalid MCP modules for host '{}'", row.host_id)
        })?),
    };
    Ok(McpAccessHostOverride {
        mode,
        modules,
        disabled_monitors: row.disabled_monitors.clone(),
        disabled_commands: row.disabled_commands.clone(),
        extra_monitors: row.extra_monitors.clone(),
        extra_commands: row.extra_commands.clone(),
    })
}

/// Draft UI rows: keep disabled/extra lists even if mode/modules strings are invalid.
fn mcp_override_from_draft_row(row: &McpAccessHost) -> McpAccessHostOverride {
    parse_mcp_access_host(row).unwrap_or_else(|_| McpAccessHostOverride {
        mode: None,
        modules: None,
        disabled_monitors: row.disabled_monitors.clone(),
        disabled_commands: row.disabled_commands.clone(),
        extra_monitors: row.extra_monitors.clone(),
        extra_commands: row.extra_commands.clone(),
    })
}

fn core_connection_from_variant_map(map: &QVariantMap) -> configuration::CoreConnectionProfile {
    let host = map.value("host".into(), QString::from("").into()).to_qbytearray().to_string();
    let port_text = map.value("port".into(), QString::from("").into()).to_qbytearray().to_string();
    let port = port_text.parse::<u16>().ok().filter(|port| *port > 0);
    let username_text = map
        .value("username".into(), QString::from("").into())
        .to_qbytearray()
        .to_string();
    let username = if username_text.is_empty() {
        None
    }
    else {
        Some(username_text)
    };
    let socket_text = map
        .value("remoteSocketPath".into(), QString::from("").into())
        .to_qbytearray()
        .to_string();
    let remote_socket_path = if socket_text.is_empty() {
        None
    }
    else {
        Some(socket_text)
    };
    let optional_string = |key: &str| -> Option<String> {
        let text = map
            .value(key.into(), QString::from("").into())
            .to_qbytearray()
            .to_string();
        if text.is_empty() {
            None
        }
        else {
            Some(text)
        }
    };

    configuration::CoreConnectionProfile {
        host,
        port,
        username,
        remote_socket_path,
        transport: Default::default(),
        auto_connect: map.value("autoConnect".into(), false.into()).to_bool(),
        password: optional_string("password"),
        private_key_path: optional_string("privateKeyPath"),
        private_key_passphrase: optional_string("privateKeyPassphrase"),
        agent_key_identifier: optional_string("agentKeyIdentifier"),
        saved_core_addresses: Vec::new(),
    }
}