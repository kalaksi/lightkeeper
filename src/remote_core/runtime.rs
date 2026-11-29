/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;

use crate::configuration;
use crate::enums::Criticality;
use crate::error::LkError;
use crate::file_handler;
use crate::frontend;
use crate::mcp_access::{
    resolve_effective_host,
    EffectiveMcpHost,
    HostModuleCatalog,
    McpAccessMode,
    McpCapabilities,
    McpHostCapability,
    McpHostStatus,
    McpModuleCapability,
    McpMonitorStatus,
    McpPolicy,
    McpUserParameter,
};
use crate::metrics::MetricsManager;
use crate::module::{ModuleAccess, ModuleSpecification, ModuleType};
use crate::secrets_manager::SecretStore;
use crate::Configuration;
use crate::CoreComponents;
use crate::ModuleFactory;

pub struct CoreRuntime {
    pub core: CoreComponents,
    pub config_dir: String,
    pub secret_store: Arc<dyn SecretStore>,
    /// Configuration that the running managers were last configured with.
    pub applied_config: (Configuration, configuration::Hosts),
    /// MCP allowlist resolved from `applied_config` (rebuilt on apply/startup).
    pub mcp_policy: McpPolicy,
    metrics_manager: Option<Arc<Mutex<MetricsManager>>>,
    /// Permanent HostManager/metrics observer. Producers always send here.
    /// A bridge thread forwards each update to `session_update_sink` when set, otherwise drops it.
    update_bus_tx: mpsc::Sender<frontend::UIUpdate>,
    /// TODO: fan out to multiple session sinks in session registry.
    session_update_sink: Arc<Mutex<Option<mpsc::Sender<frontend::UIUpdate>>>>,
}

impl CoreRuntime {
    #[cfg(feature = "core")]
    pub fn new(
        main_config: &Configuration,
        hosts_config: &configuration::Hosts,
        config_dir: String,
        secrets_key_file: Option<PathBuf>,
    ) -> Result<Self, LkError> {
        let data_dir = file_handler::get_data_dir()?;
        let config_path = if config_dir.is_empty() {
            file_handler::get_config_dir()
        }
        else {
            PathBuf::from(&config_dir)
        };
        let secret_store: Arc<dyn SecretStore> = Arc::new(crate::file_secret_store::FileSecretStore::open(
            data_dir,
            config_path,
            secrets_key_file,
        )?);
        Self::new_with(main_config, hosts_config, Arc::new(ModuleFactory::new()), config_dir, secret_store)
    }

    pub fn new_with(
        main_config: &Configuration,
        hosts_config: &configuration::Hosts,
        module_factory: Arc<ModuleFactory>,
        config_dir: String,
        secret_store: Arc<dyn SecretStore>,
    ) -> Result<Self, LkError> {
        let mut core = crate::initialize_core(main_config, hosts_config, module_factory, secret_store.clone())?;

        if main_config.preferences.refresh_hosts_on_start {
            let host_ids = core.monitor_manager.refresh_platform_info_all();
            log::info!("Initialized {} host(s)", host_ids.len());
        }

        let (update_bus_tx, update_bus_rx) = mpsc::channel();
        core.host_manager.borrow_mut().add_observer(update_bus_tx.clone());

        let session_update_sink: Arc<Mutex<Option<mpsc::Sender<frontend::UIUpdate>>>> = Arc::new(Mutex::new(None));
        let sink_for_bus = session_update_sink.clone();
        thread::spawn(move || {
            while let Ok(update) = update_bus_rx.recv() {
                if let Some(sender) = sink_for_bus.lock().unwrap().as_ref() {
                    let _ = sender.send(update);
                }
            }
        });

        let metrics_manager = if main_config.preferences.show_charts {
            Some(Self::start_metrics(update_bus_tx.clone())?)
        }
        else {
            log::debug!("Charts are disabled.");
            None
        };

        let mut runtime = CoreRuntime {
            core,
            config_dir,
            secret_store,
            applied_config: (main_config.clone(), hosts_config.clone()),
            mcp_policy: McpPolicy::default(),
            metrics_manager,
            update_bus_tx,
            session_update_sink,
        };
        runtime.rebuild_mcp_policy();
        runtime.attach_metrics_ingest();

        Ok(runtime)
    }

