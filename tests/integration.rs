/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

mod common;
mod monitors;
mod commands;
mod other;

mod config;

mod remote_core;

pub use common::*;
use lightkeeper::enums::Criticality;
use lightkeeper::frontend::HostDisplayData;
use lightkeeper::frontend::UIUpdate;
use lightkeeper::module::monitoring::*;
use lightkeeper::module::command::*;
use lightkeeper::module::platform_info::*;
use lightkeeper::module::*;

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::AtomicU64;
use std::sync::Arc;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;


use lightkeeper::*;
use lightkeeper::HostSetting;

// Import internal types for testing (modules are public in test mode)
use lightkeeper::host_manager::HostManager;
use lightkeeper::connection_manager::ConnectionManager;
use lightkeeper::monitor_manager::MonitorManager;
use lightkeeper::command_handler::CommandHandler;

const TEST_HOST_ID: &str = "test-host";

// Test harness for monitoring module tests
struct MonitorTestHarness {
    host_manager: Rc<RefCell<HostManager>>,
    connection_manager: ConnectionManager,
    monitor_manager: MonitorManager,
    command_handler: Option<CommandHandler>,
    ui_update_receiver: mpsc::Receiver<frontend::UIUpdate>,
    first_ui_update: RefCell<bool>,
}

impl MonitorTestHarness {
    fn new(hosts_config: configuration::Hosts, module_factory: ModuleFactory) -> MonitorTestHarness {
        let _ = env_logger::Builder::from_default_env()
            .is_test(true)
            .try_init();

        let module_factory = Arc::<ModuleFactory>::new(module_factory);

        let host_manager = Rc::new(RefCell::new(HostManager::new()));
        host_manager.borrow_mut().configure(&hosts_config);

        let mut connection_manager = ConnectionManager::new(module_factory.clone());
        connection_manager.configure(&hosts_config, &Default::default());

        let invocation_id_counter = Arc::new(AtomicU64::new(0));
        let mut monitor_manager = MonitorManager::new(
            host_manager.clone(),
            module_factory.clone(),
            invocation_id_counter.clone(),
        );
        monitor_manager.configure(
            &hosts_config,
            connection_manager.new_request_sender(),
            host_manager.borrow().new_state_update_sender()
        );

        let (sender, ui_update_receiver) = mpsc::channel();
        host_manager.borrow_mut().add_observer(sender);

        // Start backend threads.
        host_manager.borrow_mut().start_receiving_updates();
        connection_manager.start_processing_requests();
        monitor_manager.start_processing_responses();

        // TODO: Needs a proper fix for a race.
        // Wait a small amount as a workaround so initial data points have time to get sent to host manager.
        // Otherwise, initial status summary icons are randomly not shown.
        std::thread::sleep(std::time::Duration::from_millis(100));

        MonitorTestHarness {
            host_manager,
            connection_manager,
            monitor_manager,
            command_handler: None,
            ui_update_receiver,
            first_ui_update: RefCell::new(true),
        }
    }

    fn new_with_command_handler(
        hosts_config: configuration::Hosts,
        module_factory: ModuleFactory,
    ) -> MonitorTestHarness {
        let _ = env_logger::Builder::from_default_env()
            .is_test(true)
            .try_init();

        let module_factory = Arc::new(module_factory);

        let host_manager = Rc::new(RefCell::new(HostManager::new()));
        host_manager.borrow_mut().configure(&hosts_config);

        let mut connection_manager = ConnectionManager::new(module_factory.clone());
        connection_manager.configure(&hosts_config, &Default::default());

        let invocation_id_counter = Arc::new(AtomicU64::new(0));
        let mut monitor_manager = MonitorManager::new(
            host_manager.clone(),
            module_factory.clone(),
            invocation_id_counter.clone(),
        );
        monitor_manager.configure(
            &hosts_config,
            connection_manager.new_request_sender(),
            host_manager.borrow().new_state_update_sender(),
        );

        let mut command_handler = CommandHandler::new(
            host_manager.clone(),
            module_factory,
            invocation_id_counter,
        );
        command_handler.configure(
            &hosts_config,
            &configuration::Preferences::default(),
            connection_manager.new_request_sender(),
            host_manager.borrow().new_state_update_sender(),
        );

        let (sender, ui_update_receiver) = mpsc::channel();
        host_manager.borrow_mut().add_observer(sender);

        host_manager.borrow_mut().start_receiving_updates();
        connection_manager.start_processing_requests();
        monitor_manager.start_processing_responses();
        command_handler.start_processing_responses();

        std::thread::sleep(Duration::from_millis(100));

        MonitorTestHarness {
            host_manager,
            connection_manager,
            monitor_manager,
            command_handler: Some(command_handler),
            ui_update_receiver,
            first_ui_update: RefCell::new(true),
        }
    }

