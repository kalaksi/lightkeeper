/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

#[cfg(any(feature = "gui", feature = "core"))]
extern crate openssl;

pub mod error;
pub mod module;
pub mod configuration;
pub mod mcp_access;
#[cfg(any(feature = "gui", feature = "core"))]
pub mod host_manager;
#[cfg(any(feature = "gui", feature = "core"))]
pub mod connection_manager;
#[cfg(any(feature = "gui", feature = "core"))]
pub mod command_handler;
#[cfg(any(feature = "gui", feature = "core"))]
pub mod monitor_manager;
pub mod secrets_manager;
// Made public for integration tests
#[cfg(feature = "core")]
pub mod file_secret_store;
mod host;
pub use host::{Host, HostSetting, HostState, InvocationDetails, CERT_MONITOR_HOST_ID};
pub mod utils;
pub mod enums;
// Made public for integration tests
pub mod frontend;
pub mod metrics;
#[cfg(any(feature = "gui", feature = "core"))]
mod notification_delivery;
#[cfg(any(feature = "gui", feature = "core"))]
pub mod notification_service;
#[cfg(any(feature = "gui", feature = "core"))]
pub mod news;
pub mod file_handler;
pub mod remote_core;
#[cfg(any(feature = "gui", feature = "core"))]
pub mod backend;

#[cfg(any(feature = "gui", feature = "core"))]
pub use module::ModuleFactory;
pub use configuration::Configuration;
#[cfg(any(feature = "gui", feature = "core"))]
use std::sync::atomic::AtomicU64;
#[cfg(any(feature = "gui", feature = "core"))]
use std::sync::Arc;
#[cfg(any(feature = "gui", feature = "core"))]
use std::cell::RefCell;
#[cfg(any(feature = "gui", feature = "core"))]
use std::rc::Rc;
#[cfg(any(feature = "gui", feature = "core"))]
use host_manager::HostManager;
#[cfg(any(feature = "gui", feature = "core"))]
use monitor_manager::MonitorManager;
#[cfg(any(feature = "gui", feature = "core"))]
use connection_manager::ConnectionManager;
#[cfg(any(feature = "gui", feature = "core"))]
use command_handler::CommandHandler;
#[cfg(any(feature = "gui", feature = "core"))]
use module::command::{CommandResult, UIAction};

#[derive(PartialEq)]
pub enum ExitReason {
    Quit,
    Restart,
    /// Restart without automatically connecting to remote core.
    RestartLocal,
}

#[cfg(any(feature = "gui", feature = "core"))]
pub struct CoreComponents {
    pub module_factory: Arc<ModuleFactory>,
    pub host_manager: Rc<RefCell<HostManager>>,
    pub connection_manager: ConnectionManager,
    pub command_handler: CommandHandler,
    pub monitor_manager: MonitorManager,
}

#[cfg(any(feature = "gui", feature = "core"))]
impl CoreComponents {
    /// Reconfigure managers in place, retaining host states for unchanged hosts (same as local reload).
    /// Returns host IDs whose state was reset due to a configuration change.
    pub fn reconfigure(
        &mut self,
        main_config: &Configuration,
        hosts_config: &configuration::Hosts,
        secret_store: Arc<dyn secrets_manager::SecretStore>,
        start_connection_processing: bool,
    ) -> Vec<String> {
        let mut hosts_config = hosts_config.clone();
        let (runtime_secrets, secret_errors) = Configuration::prepare_host_secrets(&mut hosts_config, secret_store);

        self.connection_manager.configure(&hosts_config, &runtime_secrets);
        drop(runtime_secrets);
        let reset_hosts = self.host_manager.borrow_mut().configure(&hosts_config);
        self.monitor_manager.configure(
            &hosts_config,
            self.connection_manager.new_request_sender(),
            self.host_manager.borrow().new_state_update_sender(),
        );
        self.command_handler.configure(
            &hosts_config,
            &main_config.preferences,
            self.connection_manager.new_request_sender(),
            self.host_manager.borrow().new_state_update_sender(),
        );

        self.host_manager.borrow_mut().start_receiving_updates();
        if start_connection_processing {
            self.connection_manager.start_processing_requests();
        }
        self.command_handler.start_processing_responses();
        self.monitor_manager.start_processing_responses();
        self.monitor_manager.start_timers(
            &hosts_config,
            main_config.preferences.auto_refresh_interval,
            main_config.preferences.cert_monitor_refresh_interval,
            self.host_manager.borrow().frontend_update_senders(),
        );

        self.host_manager.borrow_mut().set_config_errors(secret_errors);

        reset_hosts
    }

