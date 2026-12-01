/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */


use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::str::FromStr;
use std::sync::mpsc;
use std::thread;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::configuration::HostSettings;
use crate::error::LkError;
use crate::frontend::frontend::ConfirmationRequest;
use crate::module::platform_info;
use crate::module::{
    ModuleSpecification,
    monitoring::MonitoringData,
    monitoring::DataPoint,
    command::CommandResult,
};

use crate::{
    enums::HostStatus,
    enums::Criticality,
    utils::VersionNumber,
    utils::ErrorMessage,
    host::Host,
    frontend,
    configuration,
};

const DATA_POINT_BUFFER_SIZE: usize = 2;


/// Manages the host states.
pub struct HostManager {
    hosts: Arc<Mutex<HostStateCollection>>,
    /// Only meant for tracking config changes in re-configuration.
    current_config: Arc<Mutex<BTreeMap<String, HostSettings>>>,

    /// Provides sender handles for sending StateUpdateMessages to this instance.
    data_sender_prototype: Option<mpsc::Sender<StateUpdateMessage>>,
    data_receiver: Option<mpsc::Receiver<StateUpdateMessage>>,
    receiver_thread: Option<thread::JoinHandle<()>>,
    frontend_state_sender: Arc<Mutex<Vec<mpsc::Sender<frontend::UIUpdate>>>>,
    /// Errors from the latest configuration, paired with host IDs. Kept so they can be sent to observers added later.
    config_errors: Vec<(String, LkError)>,
}

impl HostManager {
    pub fn new() -> HostManager {
        let hosts = Arc::new(Mutex::new(HostStateCollection::new()));
        let frontend_state_sender = Arc::new(Mutex::new(Vec::new()));

        HostManager {
            hosts: hosts,
            current_config: Arc::new(Mutex::new(BTreeMap::new())),
            frontend_state_sender: frontend_state_sender,
            data_receiver: None,
            data_sender_prototype: None,
            receiver_thread: None,
            config_errors: Vec::new(),
        }
    }

    /// Returns the IDs of previously initialized hosts whose configuration changed.
    pub fn configure(&mut self, hosts_config: &configuration::Hosts) -> Vec<String> {
        self.stop();
        self.apply_monitors_acknowledged(hosts_config);

        let mut host_states = self.hosts.lock().unwrap();
        let mut reset_hosts = Vec::new();
        let mut previous_states = HashMap::new();

        let new_host_configs = if host_states.hosts.is_empty() {
            // For certificate monitoring.
            let cert_monitor_host = Host::empty(crate::monitor_manager::CERT_MONITOR_HOST_ID, &vec![]);
            let cert_monitor_state = HostState::from_host(cert_monitor_host, HostStatus::Unknown);
            host_states.hosts.insert(cert_monitor_state.host.name.clone(), cert_monitor_state);

            // All hosts.
            hosts_config.hosts.clone()
        }
        else {
            // Reinitialize hosts that had their monitor config changed.
            for (host_id, new_host_settings) in hosts_config.hosts.iter() {
                if let Some(current_host_settings) = self.current_config.lock().unwrap().get(host_id) {
                    if current_host_settings != new_host_settings {
                        // Only flag hosts that were already initialized, so we don't trigger
                        // connections to hosts the user never connected to.
                        if let Some(old_state) = host_states.hosts.remove(host_id) {
                            if old_state.is_initialized {
                                reset_hosts.push(host_id.clone());
                            }
                            previous_states.insert(host_id.clone(), old_state);
                        }
                    }
                }
            }

            // Remove states for hosts that are no longer present.
            host_states.hosts.retain(|host_id, _|
                hosts_config.hosts.contains_key(host_id) || host_id == crate::monitor_manager::CERT_MONITOR_HOST_ID
            );

            hosts_config.hosts.clone().into_iter()
                .filter(|(host_id, _)| !host_states.hosts.contains_key(host_id))
                .collect::<BTreeMap<String, configuration::HostSettings>>()
        };

        // For regular host monitoring.
        for (host_id, new_host_config) in new_host_configs.iter() {
            log::debug!("Configuring host {}", host_id);

            if let Ok(mut host) = Host::new(host_id, &new_host_config.address, &new_host_config.fqdn, &new_host_config.effective.host_settings) {
                if host_states.hosts.contains_key(&host.name) {
                    log::error!("Host '{}' already exists", host.name);
                    continue;
                }

                // True only when SSH username is explicitly "root".
                host.is_root = new_host_config.effective.connectors
                    .get("ssh")
                    .and_then(|config| config.settings.get("username"))
                    .is_some_and(|username| username == "root");

                let mut new_state = HostState::from_host(host.clone(), HostStatus::Unknown);

                if let Some(platform) = hosts_config.predefined_platforms.get(&host.name) {
                    new_state.host.platform = platform.clone();
                }
                // Re-use existing platform info, since it should rarely change.
                else if let Some(old_state) = previous_states.get(&host.name) {
                    new_state.host.platform = old_state.host.platform.clone()
                }
                host_states.hosts.insert(host.name.clone(), new_state.clone());
            }
            else {
                log::error!("Failed to create host {}", host_id);
                continue;
            }
        }

        // Drop monitor data for modules no longer in effective config.
        for (host_id, host_state) in host_states.hosts.iter_mut() {
            let Some(host_config) = hosts_config.hosts.get(host_id) else {
                continue;
            };
            host_state.monitor_data.retain(|monitor_id, _| {
                host_config.effective.monitors.contains_key(monitor_id)
            });
        }

        *self.current_config.lock().unwrap() = hosts_config.hosts.clone();

        let (sender, receiver) = mpsc::channel::<StateUpdateMessage>();
        self.data_sender_prototype = Some(sender);
        self.data_receiver = Some(receiver);

        reset_hosts
    }