    fn new_monitor_tester(
        platform_info: PlatformInfo,
        connector_module: (Metadata, fn(&HashMap<String, String>) -> connection::Connector),
        monitor_module: (Metadata, fn(&HashMap<String, String>) -> monitoring::Monitor),
    ) -> MonitorTestHarness {

        // Test host
        let mut host_settings = configuration::HostSettings::default();
        host_settings.address = "127.0.0.1".to_string();
        host_settings.effective.host_settings = vec![HostSetting::UseSudo];

        host_settings.effective.monitors.insert(
            monitor_module.0.module_spec.id.clone(),
            configuration::MonitorConfig {
                version: "0.0.1".to_string(),
                ..Default::default()
            }
        );
        
        host_settings.effective.connectors.insert(
            connector_module.0.module_spec.id.clone(),
            configuration::ConnectorConfig::default()
        );
        
        let hosts_config = configuration::Hosts {
            hosts: BTreeMap::from([(TEST_HOST_ID.to_string(), host_settings)]),
            predefined_platforms: BTreeMap::from([(TEST_HOST_ID.to_string(), platform_info)]),
            ..Default::default()
        };

        let module_factory = ModuleFactory::new_with(vec![ connector_module ], vec![ monitor_module ], vec![]);
        MonitorTestHarness::new(hosts_config, module_factory)
    }

    fn new_monitor_testers(
        platform_info: PlatformInfo,
        connector_module: (Metadata, fn(&HashMap<String, String>) -> connection::Connector),
        monitor_modules: Vec<(Metadata, fn(&HashMap<String, String>) -> monitoring::Monitor)>,
    ) -> MonitorTestHarness {

        // Test host
        let mut host_settings = configuration::HostSettings::default();
        host_settings.address = "127.0.0.1".to_string();
        host_settings.effective.host_settings = vec![HostSetting::UseSudo];

        for monitor_module in &monitor_modules {
            host_settings.effective.monitors.insert(
                monitor_module.0.module_spec.id.clone(),
                configuration::MonitorConfig {
                    version: "0.0.1".to_string(),
                    ..Default::default()
                }
            );
        }
        
        host_settings.effective.connectors.insert(
            connector_module.0.module_spec.id.clone(),
            configuration::ConnectorConfig::default()
        );
        
        let hosts_config = configuration::Hosts {
            hosts: BTreeMap::from([(TEST_HOST_ID.to_string(), host_settings)]),
            predefined_platforms: BTreeMap::from([(TEST_HOST_ID.to_string(), platform_info)]),
            ..Default::default()
        };

        let module_factory = ModuleFactory::new_with(vec![ connector_module ], monitor_modules, vec![]);
        MonitorTestHarness::new(hosts_config, module_factory)
    }

    fn refresh_monitors(&mut self) {
        for category in self.monitor_manager.get_all_host_categories(TEST_HOST_ID) {
            let _invocation_ids = self.monitor_manager.refresh_monitors_of_category(TEST_HOST_ID, &category);
        }

        self.wait_for_completion();
    }

    fn refresh_cert_monitors(&mut self) {
        let _invocation_ids = self.monitor_manager.refresh_certificate_monitors();
        self.wait_for_completion();
    }

    fn wait_for_completion(&self) {
        std::thread::sleep(std::time::Duration::from_millis(500));
    }

    fn verify_monitor_data<F>(&self, monitor_id: &str, verify_fn: F)
    where
        F: FnOnce(&HostDisplayData),
    {
        let display_data = self.host_manager.borrow().get_display_data();

        let maybe_host_display_data = display_data.hosts.get(TEST_HOST_ID);
        assert!(maybe_host_display_data.is_some(), "Host should exist in display data");
        let host_display_data = maybe_host_display_data.unwrap();
        
        assert!(
            host_display_data.host_state.monitor_data.contains_key(monitor_id),
            "{} monitor data should be in host state",
            monitor_id
        );
        
        let monitor_data = host_display_data.host_state.monitor_data.get(monitor_id).unwrap();
        assert!(
            !monitor_data.values.is_empty(),
            "{} monitor should have at least one data point",
            monitor_id
        );
        
        verify_fn(&host_display_data);
    }