    pub fn default_socket_path() -> Result<PathBuf, LkError> {
        Ok(file_handler::get_data_dir()?.join("core.sock"))
    }

    pub fn default_mcp_socket_path() -> Result<PathBuf, LkError> {
        Ok(file_handler::get_data_dir()?.join("mcp").join("mcp.sock"))
    }

    /// Per-host MCP capability view from cached policy + module metadata (not full GetConfig).
    /// Hosts with MCP mode Off are omitted.
    pub fn mcp_capabilities(&self) -> McpCapabilities {
        let (monitor_meta, command_meta) = module_capability_maps(&self.core.module_factory);
        let mut hosts: Vec<_> = self
            .mcp_policy
            .hosts
            .iter()
            .filter(|(_, effective)| effective.mode != McpAccessMode::Off)
            .map(|(host_id, effective)| McpHostCapability {
                host_id: host_id.clone(),
                mode: effective.mode,
                monitors: module_capabilities(&effective.monitors, &monitor_meta),
                commands: module_capabilities(&effective.commands, &command_meta),
            })
            .collect();

        hosts.sort_by(|left, right| left.host_id.cmp(&right.host_id));
        McpCapabilities { enabled: self.mcp_policy.enabled, hosts }
    }

    pub fn mcp_effective_for_host(&self, host_id: &str) -> Option<&EffectiveMcpHost> {
        self.mcp_policy.hosts.get(host_id)
    }

    /// Live monitor snapshot for one MCP-exposed host (policy-filtered).
    pub fn mcp_host_status(&self, host_id: &str) -> Option<McpHostStatus> {
        let effective = self.mcp_effective_for_host(host_id)?;
        if !self.mcp_policy.enabled || effective.mode == McpAccessMode::Off {
            return None;
        }

        let groups = self
            .applied_config
            .1
            .hosts
            .get(host_id)
            .map(|settings| settings.groups.clone())
            .unwrap_or_default();

        let display_data = self.core.host_manager.borrow().get_display_data();
        let Some(host_display) = display_data.hosts.get(host_id)
        else {
            let mut monitors: Vec<_> = effective
                .monitors
                .iter()
                .map(|monitor_id| McpMonitorStatus {
                    id: monitor_id.clone(),
                    value: String::new(),
                    label: String::new(),
                    criticality: Criticality::NoData.to_string(),
                })
                .collect();
            monitors.sort_by(|left, right| left.id.cmp(&right.id));
            return Some(McpHostStatus {
                host_id: host_id.to_string(),
                status: "unknown".to_string(),
                platform: String::new(),
                groups,
                monitors,
                critical_count: 0,
                warning_count: 0,
                error_count: 0,
            });
        };

        let host_state = &host_display.host_state;
        let platform = &host_state.host.platform;
        let platform_text = if platform.is_set() {
            format!(
                "{} {} {} {}",
                platform.os, platform.os_flavor, platform.os_version, platform.architecture
            )
        }
        else {
            String::new()
        };

        let mut monitors = Vec::new();
        let mut critical_count = 0_u32;
        let mut warning_count = 0_u32;
        let mut error_count = 0_u32;
        for monitor_id in &effective.monitors {
            let Some(monitor_data) = host_state.monitor_data.get(monitor_id)
            else {
                monitors.push(McpMonitorStatus {
                    id: monitor_id.clone(),
                    value: String::new(),
                    label: String::new(),
                    criticality: Criticality::NoData.to_string(),
                });
                continue;
            };
            let latest = monitor_data.values.back();
            let criticality = latest.map(|point| point.criticality).unwrap_or(Criticality::NoData);
            match criticality {
                Criticality::Critical => critical_count += 1,
                Criticality::Warning => warning_count += 1,
                Criticality::Error => error_count += 1,
                _ => {}
            }
            monitors.push(McpMonitorStatus {
                id: monitor_id.clone(),
                value: latest.map(|point| point.value.clone()).unwrap_or_default(),
                label: latest.map(|point| point.label.clone()).unwrap_or_default(),
                criticality: criticality.to_string(),
            });
        }
        monitors.sort_by(|left, right| left.id.cmp(&right.id));

        Some(McpHostStatus {
            host_id: host_id.to_string(),
            status: host_state.status.to_string(),
            platform: platform_text,
            groups,
            monitors,
            critical_count,
            warning_count,
            error_count,
        })
    }