    /// Refresh monitors related to a command.
    pub fn refresh_monitors_for_command(&mut self, client_label: &str, host_id: &str, command_id: &str) -> Vec<u64> {
        let Some(command) = self
            .command_handler
            .get_command_for_host(&host_id.to_string(), &command_id.to_string())
        else {
            return Vec::new();
        };

        if command.display_options.parent_id.is_empty() {
            self.monitor_manager
                .refresh_monitors_of_category(client_label, host_id, &command.display_options.category)
        }
        else {
            self.monitor_manager
                .refresh_monitors_by_id(client_label, &host_id.to_string(), &command.display_options.parent_id)
        }
    }

    /// After a finished command, refresh related monitors so every client sees the same host state.
    pub fn refresh_monitors_after_command(&mut self, client_label: &str, invocation_id: u64, host_id: &str, result: &CommandResult) {
        if invocation_id == 0 || result.progress < 100 {
            return;
        }

        let Some(command) = self
            .command_handler
            .get_command_for_host(&host_id.to_string(), &result.command_id)
        else {
            return;
        };

        let refresh_related_monitors = matches!(
            command.display_options.action,
            UIAction::None | UIAction::FollowOutput
        ) && !command.display_options.category.is_empty()
            && !command.display_options.category.starts_with('_');

        if refresh_related_monitors {
            let _invocation_ids = self.refresh_monitors_for_command(client_label, host_id, &result.command_id);
        }
    }

    /// Applies config in place when running managers can take it, otherwise falls back to reconfigure().
    /// Returns None if applied in place, otherwise host IDs whose state was reset.
    pub fn apply_config(
        &mut self,
        previous_main_config: &Configuration,
        previous_hosts_config: &configuration::Hosts,
        main_config: &Configuration,
        hosts_config: &configuration::Hosts,
        secret_store: Arc<dyn secrets_manager::SecretStore>,
        start_connection_processing: bool,
    ) -> Option<Vec<String>> {
        let soft_applied = apply_soft_config_update(
            &self.host_manager.borrow(),
            &mut self.monitor_manager,
            secret_store.clone(),
            previous_main_config,
            previous_hosts_config,
            main_config,
            hosts_config,
        );
        if soft_applied {
            None
        }
        else {
            Some(self.reconfigure(main_config, hosts_config, secret_store, start_connection_processing))
        }
    }
}

/// Applies config updates that running managers can take without reconfigure(), like local mode soft writes.
/// Returns false if reconfigure() is still needed.
#[cfg(any(feature = "gui", feature = "core"))]
fn apply_soft_config_update(
    host_manager: &HostManager,
    monitor_manager: &mut MonitorManager,
    secret_store: Arc<dyn secrets_manager::SecretStore>,
    previous_main_config: &Configuration,
    previous_hosts_config: &configuration::Hosts,
    main_config: &Configuration,
    hosts_config: &configuration::Hosts,
) -> bool {
    // Only used by the frontend or on startup. show_charts and license_key are handled separately by the metrics owner.
    // Timer intervals are applied below via start_timers without a full reconfigure.
    let previous_preferences = &previous_main_config.preferences;
    let mut preferences = main_config.preferences.clone();
    preferences.refresh_hosts_on_start = previous_preferences.refresh_hosts_on_start;
    preferences.close_to_tray = previous_preferences.close_to_tray;
    preferences.show_monitor_notifications = previous_preferences.show_monitor_notifications;
    preferences.notifications = previous_preferences.notifications.clone();
    preferences.show_charts = previous_preferences.show_charts;
    preferences.license_key = previous_preferences.license_key.clone();
    preferences.show_chart_threshold_lines = previous_preferences.show_chart_threshold_lines;
    preferences.editor_preferences = previous_preferences.editor_preferences.clone();
    preferences.auto_refresh_interval = previous_preferences.auto_refresh_interval;
    preferences.cert_monitor_refresh_interval = previous_preferences.cert_monitor_refresh_interval;
    if preferences != *previous_preferences || hosts_config.certificate_monitors != previous_hosts_config.certificate_monitors {
        return false;
    }

    if main_config.preferences.auto_refresh_interval != previous_preferences.auto_refresh_interval
        || main_config.preferences.cert_monitor_refresh_interval != previous_preferences.cert_monitor_refresh_interval
    {
        monitor_manager.start_timers(
            hosts_config,
            main_config.preferences.auto_refresh_interval,
            main_config.preferences.cert_monitor_refresh_interval,
            host_manager.frontend_update_senders(),
        );
    }

    let mut runtime_hosts = hosts_config.clone();
    Configuration::prepare_host_secrets(&mut runtime_hosts, secret_store);
    host_manager.apply_monitors_acknowledged(&runtime_hosts)
}