    pub fn stop(&mut self) {
        if let Some(thread) = self.receiver_thread.take() {
            self.new_state_update_sender()
                .send(StateUpdateMessage::stop())
                .unwrap_or_else(|error| log::error!("Couldn't send stop command to state manager: {}", error));

            if let Err(error) = thread.join() {
                log::error!("Error in thread: {:?}", error);
            }
        }
    }

    pub fn try_get_host(&self, host_name: &str) -> Option<Host> {
        self.hosts.lock().unwrap().hosts.get(host_name).map(|state| state.host.clone())
    }

    /// Same as `try_get_host`, but usable from other threads.
    pub fn new_host_getter(&self) -> impl Fn(&str) -> Option<Host> + Send + 'static {
        let hosts = self.hosts.clone();
        move |host_name| hosts.lock().unwrap().hosts.get(host_name).map(|state| state.host.clone())
    }

    pub fn new_state_update_sender(&self) -> mpsc::Sender<StateUpdateMessage> {
        self.data_sender_prototype.as_ref().unwrap().clone()
    }

    pub fn add_observer(&mut self, sender: mpsc::Sender<frontend::UIUpdate>) {
        self.frontend_state_sender.lock().unwrap().push(sender);
    }

    /// Replaces configuration errors and sends them to current observers.
    pub fn set_config_errors(&mut self, errors: Vec<(String, LkError)>) {
        self.config_errors = errors;
        // Cloned so the observer lock isn't held while locking host states.
        let observers = self.frontend_state_sender.lock().unwrap().clone();
        for observer in observers.iter() {
            self.send_config_errors(observer);
        }
    }

    /// Sends the latest configuration errors to an observer, e.g. one that was added after configuration.
    pub fn send_config_errors(&self, observer: &mpsc::Sender<frontend::UIUpdate>) {
        let host_states = self.hosts.lock().unwrap();
        for (host_id, error) in self.config_errors.iter() {
            if let Some(host_state) = host_states.hosts.get(host_id) {
                let _ = observer.send(frontend::UIUpdate::Host(frontend::HostDisplayData {
                    host_state: host_state.clone(),
                    new_errors: vec![ErrorMessage::from(error.clone())],
                    ..Default::default()
                }));
            }
        }
    }

    pub fn frontend_update_senders(&self) -> Arc<Mutex<Vec<mpsc::Sender<frontend::UIUpdate>>>> {
        self.frontend_state_sender.clone()
    }

    pub fn start_receiving_updates(&mut self) {
        let thread = Self::_start_receiving_updates(
            self.hosts.clone(),
            self.current_config.clone(),
            self.data_receiver.take().unwrap(),
            self.frontend_state_sender.clone(),
        );

        self.receiver_thread = Some(thread);
    }

    fn get_acknowledged_entries(host_config: &HostSettings, monitor_id: &str) -> HashSet<String> {
        host_config.effective.monitors.get(monitor_id)
            .map(|config| config.acknowledged.iter().cloned().collect())
            .unwrap_or_default()
    }

    fn _start_receiving_updates(
        hosts: Arc<Mutex<HostStateCollection>>,
        current_config: Arc<Mutex<BTreeMap<String, HostSettings>>>,
        receiver: mpsc::Receiver<StateUpdateMessage>,
        observers: Arc<Mutex<Vec<mpsc::Sender<frontend::UIUpdate>>>>) -> thread::JoinHandle<()> {

        thread::spawn(move || {
            log::debug!("Started receiving updates");

            loop {
                let state_update = match receiver.recv() {
                    Ok(data) => data,
                    Err(error) => {
                        log::error!("Stopped receiver thread: {}", error);
                        return;
                    }
                };

                match state_update {
                    StateUpdateMessage::Stop => {
                        log::debug!("Gracefully stopping receiver thread");
                        return;
                    }
                    StateUpdateMessage::FatalError => {
                        let mut observers = observers.lock().unwrap();
                        observers.retain(|observer| {
                            match observer.send(frontend::UIUpdate::FatalError()) {
                                Ok(()) => true,
                                Err(error) => {
                                    log::debug!("Removing closed host observer: {}", error);
                                    false
                                }
                            }
                        });
                    }
                    StateUpdateMessage::Monitor {
                        invocation_id,
                        host_name,
                        display_options,
                        module_spec,
                        data_point,
                        errors,
                    } => {
                        let mut host_states = hosts.lock().unwrap();
                        let Some(host_state) = host_states.hosts.get_mut(&host_name) else {
                            // It's possible that we receive state update from host that was just removed.
                            ::log::debug!("Host {} not found", host_name);
                            continue;
                        };

                        host_state.just_initialized = false;
                        let mut new_monitoring_data: Option<(u64, MonitoringData)> = None;
                        let mut completed_invocation_id: Option<u64> = None;

                        if let Some(mut message_data_point) = data_point {
                            let host_config = current_config.lock().unwrap().get(&host_name).cloned();

                            if let Some(ref host_config) = host_config {
                                if !message_data_point.is_platform_info() {
                                    let acknowledged = Self::get_acknowledged_entries(host_config, &module_spec.id);
                                    if !acknowledged.is_empty() {
                                        message_data_point.apply_acknowledged_entries(&acknowledged);
                                    }
                                }
                            }

                            // Specially structured data point for passing platform info here.
                            if message_data_point.is_platform_info() {
                                host_state.monitor_invocations.remove(&invocation_id);
                                if invocation_id != 0 {
                                    completed_invocation_id = Some(invocation_id);
                                }

                                if let Ok((platform, ip_address)) = Self::read_platform_info(&message_data_point) {
                                    host_state.host.platform = platform;
                                    host_state.host.ip_address = ip_address;
                                    log::debug!("[{}] Platform info updated", host_state.host.name);

                                    // TODO: handle multiple platform info's.
                                    host_state.just_initialized = true;
                                    host_state.is_initialized = true;
                                }
                                else {
                                    log::error!("[{}] Invalid platform info received", host_state.host.name);
                                }
                            }
                            else {
                                // Initial NoData point will have invocation ID 0.
                                if invocation_id == 0 {
                                    if !host_state.monitor_data.contains_key(&module_spec.id) {
                                        let mut new_data = MonitoringData::new(
                                            module_spec.id.clone(),
                                            display_options,
                                        );
                                        new_data.values.push_back(message_data_point.clone());
                                        host_state.monitor_data.insert(module_spec.id.clone(), new_data);
                                    }
                                }
                                else if message_data_point.criticality == Criticality::NoData {
                                    host_state.monitor_invocations
                                        .entry(invocation_id)
                                        .or_insert(InvocationDetails::new(
                                            invocation_id,
                                            display_options.category,
                                        ));
                                }
                                else {
                                    // Same as GUI: real datapoint clears the pending invocation.
                                    host_state.monitor_invocations.remove(&invocation_id);
                                    completed_invocation_id = Some(invocation_id);

                                    // Monitoring data for platform info providers / internal modules won't exist
                                    // in `monitor_data`.
                                    if let Some(monitoring_data) = host_state.monitor_data.get_mut(&module_spec.id) {
                                        monitoring_data.values.push_back(message_data_point.clone());

                                        if monitoring_data.values.len() > DATA_POINT_BUFFER_SIZE {
                                            monitoring_data.values.pop_front();
                                        }

                                        // Also add to a list of new data points.
                                        let new = MonitoringData {
                                            monitor_id: monitoring_data.monitor_id.clone(),
                                            values: VecDeque::from([message_data_point.clone()]),
                                            display_options: monitoring_data.display_options.clone(),
                                            is_critical: monitoring_data.is_critical,
                                        };
                                        new_monitoring_data = Some((invocation_id, new));
                                    }
                                }
                            }
                        }
                        else {
                            // Error-only update; still need to remove invocation data.
                            host_state.monitor_invocations.remove(&invocation_id);
                            if invocation_id != 0 {
                                completed_invocation_id = Some(invocation_id);
                            }
                        }

                        host_state.update_status();
                        Self::notify_host_observers(
                            &observers,
                            host_state,
                            invocation_id,
                            new_monitoring_data,
                            None,
                            completed_invocation_id,
                            errors,
                        );
                    }
                    StateUpdateMessage::Command {
                        invocation_id,
                        host_name,
                        display_options,
                        module_spec: _,
                        command_result,
                        errors,
                    } => {
                        let mut host_states = hosts.lock().unwrap();
                        let Some(host_state) = host_states.hosts.get_mut(&host_name) else {
                            // It's possible that we receive state update from host that was just removed.
                            ::log::debug!("Host {} not found", host_name);
                            continue;
                        };

                        host_state.just_initialized = false;
                        let mut new_command_results: Option<(u64, CommandResult)> = None;
                        let mut completed_invocation_id: Option<u64> = None;

                        if let Some(command_result) = command_result {
                            if command_result.criticality == Criticality::NoData {
                                host_state.command_invocations
                                    .entry(invocation_id)
                                    .or_insert(InvocationDetails::new(
                                        invocation_id,
                                        display_options.category,
                                    ));
                            }
                            else {
                                // Same as GUI: partial progress keeps the job open; >= 100 finishes it.
                                if command_result.progress < 100 {
                                    host_state.command_invocations
                                        .entry(invocation_id)
                                        .and_modify(|invocation| invocation.progress = command_result.progress);
                                }
                                else {
                                    host_state.command_invocations.remove(&invocation_id);
                                    if invocation_id != 0 {
                                        completed_invocation_id = Some(invocation_id);
                                    }
                                }
                                new_command_results = Some((invocation_id, command_result));
                            }
                        }
                        else {
                            // Error-only update; still need to remove invocation data.
                            host_state.command_invocations.remove(&invocation_id);
                            if invocation_id != 0 {
                                completed_invocation_id = Some(invocation_id);
                            }
                        }

                        host_state.update_status();
                        Self::notify_host_observers(
                            &observers,
                            host_state,
                            invocation_id,
                            None,
                            new_command_results,
                            completed_invocation_id,
                            errors,
                        );
                    }
                }
            }
        })
    }

    fn notify_host_observers(
        observers: &Arc<Mutex<Vec<mpsc::Sender<frontend::UIUpdate>>>>,
        host_state: &HostState,
        invocation_id: u64,
        new_monitoring_data: Option<(u64, MonitoringData)>,
        new_command_result: Option<(u64, CommandResult)>,
        completed_invocation_id: Option<u64>,
        errors: Vec<LkError>,
    ) {
        let (confirmation_requests, unhandled_errors): (Vec<_>, Vec<_>) = errors.into_iter()
            .partition(|error| matches!(
                error.kind,
                crate::error::ErrorKind::HostKeyNotVerified | crate::error::ErrorKind::RemoteFileChanged
            ));

        let confirmation_requests: Vec<_> = confirmation_requests.into_iter()
            .map(|error| ConfirmationRequest {
                kind: error.kind.to_string(),
                invocation_id,
                source_id: error.source_id,
                message: error.message,
                parameter: error.parameter.unwrap_or_default(),
            }).collect();

        let new_errors: Vec<_> = unhandled_errors.into_iter().map(ErrorMessage::from).collect();
        let host_id = host_state.host.name.clone();
        let event_update = completed_invocation_id.filter(|id| *id != 0).map(|invocation_id| {
            let event = match (
                new_monitoring_data.as_ref().filter(|(id, _)| *id == invocation_id),
                new_command_result.as_ref().filter(|(id, result)| *id == invocation_id && result.progress >= 100),
            ) {
                (Some((_, data)), _) => frontend::InvocationEvent::Monitor {
                    invocation_id,
                    host_id: host_id.clone(),
                    data: data.clone(),
                },
                (None, Some((_, result))) => frontend::InvocationEvent::Command {
                    invocation_id,
                    host_id: host_id.clone(),
                    result: result.clone(),
                },
                (None, None) => frontend::InvocationEvent::Finished {
                    invocation_id,
                    host_id: host_id.clone(),
                    errors: new_errors.clone(),
                },
            };
            frontend::UIUpdate::InvocationEvent(event)
        });

        let host_update = frontend::UIUpdate::Host(frontend::HostDisplayData {
            host_state: host_state.clone(),
            new_monitoring_data,
            new_command_result,
            new_errors,
            confirmation_requests,
        });
        let mut observers = observers.lock().unwrap();
        let last_index = observers.len().saturating_sub(1);
        let mut host_update = Some(host_update);
        let mut index = 0;
        observers.retain(|observer| {
            let update = if index == last_index { host_update.take() } else { host_update.clone() };
            index += 1;
            let host_ok = match observer.send(update.unwrap()) {
                Ok(()) => true,
                Err(error) => {
                    log::debug!("Removing closed host observer: {}", error);
                    false
                }
            };
            if !host_ok {
                return false;
            }
            if let Some(event) = &event_update {
                match observer.send(event.clone()) {
                    Ok(()) => true,
                    Err(error) => {
                        log::debug!("Removing closed host observer: {}", error);
                        false
                    }
                }
            }
            else {
                true
            }
        });
    }

    /// For hosts that only changed alert acks, updates live monitor data in place (no host reset)
    /// and refreshes current_config so a following configure() treats them as unchanged.
    /// Returns true if every host change was alert-ack-only (configure() isn't needed).
    pub fn apply_monitors_acknowledged(&self, hosts_config: &configuration::Hosts) -> bool {
        let without_alert_acks = |settings: &HostSettings| {
            let mut settings = settings.clone();
            settings.overrides.monitors.values_mut().for_each(|monitor| monitor.acknowledged.clear());
            settings.overrides.monitors.retain(|_, monitor| !monitor.is_empty_override());
            settings.effective.monitors.values_mut().for_each(|monitor| monitor.acknowledged.clear());
            settings
        };

        let current_config = self.current_config.lock().unwrap().clone();
        let mut only_alert_acks = current_config.len() == hosts_config.hosts.len();
        for (host_id, new_settings) in hosts_config.hosts.iter() {
            let Some(current_settings) = current_config.get(host_id) else {
                only_alert_acks = false;
                continue;
            };
            if current_settings == new_settings {
                continue;
            }
            if without_alert_acks(current_settings) != without_alert_acks(new_settings) {
                only_alert_acks = false;
                continue;
            }
            for (monitor_id, monitor) in new_settings.effective.monitors.iter() {
                let current_alert_acks = current_settings.effective.monitors.get(monitor_id).map(|current| &current.acknowledged);
                if current_alert_acks != Some(&monitor.acknowledged) {
                    self.apply_monitor_acknowledged(host_id, monitor_id, new_settings.clone());
                }
            }
            self.current_config.lock().unwrap().insert(host_id.clone(), new_settings.clone());
        }
        only_alert_acks
    }

    pub fn apply_monitor_acknowledged(&self, host_id: &str, monitor_id: &str, host_settings: HostSettings) {
        let acknowledged = Self::get_acknowledged_entries(&host_settings, monitor_id);

        let mut hosts = self.hosts.lock().unwrap();
        {
            let mut config = self.current_config.lock().unwrap();
            config.insert(host_id.to_string(), host_settings);
        }

        let Some(host_state) = hosts.hosts.get_mut(host_id) else {
            return;
        };

        let mut new_monitoring_data = None;
        if let Some(monitoring_data) = host_state.monitor_data.get_mut(monitor_id) {
            for point in monitoring_data.values.iter_mut() {
                point.apply_acknowledged_entries(&acknowledged);
            }

            let updated = MonitoringData {
                monitor_id: monitoring_data.monitor_id.clone(),
                values: monitoring_data.values.back().cloned().into_iter().collect(),
                display_options: monitoring_data.display_options.clone(),
                is_critical: monitoring_data.is_critical,
            };
            new_monitoring_data = Some((0, updated));
        }

        host_state.update_status();

        let update = frontend::UIUpdate::Host(frontend::HostDisplayData {
            host_state: host_state.clone(),
            new_monitoring_data,
            ..Default::default()
        });
        let mut observers = self.frontend_state_sender.lock().unwrap();
        let last_index = observers.len().saturating_sub(1);
        let mut update = Some(update);
        let mut index = 0;
        observers.retain(|observer| {
            let observer_update = if index == last_index { update.take() } else { update.clone() };
            index += 1;
            match observer.send(observer_update.unwrap()) {
                Ok(()) => true,
                Err(error) => {
                    log::debug!("Removing closed host observer: {}", error);
                    false
                }
            }
        });
    }

    pub fn get_display_data(&self) -> frontend::DisplayData {
        let mut display_data = frontend::DisplayData::new();

        let hosts = self.hosts.lock().unwrap();
        for (_, host_state) in hosts.hosts.iter() {
            for (monitor_id, monitor_data) in host_state.monitor_data.iter() {
                if !display_data.all_monitor_names.contains(monitor_id) {
                    display_data.all_monitor_names.push(monitor_id.clone());

                    let header = match monitor_data.display_options.unit.is_empty() {
                        true => monitor_data.display_options.display_text.to_string(),
                        false => format!("{} ({})", monitor_data.display_options.display_text, monitor_data.display_options.unit),
                    };
                    display_data.table_headers.push(header);
                }
            }
        }

        for (host_name, state) in hosts.hosts.iter() {
            display_data.hosts.insert(host_name.clone(), frontend::HostDisplayData {
                host_state: state.clone(),
                ..Default::default()
            });
        }

        display_data.table_headers = vec![String::from("Status"), String::from("Name"), String::from("FQDN"), String::from("IP address")];
        display_data
    }

    pub(crate) fn read_platform_info(data_point: &DataPoint) -> Result<(platform_info::PlatformInfo, std::net::IpAddr), String> {
        let mut ip_address = std::net::IpAddr::V4(std::net::Ipv4Addr::new(0, 0, 0, 0));
        let mut platform = platform_info::PlatformInfo::default();
        for data in data_point.multivalue.iter() {
            match data.label.as_str() {
                "os" => {
                    platform.os = platform_info::OperatingSystem::from_str(data.value.as_str()).map_err(|error| error.to_string())?
                },
                "os_version" => {
                    platform.os_version = VersionNumber::from_string(&data.value)
                },
                "os_flavor" => {
                    platform.os_flavor = platform_info::Flavor::from_str(data.value.as_str()).map_err(|error| error.to_string())?
                },
                "architecture" => {
                    platform.architecture = platform_info::Architecture::from(&data.value)
                },
                "os_variant_id" => {
                    platform.os_variant_id = data.value.clone();
                },
                "ip_address" => {
                    ip_address = std::net::IpAddr::from_str(data.value.as_str()).map_err(|error| error.to_string())?
                },
                _ => return Err(String::from("Invalid platform info data"))
            }
        }

        Ok((platform, ip_address))
    }
}