    /// Denial reason when an MCP session must not touch this host.
    pub fn mcp_deny_host(&self, host_id: &str) -> Option<String> {
        if !self.mcp_policy.enabled {
            return Some("MCP access is disabled".to_string());
        }
        match self.mcp_effective_for_host(host_id) {
            None => Some(format!("host '{host_id}' is not configured")),
            Some(effective) if effective.mode == McpAccessMode::Off => Some(format!("host '{host_id}' is not exposed to MCP")),
            Some(_) => None,
        }
    }

    pub fn mcp_deny_command(&self, host_id: &str, command_id: &str) -> Option<String> {
        if command_id == "_custom-command" {
            return Some("GUI custom commands are not available on MCP sessions".to_string());
        }
        if let Some(reason) = self.mcp_deny_host(host_id) {
            return Some(reason);
        }
        let effective = self.mcp_effective_for_host(host_id)?;
        if !effective.commands.contains(command_id) {
            return Some(format!("command '{command_id}' is not allowed for host '{host_id}' over MCP"));
        }
        None
    }

    pub fn mcp_deny_monitor(&self, host_id: &str, monitor_id: &str) -> Option<String> {
        if let Some(reason) = self.mcp_deny_host(host_id) {
            return Some(reason);
        }
        let effective = self.mcp_effective_for_host(host_id)?;
        if !effective.monitors.contains(monitor_id) {
            return Some(format!("monitor '{monitor_id}' is not allowed for host '{host_id}' over MCP"));
        }
        None
    }

    pub fn mcp_allowed_command_ids(&self, host_id: &str) -> std::collections::BTreeSet<String> {
        self.mcp_effective_for_host(host_id)
            .map(|effective| effective.commands.clone())
            .unwrap_or_default()
    }

    pub fn mcp_exposed_host_ids(&self) -> Vec<String> {
        self.mcp_policy
            .hosts
            .iter()
            .filter(|(_, effective)| effective.mode != McpAccessMode::Off)
            .map(|(host_id, _)| host_id.clone())
            .collect()
    }

    fn rebuild_mcp_policy(&mut self) {
        let (main_config, hosts_config) = &self.applied_config;
        let (monitor_meta, command_meta) = module_capability_maps(&self.core.module_factory);
        let mut hosts = HashMap::new();
        for (host_id, settings) in &hosts_config.hosts {
            let catalog = host_module_catalog(settings, &monitor_meta, &command_meta);
            hosts.insert(
                host_id.clone(),
                resolve_effective_host(&main_config.mcp_access, &settings.mcp_access, &catalog),
            );
        }
        self.mcp_policy = McpPolicy {
            enabled: main_config.mcp_access.enabled,
            hosts,
        };
    }

    /// `send_config_errors` should be false when reconfigure follows, since it sends the new errors itself.
    pub fn attach_session_updates(&self, sender: mpsc::Sender<frontend::UIUpdate>, send_config_errors: bool) {
        if send_config_errors {
            self.core.host_manager.borrow().send_config_errors(&sender);
        }
        *self.session_update_sink.lock().unwrap() = Some(sender);
    }

    pub fn clear_session_update_sender(&self) {
        *self.session_update_sink.lock().unwrap() = None;
    }

    pub fn get_metrics(&self, host_id: &str, monitor_id: &str, start_time: i64, end_time: i64) -> Result<u64, LkError> {
        let Some(metrics_manager) = &self.metrics_manager
        else {
            return Err(LkError::other("Charts are disabled on the remote core"));
        };
        metrics_manager
            .lock()
            .unwrap()
            .get_metrics(host_id, monitor_id, start_time, end_time)
    }

    pub fn get_alerts(
        &self,
        host_id: &str,
        monitor_id: &str,
        search_text: &str,
        start_time: i64,
        end_time: i64,
    ) -> Result<u64, LkError> {
        let Some(metrics_manager) = &self.metrics_manager
        else {
            return Err(LkError::other("Charts are disabled on the remote core"));
        };
        metrics_manager
            .lock()
            .unwrap()
            .get_alerts(host_id, monitor_id, search_text, start_time, end_time)
    }