#[cfg(any(feature = "gui", feature = "core"))]
pub fn initialize_openssl() -> Result<(), error::LkError> {
    // Due to some weirdness between ssh2, openssl and qmetaobject crates, openssl initialization needs to be forced here.
    // Otherwise, there might be a problem in ssh2 handshake with error "Unable to exchange encryption keys" for no apparent reason.
    let _ = openssl::ssl::SslConnector::builder(openssl::ssl::SslMethod::tls())
        .map_err(|error| error::LkError::other(format!("Failed to initialize OpenSSL: {}", error)))?;

    Ok(())
}

#[cfg(any(feature = "gui", feature = "core"))]
pub fn initialize_core(
    main_config: &Configuration,
    hosts_config: &configuration::Hosts,
    module_factory: Arc<ModuleFactory>,
    secret_store: Arc<dyn secrets_manager::SecretStore>,
) -> Result<CoreComponents, error::LkError> {

    initialize_openssl()?;

    if let Err(error) = file_handler::remove_expired_temporary_files() {
        log::error!("Failed to clean up expired temporary cache files: {}", error);
    }

    let host_manager = Rc::new(RefCell::new(HostManager::new()));
    let connection_manager = ConnectionManager::new(module_factory.clone());
    let invocation_id_counter = Arc::new(AtomicU64::new(0));
    let monitor_manager = MonitorManager::new(
        host_manager.clone(),
        module_factory.clone(),
        invocation_id_counter.clone(),
    );
    let command_handler = CommandHandler::new(
        host_manager.clone(),
        module_factory.clone(),
        invocation_id_counter,
    );

    let mut core = CoreComponents {
        module_factory,
        host_manager,
        connection_manager,
        command_handler,
        monitor_manager,
    };
    core.reconfigure(main_config, hosts_config, secret_store, true);

    Ok(core)
}

#[cfg(feature = "gui")]
pub fn run(
    config_dir: &String,
    main_config: &Configuration,
    hosts_config: &configuration::Hosts,
    group_config: &configuration::Groups,
    skip_core_auto_connect: bool,
    test: bool,
) -> Result<ExitReason, String> {

    let secret_store: Arc<dyn secrets_manager::SecretStore> = Arc::new(secrets_manager::KeyringSecretStore);
    let core = Rc::new(RefCell::new(
        initialize_core(
            main_config,
            hosts_config,
            Arc::new(ModuleFactory::new()),
            secret_store.clone(),
        )
        .map_err(String::from)?,
    ));

    let module_metadatas = core.borrow().module_factory.get_module_metadatas();
    let command_backend: Box<dyn backend::CommandBackend> =
        Box::new(backend::LocalCommandBackend::new(core.clone()));
    let config_backend: Box<dyn backend::ConfigBackend> =
        Box::new(backend::LocalConfigBackend::new(config_dir.clone(), secret_store.clone()));

    let mut frontend = frontend::qt::QmlFrontend::new(
        config_dir,
        main_config,
        hosts_config,
        group_config,
        module_metadatas,
    );

    let metrics_manager = metrics::MetricsManager::new(frontend.new_update_sender(), main_config.preferences.license_key.clone());

    let news_manager = Some(news::NewsManager::new(
        main_config.news.clone(),
        frontend.new_update_sender(),
    ));

    // Observer has to be added before the frontend takes its initial display data in start(). Otherwise, initial
    // data points processed in between are lost and initial status summary icons are randomly not shown.
    let update_sender = frontend.new_update_sender();
    core.borrow().host_manager.borrow_mut().add_observer(update_sender.clone());
    core.borrow().host_manager.borrow().send_config_errors(&update_sender);
    if !test {
        Ok(frontend.start(
            command_backend,
            config_backend,
            core,
            secret_store,
            metrics_manager,
            news_manager,
            false,
            skip_core_auto_connect,
        ))
    }
    else {
        // TODO
        Ok(ExitReason::Quit)
    }
}