impl Default for HostManager {
    fn default() -> Self {
        HostManager::new()
    }
}

pub enum StateUpdateMessage {
    /// Stops the receiver thread.
    Stop,
    /// Fatal error has happened and app needs to be reloaded.
    FatalError,
    Monitor {
        /// Unique invocation ID. Used as an identifier for asynchronously executed requests and received results.
        invocation_id: u64,
        host_name: String,
        display_options: frontend::DisplayOptions,
        module_spec: ModuleSpecification,
        data_point: Option<DataPoint>,
        errors: Vec<LkError>,
    },
    Command {
        /// Unique invocation ID. Used as an identifier for asynchronously executed requests and received results.
        invocation_id: u64,
        host_name: String,
        display_options: frontend::DisplayOptions,
        module_spec: ModuleSpecification,
        command_result: Option<CommandResult>,
        errors: Vec<LkError>,
    },
}

impl StateUpdateMessage {
    pub fn stop() -> Self {
        StateUpdateMessage::Stop
    }

    pub fn fatal_error() -> Self {
        StateUpdateMessage::FatalError
    }
}


struct HostStateCollection {
    hosts: HashMap<String, HostState>,
}

impl HostStateCollection {
    fn new() -> Self {
        HostStateCollection {
            hosts: HashMap::new(),
        }
    }
}