    /// Attach metrics ingest to the current HostManager (startup, or when charts are enabled).
    pub fn attach_metrics_ingest(&mut self) {
        let Some(metrics_manager) = self.metrics_manager.clone()
        else {
            return;
        };

        let (sender, receiver) = mpsc::channel();
        self.core.host_manager.borrow_mut().add_observer(sender);

        thread::spawn(move || {
            while let Ok(update) = receiver.recv() {
                let frontend::UIUpdate::Host(display_data) = update
                else {
                    continue;
                };

                let Some(new_monitoring_data) = display_data.new_monitoring_data
                else {
                    continue;
                };

                let monitor_id = new_monitoring_data.1.monitor_id.clone();
                let previous = display_data.host_state.monitor_data.get(&monitor_id).and_then(|monitor_data| {
                    if monitor_data.values.len() >= 2 {
                        monitor_data.values.get(monitor_data.values.len() - 2).cloned()
                    }
                    else {
                        None
                    }
                });

                if let Some(current) = new_monitoring_data.1.values.back().cloned() {
                    let mut metrics_manager = metrics_manager.lock().unwrap();
                    if let Err(error) = metrics_manager.insert_alert_transitions(
                        &display_data.host_state.host.name,
                        &monitor_id,
                        previous.as_ref(),
                        &current,
                        new_monitoring_data.1.display_options.use_multivalue,
                        &new_monitoring_data.1.display_options.display_text,
                    ) {
                        log::error!("Error inserting alert history: {}", error);
                    }
                }

                if new_monitoring_data.1.display_options.use_with_charts {
                    let mut metrics_manager = metrics_manager.lock().unwrap();
                    for data_point in &new_monitoring_data.1.values {
                        if let Err(error) = metrics_manager.insert_data_point(
                            &display_data.host_state.host.name,
                            &new_monitoring_data.1.monitor_id,
                            data_point,
                        ) {
                            log::error!("Error inserting chart data point: {}", error);
                        }
                    }
                }
            }
        });
    }

    /// Reconfigure core managers in place (retains host state) and align metrics with preferences.
    /// Returns host IDs whose state was reset due to a configuration change.
    pub fn reconfigure(&mut self, main_config: &Configuration, hosts_config: &configuration::Hosts) -> Vec<String> {
        let reset_hosts = self.core.reconfigure(main_config, hosts_config, self.secret_store.clone(), true);
        self.applied_config = (main_config.clone(), hosts_config.clone());
        self.rebuild_mcp_policy();
        if let Err(error) = self.refresh_metrics(main_config) {
            log::error!("Failed to refresh metrics after config update: {}", error);
        }
        reset_hosts
    }

    /// Soft apply against the last applied configuration (see crate::apply_soft_config_update()), plus metrics alignment.
    /// Returns false if reconfigure() is still needed.
    pub fn apply_soft_update(&mut self, main_config: &Configuration, hosts_config: &configuration::Hosts) -> bool {
        let (previous_main_config, previous_hosts_config) = &self.applied_config;
        let host_manager = self.core.host_manager.clone();
        let soft_applied = crate::apply_soft_config_update(
            &host_manager.borrow(),
            &mut self.core.monitor_manager,
            self.secret_store.clone(),
            previous_main_config,
            previous_hosts_config,
            main_config,
            hosts_config,
        );
        if !soft_applied {
            return false;
        }

        if let Err(error) = self.refresh_metrics(main_config) {
            log::error!("Failed to refresh metrics after config update: {}", error);
        }
        self.applied_config = (main_config.clone(), hosts_config.clone());
        self.rebuild_mcp_policy();
        true
    }

    /// Align metrics service with preferences after configuration reload.
    /// Does not re-attach ingest when charts stay enabled: HostManager observers survive in-place reconfigure.
    pub fn refresh_metrics(&mut self, main_config: &Configuration) -> Result<(), LkError> {
        match (self.metrics_manager.is_some(), main_config.preferences.show_charts) {
            (false, true) => {
                self.metrics_manager = Some(Self::start_metrics(self.update_bus_tx.clone())?);
                self.attach_metrics_ingest();
            }
            (true, false) => {
                if let Some(metrics_manager) = self.metrics_manager.take() {
                    if let Err(error) = metrics_manager.lock().unwrap().stop() {
                        log::error!("Error stopping metrics server: {}", error);
                    }
                }
            }
            (true, true) | (false, false) => {}
        }
        Ok(())
    }