    fn verify_next_datapoint<F>(&self, monitor_id: &str, verify_fn: F)
    where
        F: FnOnce(Option<&DataPoint>),
    {
        if *self.first_ui_update.borrow() {
            loop {
                let update = self.ui_update_receiver.recv_timeout(Duration::from_secs(1));
                assert!(update.is_ok());
                match update.unwrap() {
                    UIUpdate::Host(display_data) => {
                        // First UI update should be empty.
                        assert!(display_data.new_command_result.is_none());
                        assert!(display_data.host_state.command_invocations.is_empty());
                        self.first_ui_update.replace(false);
                        break;
                    },
                    UIUpdate::InvocationEvent(_) => continue,
                    _ => unreachable!(),
                }
            }
        }

        loop {
            let update = self.ui_update_receiver.recv_timeout(Duration::from_secs(1));
            match update {
                Ok(UIUpdate::Host(display_data)) => {
                    let monitor_data = display_data.host_state.monitor_data.get(monitor_id);
                    assert!(monitor_data.is_some(), "Monitor data should exist for {}", monitor_id);
                    let monitor_data = monitor_data.unwrap();
                    let data_point = monitor_data.values.back().unwrap();

                    // Monitors also have initial NoData datapoint which can be ignored.
                    if monitor_data.values.len() == 1 && data_point.criticality == Criticality::NoData {
                        continue;
                    }
                    else {
                        verify_fn(Some(data_point));
                        break;
                    }

                },
                Ok(UIUpdate::InvocationEvent(_)) => continue,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    verify_fn(None);
                    break;
                },
                _ => unreachable!(),
            }
        }
    }
}

impl Drop for MonitorTestHarness {
    fn drop(&mut self) {
        if let Some(ref mut command_handler) = self.command_handler {
            command_handler.stop();
        }
        self.monitor_manager.stop();
        self.connection_manager.stop();
        self.host_manager.borrow_mut().stop();
    }
}


struct CommandTestHarness {
    host_manager: Rc<RefCell<HostManager>>,
    command_manager: CommandHandler,
    ui_update_receiver: mpsc::Receiver<frontend::UIUpdate>,
    first_ui_update: RefCell<bool>,
}

impl CommandTestHarness {
    // Similar implementation as MonitorTestHarness but for commands

    fn new(
        hosts_config: configuration::Hosts,
        module_factory: ModuleFactory
    ) -> CommandTestHarness {
        let _ = env_logger::Builder::from_default_env()
            .is_test(true)
            .try_init();

        let module_factory = Arc::<ModuleFactory>::new(module_factory);

        let host_manager = Rc::new(RefCell::new(HostManager::new()));
        host_manager.borrow_mut().configure(&hosts_config);

        let mut connection_manager = ConnectionManager::new(module_factory.clone());
        connection_manager.configure(&hosts_config, &Default::default());

        let invocation_id_counter = Arc::new(AtomicU64::new(0));
        let mut command_handler = CommandHandler::new(
            host_manager.clone(),
            module_factory.clone(),
            invocation_id_counter,
        );
        command_handler.configure(
            &hosts_config,
            &configuration::Preferences::default(),
            connection_manager.new_request_sender(),
            host_manager.borrow().new_state_update_sender()
        );

        let (sender, ui_update_receiver) = mpsc::channel();
        host_manager.borrow_mut().add_observer(sender);

        // Start backend threads.
        host_manager.borrow_mut().start_receiving_updates();
        connection_manager.start_processing_requests();
        command_handler.start_processing_responses();

        CommandTestHarness {
            host_manager,
            command_manager: command_handler,
            ui_update_receiver,
            first_ui_update: RefCell::new(true),
        }
    }

    fn new_command_tester(
        platform_info: PlatformInfo,
        connector_module: (Metadata, fn(&HashMap<String, String>) -> connection::Connector),
        command_module: (Metadata, fn(&HashMap<String, String>) -> Command),
    ) -> CommandTestHarness {

        // Test host
        let mut host_settings = configuration::HostSettings::default();
        host_settings.address = "127.0.0.1".to_string();
        host_settings.effective.host_settings = vec![HostSetting::UseSudo];

        host_settings.effective.commands.insert(
            command_module.0.module_spec.id.clone(),
            configuration::CommandConfig {
                version: "0.0.1".to_string(),
                ..Default::default()
            }
        );

        host_settings.effective.connectors.insert(
            connector_module.0.module_spec.id.clone(),
            configuration::ConnectorConfig::default()
        );
        
        let hosts_config = configuration::Hosts {
            hosts: BTreeMap::from([(TEST_HOST_ID.to_string(), host_settings)]),
            predefined_platforms: BTreeMap::from([(TEST_HOST_ID.to_string(), platform_info)]),
            ..Default::default()
        };

        let module_factory = ModuleFactory::new_with(vec![ connector_module ], vec![], vec![ command_module ]);
        CommandTestHarness::new(hosts_config, module_factory)
    }