#[derive(Clone, Serialize, Deserialize)]
pub struct HostState {
    pub host: Host,
    pub status: HostStatus,
    /// Host has received a real-time update for platform info.
    pub just_initialized: bool,
    pub is_initialized: bool,
    /// Monitor ID as key.
    pub monitor_data: HashMap<String, MonitoringData>,
    /// Invocations in progress. Keeps track of monitor progress. Empty when all is done.
    pub monitor_invocations: HashMap<u64, InvocationDetails>,
    /// Invocations in progress. Keeps track of command progress. Empty when all is done.
    pub command_invocations: HashMap<u64, InvocationDetails>,
}

impl HostState {
    fn from_host(host: Host, status: HostStatus) -> Self {
        HostState {
            host: host,
            status: status,
            just_initialized: false,
            is_initialized: false,
            monitor_data: HashMap::new(),
            monitor_invocations: HashMap::new(),
            command_invocations: HashMap::new(),
        }
    }

    fn update_status(&mut self) {
        // There should always be some monitoring data available at this point.
        let critical_monitor = self.monitor_data.iter()
            .find(|(_, data)| data.is_critical && data.values.back().unwrap().criticality == Criticality::Critical);

        if let Some((name, _)) = critical_monitor {
            log::debug!("Host is now down since monitor \"{}\" is at critical level", name);
        }

        self.status = if critical_monitor.is_some() {
            HostStatus::Down
        }
        else if self.is_initialized {
            HostStatus::Up
        }
        else if !self.monitor_invocations.is_empty() {
            HostStatus::Pending
        }
        else {
            HostStatus::Unknown
        };
    }
}


#[derive(Clone, Serialize, Deserialize)]
pub struct InvocationDetails {
    pub invocation_id: u64,
    pub time: chrono::DateTime<chrono::Utc>,
    pub category: String,
    pub progress: u8,
}

impl InvocationDetails {
    pub fn new(invocation_id: u64, category: String) -> Self {
        InvocationDetails {
            invocation_id: invocation_id,
            time: chrono::Utc::now(),
            category: category,
            progress: 0,
        }
    }
}