    fn start_metrics(update_bus_tx: mpsc::Sender<frontend::UIUpdate>) -> Result<Arc<Mutex<MetricsManager>>, LkError> {
        let (metrics_update_sender, metrics_update_receiver) = mpsc::channel();
        thread::spawn(move || {
            while let Ok(update) = metrics_update_receiver.recv() {
                let _ = update_bus_tx.send(update);
            }
        });

        let mut metrics_manager = MetricsManager::new(metrics_update_sender);
        if let Err(error) = metrics_manager.start_service() {
            log::error!("Failed to start metrics server. Charts will not be available: {}", error);
        }

        Ok(Arc::new(Mutex::new(metrics_manager)))
    }

    pub fn stop(&mut self) {
        self.clear_session_update_sender();
        self.core.command_handler.stop();
        self.core.monitor_manager.stop();
        self.core.host_manager.borrow_mut().stop();
        self.core.connection_manager.stop();
    }
}

impl Drop for CoreRuntime {
    fn drop(&mut self) {
        if let Some(metrics_manager) = self.metrics_manager.take() {
            if let Err(error) = metrics_manager.lock().unwrap().stop() {
                log::error!("Error stopping metrics server: {}", error);
            }
        }
        self.stop();
    }
}

struct ModuleMeta {
    access: ModuleAccess,
    description: String,
    user_parameters: Vec<McpUserParameter>,
}

fn module_capability_maps(factory: &ModuleFactory) -> (HashMap<String, ModuleMeta>, HashMap<String, ModuleMeta>) {
    let mut monitors = HashMap::new();
    let mut commands = HashMap::new();
    for metadata in factory.get_module_metadatas() {
        let access = metadata.access.unwrap_or(ModuleAccess::Write);
        let user_parameters = if metadata.module_spec.module_type == ModuleType::Command {
            let spec = ModuleSpecification::command(&metadata.module_spec.id, "latest");
            factory
                .new_command(&spec, &BTreeMap::new())
                .map(|command| {
                    command
                        .get_display_options()
                        .user_parameters
                        .iter()
                        .map(|field| McpUserParameter {
                            field_type: field.field_type.to_string(),
                            label: field.label.clone(),
                            is_secret: field.is_secret,
                            default_value: field.default_value.clone(),
                            units: field.units.clone(),
                            validator_regexp: field.validator_regexp.clone(),
                            options: field.options.clone(),
                        })
                        .collect()
                })
                .unwrap_or_default()
        }
        else {
            Vec::new()
        };
        let entry = ModuleMeta {
            access,
            description: metadata.description.clone(),
            user_parameters,
        };
        match metadata.module_spec.module_type {
            ModuleType::Monitor => {
                monitors.insert(metadata.module_spec.id.clone(), entry);
            }
            ModuleType::Command => {
                commands.insert(metadata.module_spec.id.clone(), entry);
            }
            ModuleType::Connector | ModuleType::Unknown => {}
        }
    }
    (monitors, commands)
}

fn host_module_catalog(
    settings: &configuration::HostSettings,
    monitor_meta: &HashMap<String, ModuleMeta>,
    command_meta: &HashMap<String, ModuleMeta>,
) -> HostModuleCatalog {
    let mut monitors = HashMap::new();
    for id in settings.effective.monitors.keys() {
        let access = monitor_meta.get(id).map(|meta| meta.access).unwrap_or(ModuleAccess::Write);
        monitors.insert(id.clone(), access);
    }
    let mut commands = HashMap::new();
    for id in settings.effective.commands.keys() {
        let access = command_meta.get(id).map(|meta| meta.access).unwrap_or(ModuleAccess::Write);
        commands.insert(id.clone(), access);
    }
    HostModuleCatalog { monitors, commands }
}

fn module_capabilities(ids: &std::collections::BTreeSet<String>, meta: &HashMap<String, ModuleMeta>) -> Vec<McpModuleCapability> {
    ids.iter()
        .map(|id| {
            let (access, description, user_parameters) = match meta.get(id) {
                Some(entry) => (
                    entry.access.as_str().to_string(),
                    entry.description.clone(),
                    entry.user_parameters.clone(),
                ),
                None => (ModuleAccess::Write.as_str().to_string(), String::new(), Vec::new()),
            };
            McpModuleCapability {
                id: id.clone(),
                access,
                description,
                user_parameters,
            }
        })
        .collect()
}