    fn execute_command(&mut self, command_id: &str, parameters: Vec<String>) {
        let _invocation_id = self
            .command_manager
            .execute(&TEST_HOST_ID, &command_id, &parameters)
            .expect("execute");

        self.wait_for_completion();
    }

    fn wait_for_completion(&self) {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }

    fn verify_command_result<F>(&self, command_id: &str, verify_fn: F)
    where
        F: FnOnce(&CommandResult),
    {
        let result = self.recv_command_result_until(command_id, |result| result.progress == 100);
        verify_fn(&result);
    }

    fn verify_next_ui_update<F>(&self, verify_fn: F)
    where
        F: FnOnce(&HostDisplayData),
    {
        if *self.first_ui_update.borrow() {
            loop {
                let update = self.ui_update_receiver.recv_timeout(Duration::from_secs(1));
                assert!(update.is_ok());
                match update.unwrap() {
                    UIUpdate::Host(display_data) => {
                        // Pending command/monitor registration has no result payload yet.
                        assert!(display_data.new_command_result.is_none());
                        self.first_ui_update.replace(false);
                        break;
                    },
                    UIUpdate::InvocationEvent(_) => continue,
                    _ => unreachable!(),
                }
            }
        }

        loop {
            let update = self.ui_update_receiver.recv_timeout(Duration::from_secs(1));
            assert!(update.is_ok());
            match update.unwrap() {
                UIUpdate::Host(display_data) => {
                    verify_fn(&display_data);
                    break;
                },
                UIUpdate::InvocationEvent(_) => continue,
                _ => unreachable!(),
            }
        }
    }

    fn verify_next_command_result<F>(&self, command_id: &str, verify_fn: F)
    where
        F: FnOnce(&CommandResult),
    {
        self.verify_next_ui_update(|display_data| {
            let command_result = Self::expect_new_command_result(display_data, command_id);
            verify_fn(command_result);
        });
    }

    fn expect_new_command_result<'a>(display_data: &'a HostDisplayData, command_id: &str) -> &'a CommandResult {
        let (_, command_result) = display_data.new_command_result.as_ref()
            .unwrap_or_else(|| panic!("Command result should exist for {}", command_id));
        assert_eq!(
            command_result.command_id, command_id,
            "Unexpected command_id in new_command_result"
        );
        command_result
    }

    /// Receives host UI updates until `pred` matches a `new_command_result` for `command_id`.
    fn recv_command_result_until<P>(&self, command_id: &str, mut pred: P) -> CommandResult
    where
        P: FnMut(&CommandResult) -> bool,
    {
        loop {
            if *self.first_ui_update.borrow() {
                loop {
                    let update = self.ui_update_receiver.recv_timeout(Duration::from_secs(1));
                    assert!(update.is_ok());
                    match update.unwrap() {
                        UIUpdate::Host(display_data) => {
                            assert!(display_data.new_command_result.is_none());
                            self.first_ui_update.replace(false);
                            break;
                        },
                        UIUpdate::InvocationEvent(_) => continue,
                        _ => unreachable!(),
                    }
                }
            }

            let update = self.ui_update_receiver.recv_timeout(Duration::from_secs(5));
            assert!(update.is_ok(), "Timed out waiting for command result {}", command_id);
            match update.unwrap() {
                UIUpdate::Host(display_data) => {
                    if let Some((_, command_result)) = display_data.new_command_result.as_ref() {
                        if command_result.command_id == command_id && pred(command_result) {
                            return command_result.clone();
                        }
                    }
                },
                UIUpdate::InvocationEvent(_) => {},
                _ => {},
            }
        }
    }

    fn verify_next_error<F>(&self, command_id: &str, verify_fn: F)
    where
        F: FnOnce(&crate::utils::ErrorMessage),
    {
        self.verify_next_ui_update(|display_data| {
            // When process_response returns Err(), no command_result is created, but errors are sent
            assert!(
                !display_data.new_errors.is_empty(),
                "Expected error for command {} but none found",
                command_id
            );
            
            // Find error for this command
            let error = display_data.new_errors.iter()
                .find(|e| e.message.contains(command_id) || display_data.new_errors.len() == 1)
                .expect(&format!("Expected error for command {}", command_id));
            
            verify_fn(error);
        });
    }
}
