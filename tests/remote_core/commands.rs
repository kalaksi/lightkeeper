/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::{BTreeMap, HashMap};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::ops::{Deref, DerefMut};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use lightkeeper::backend::{
    CommandBackend, ConfigBackend, LocalBackendApi, RemoteCommandBackend, RemoteConfigBackend, RemoteCoreClient,
};
use lightkeeper::configuration::{self, get_default_main_config, Configuration, Groups};
use lightkeeper::enums::Criticality;
use lightkeeper::frontend::{HostDisplayData, UIUpdate};
use lightkeeper::module::command::internal::custom_command::CustomCommand;
use lightkeeper::module::command::internal::filebrowser::edit::FileBrowserEdit;
use lightkeeper::module::command::systemd;
use lightkeeper::module::command::CommandModule;
use lightkeeper::module::connection::Connector;
use lightkeeper::module::monitoring::os::Os;
use lightkeeper::module::monitoring::systemd::service::Service;
use lightkeeper::module::monitoring::MonitoringModule;
use lightkeeper::module::platform_info::{Flavor, PlatformInfo};
use lightkeeper::module::MetadataSupport;
use lightkeeper::remote_core::runtime::CoreRuntime;
use lightkeeper::remote_core::server::run_remote_client_session;
use lightkeeper::remote_core::session_registry::ClientSlots;
use lightkeeper::HostSetting;
use lightkeeper::ModuleFactory;

use crate::MemorySecretStore;

use crate::{StubSsh2, StubTcp};

const TEST_HOST: &str = "test-host";

fn init_log() {
    let _ = env_logger::Builder::from_default_env().is_test(true).try_init();
}

pub(crate) fn stub_ssh_factory() -> ModuleFactory {
    const STUB_SSH_FALLBACK: &str = "stub-line-from-fake-ssh-connector-output\n";
    const OS_RELEASE: &str = "ID=debian\nVERSION_ID=\"12.0\"\nPRETTY_NAME=\"Debian GNU/Linux 12 (bookworm)\"\n";
    const BUSCTL_LIST_UNITS: &str = concat!(
        r#"'busctl' '--no-pager' '--json=short' 'call' 'org.freedesktop.systemd1' "#,
        r#"'/org/freedesktop/systemd1' 'org.freedesktop.systemd1.Manager' 'ListUnits'"#
    );
    const BUSCTL_JSON: &str = r#"{
  "type": "a(ssssssouso)",
  "data": [
    [
      ["ssh.service", "OpenSSH server", "loaded", "active", "running", "", "/org/freedesktop/systemd1/unit/ssh_2eservice", 0, "", "/"],
      ["test-service.service", "test", "loaded", "active", "running", "", "/org/freedesktop/systemd1/unit/test_2eservice", 0, "", "/"]
    ]
  ]
}"#;

    let new_stub_ssh = move |_settings: &HashMap<String, String>| -> Connector {
        let mut ssh = StubSsh2::default();
        ssh.add_response("cat /etc/os-release", OS_RELEASE, 0);
        ssh.add_response("uname -m", "x86_64", 0);
        ssh.add_response(BUSCTL_LIST_UNITS, BUSCTL_JSON, 0);
        ssh.add_response("_", STUB_SSH_FALLBACK, 0);
        Box::new(ssh) as Connector
    };

    ModuleFactory::new_with(
        vec![
            (StubTcp::get_metadata(), |_settings: &HashMap<String, String>| StubTcp::new_any("")),
            (StubSsh2::get_metadata(), new_stub_ssh),
        ],
        vec![
            (Os::get_metadata(), Os::new_monitoring_module),
            (Service::get_metadata(), Service::new_monitoring_module),
        ],
        vec![(
            systemd::service::Start::get_metadata(),
            systemd::service::Start::new_command_module,
        ), (
            FileBrowserEdit::get_metadata(),
            FileBrowserEdit::new_command_module,
        )],
    )
}

pub(crate) fn stub_hosts() -> configuration::Hosts {
    let mut host_settings = configuration::HostSettings::default();
    host_settings.address = "127.0.0.1".to_string();
    // Use `overrides`, not `effective`: `write_hosts_config` clears `effective` before serializing.
    host_settings.overrides.host_settings = vec![HostSetting::UseSudo];
    host_settings.overrides.connectors.insert(
        StubSsh2::get_metadata().module_spec.id.clone(),
        configuration::ConnectorConfig::default(),
    );
    host_settings.overrides.commands.insert(
        systemd::service::Start::get_metadata().module_spec.id.clone(),
        configuration::CommandConfig {
            version: "0.0.1".to_string(),
            ..Default::default()
        },
    );
    host_settings.overrides.commands.insert(
        FileBrowserEdit::get_metadata().module_spec.id.clone(),
        configuration::CommandConfig {
            version: "0.0.1".to_string(),
            settings: BTreeMap::new(),
            ..Default::default()
        },
    );
    host_settings.overrides.monitors.insert(
        Os::get_metadata().module_spec.id.clone(),
        configuration::MonitorConfig {
            version: "0.0.1".to_string(),
            ..Default::default()
        },
    );
    host_settings.overrides.monitors.insert(
        Service::get_metadata().module_spec.id.clone(),
        configuration::MonitorConfig {
            version: "0.0.1".to_string(),
            ..Default::default()
        },
    );
    host_settings.overrides.custom_commands.push(configuration::CustomCommandConfig {
        name: "custom-1".to_string(),
        description: String::new(),
        command: "echo test-service".to_string(),
    });

    configuration::Hosts {
        hosts: BTreeMap::from([(TEST_HOST.to_string(), host_settings)]),
        predefined_platforms: BTreeMap::from([(
            TEST_HOST.to_string(),
            PlatformInfo::linux(Flavor::Debian, "12.0"),
        )]),
        ..Default::default()
    }
}

pub(crate) fn temp_config_dir_for_remote_core() -> (String, configuration::Configuration, configuration::Hosts) {
    let dir = crate::unique_target_dir("remote-core-test");
    let dir_str = dir.to_string_lossy().to_string();
    Configuration::write_initial_config(&dir).unwrap();
    let groups: Groups = serde_yaml::from_str(lightkeeper::configuration::DEFAULT_GROUPS_CONFIG).unwrap();
    let hosts_stub = stub_hosts();
    let main_config = get_default_main_config();
    Configuration::write_main_config(&dir_str, &main_config).unwrap();
    Configuration::write_hosts_config(&dir_str, &hosts_stub).unwrap();
    Configuration::write_groups_config(&dir_str, &groups).unwrap();

    let (main_config, mut hosts, _groups) = Configuration::read(&dir_str).unwrap();
    hosts.predefined_platforms = hosts_stub.predefined_platforms.clone();

    (dir_str, main_config, hosts)
}

/// Stops the remote session if the client body panics, so the server loop can exit.
struct StopRemoteBackend(RemoteCommandBackend);

impl Deref for StopRemoteBackend {
    type Target = RemoteCommandBackend;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for StopRemoteBackend {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Drop for StopRemoteBackend {
    fn drop(&mut self) {
        self.0.stop();
    }
}

fn with_remote_core_session(
    client_body: impl FnOnce(StopRemoteBackend, RemoteConfigBackend, mpsc::Receiver<UIUpdate>) + Send + 'static,
) {
    let _xdg_cache = crate::redirect_xdg_cache_home();
    let _xdg_config = crate::redirect_xdg_config_home();
    let (config_dir, main_config, hosts) = temp_config_dir_for_remote_core();
    let factory = Arc::new(stub_ssh_factory());
    let secret_store = Arc::new(MemorySecretStore::new());
    let mut runtime = CoreRuntime::new_with(
        &main_config,
        &hosts,
        factory,
        config_dir,
        secret_store,
    ).unwrap();

    let (client_stream, server) = UnixStream::pair().unwrap();
    let client_slots = Arc::new(ClientSlots::new());

    let client_thread = thread::spawn(move || {
        let (ui_tx, ui_rx) = mpsc::channel();
        let core_client = Arc::new(RemoteCoreClient::new(PathBuf::from("_unused")));
        let mut backend = RemoteCommandBackend::new(core_client.clone());
        backend.connect_with_frontend_stream(ui_tx, client_stream).unwrap();
        let backend = StopRemoteBackend(backend);

        let _ = ui_rx.recv_timeout(Duration::from_secs(5)).unwrap();

        let config_backend = RemoteConfigBackend::new(core_client);
        client_body(backend, config_backend, ui_rx);
    });

    run_remote_client_session(server, &mut runtime, &client_slots).unwrap();
    client_thread.join().unwrap();
}

fn recv_host_until(
    ui_rx: &mpsc::Receiver<UIUpdate>,
    host_name: &str,
    mut pred: impl FnMut(&HostDisplayData) -> bool,
) -> HostDisplayData {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            panic!("timeout waiting for host UI update");
        }

        match ui_rx.recv_timeout(remaining.min(Duration::from_millis(300))) {
            Ok(UIUpdate::Host(display)) => {
                if display.host_state.host.name == host_name && pred(&display) {
                    return display;
                }
            }
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => panic!("UI update channel closed"),
        }
    }
}

#[test]
fn remote_core_commands_for_host() {
    init_log();

    let systemd_start_id = systemd::service::Start::get_metadata().module_spec.id.clone();
    let custom_id = CustomCommand::get_metadata().module_spec.id.clone();

    with_remote_core_session(move |mut backend, _cfg, _ui_rx| {
        let commands = backend.commands_for_host(TEST_HOST).unwrap();
        assert!(commands.contains_key(&systemd_start_id));
        assert!(commands.contains_key(&custom_id));

        let command = backend.command_for_host(TEST_HOST, &systemd_start_id).unwrap().unwrap();
        assert_eq!(command.command_id, systemd_start_id);
        assert!(backend.command_for_host(TEST_HOST, "no-such-command").unwrap().is_none());

        let custom = backend.custom_commands_for_host(TEST_HOST).unwrap();
        let entry = custom.get("custom-1").unwrap();
        assert_eq!(entry.command, "echo test-service");

        backend.stop();
    });
}

#[test]
fn remote_core_execute_command() {
    init_log();

    let custom_id = CustomCommand::get_metadata().module_spec.id.clone();

    with_remote_core_session(move |mut backend, _cfg, ui_rx| {
        let invocation_id = backend
            .execute_command(
                TEST_HOST,
                &custom_id,
                &["custom-1".to_string()],
            )
            .unwrap();
        assert!(invocation_id > 0, "expected invocation id");

        let display = recv_host_until(&ui_rx, TEST_HOST, |d| {
            d.new_command_result.as_ref().is_some_and(|(_, result)| {
                result.command_id == custom_id
                    && result.progress == 100
                    && result.message.contains("stub-line-from-fake-ssh")
            })
        });

        let (_, result) = display.new_command_result.as_ref().unwrap();
        assert!(result.message.contains("stub-line-from-fake-ssh"));

        backend.stop();
    });
}

#[test]
fn remote_core_command_refreshes_related_monitors() {
    init_log();

    let systemd_start_id = systemd::service::Start::get_metadata().module_spec.id.clone();
    let service_monitor_id = Service::get_metadata().module_spec.id.clone();

    with_remote_core_session(move |mut backend, _cfg, ui_rx| {
        backend.initialize_host(TEST_HOST);
        recv_host_until(&ui_rx, TEST_HOST, |display| {
            let service_ready = display.host_state.monitor_data
                .get(&service_monitor_id)
                .and_then(|data| data.values.back())
                .is_some_and(|point| point.criticality != Criticality::NoData);
            display.host_state.is_initialized
                && display.host_state.monitor_invocations.is_empty()
                && service_ready
        });

        let invocation_id = backend
            .execute_command(
                TEST_HOST,
                &systemd_start_id,
                &["test-service.service".to_string()],
            )
            .unwrap();
        assert!(invocation_id > 0, "expected invocation id");

        let mut command_finished = false;
        let mut service_monitor_refreshed = false;
        recv_host_until(&ui_rx, TEST_HOST, |display| {
            if display.new_command_result.as_ref().is_some_and(|(id, result)| {
                *id == invocation_id && result.command_id == systemd_start_id && result.progress == 100
            }) {
                command_finished = true;
            }
            if display.new_monitoring_data.as_ref().is_some_and(|(_, data)| {
                data.monitor_id == service_monitor_id
            }) {
                service_monitor_refreshed = true;
            }
            command_finished && service_monitor_refreshed
        });

        backend.stop();
    });
}

#[test]
fn remote_core_all_host_categories() {
    init_log();

    with_remote_core_session(move |mut backend, _cfg, _ui_rx| {
        let mut categories = backend.all_host_categories(TEST_HOST).unwrap();
        categories.sort();
        assert_eq!(categories, vec!["host".to_string(), "systemd".to_string()]);

        backend.stop();
    });
}

#[test]
fn remote_core_initialize_hosts() {
    init_log();

    with_remote_core_session(move |mut backend, _cfg, _ui_rx| {
        let mut host_ids = backend.initialize_hosts().unwrap();
        host_ids.sort();
        assert!(host_ids.contains(&TEST_HOST.to_string()));

        backend.stop();
    });
}

#[test]
fn remote_core_refresh_invocation_ids() {
    init_log();

    let systemd_start_id = systemd::service::Start::get_metadata().module_spec.id.clone();

    with_remote_core_session(move |mut backend, _cfg, _ui_rx| {
        let for_command = backend.refresh_monitors_for_command(TEST_HOST, &systemd_start_id).unwrap();
        assert!(!for_command.is_empty());

        let for_category = backend.refresh_monitors_of_category(TEST_HOST, "host").unwrap();
        assert!(!for_category.is_empty());

        let _for_certs = backend.refresh_certificate_monitors().unwrap();

        backend.stop();
    });
}

#[test]
fn remote_core_resolve_text_editor_path() {
    init_log();

    let systemd_start_id = systemd::service::Start::get_metadata().module_spec.id.clone();

    with_remote_core_session(move |mut backend, _cfg, _ui_rx| {
        let path = backend
            .resolve_text_editor_path(
                TEST_HOST,
                &systemd_start_id,
                &["/tmp/editor-target".to_string()],
            )
            .unwrap();
        assert_eq!(path.as_deref(), Some("/tmp/editor-target"));

        backend.stop();
    });
}

#[test]
fn remote_core_download_editable_file() {
    init_log();

    let edit_id = FileBrowserEdit::get_metadata().module_spec.id.clone();

    with_remote_core_session(move |mut backend, _cfg, _ui_rx| {
        let (invocation_id, path) = backend
            .download_editable_file(TEST_HOST, &edit_id, "/tmp/lk-edit-target")
            .unwrap();
        assert!(invocation_id > 0);
        assert!(!path.is_empty());

        backend.stop();
    });
}

#[test]
fn remote_core_write_cache_and_upload() {
    init_log();

    let edit_id = FileBrowserEdit::get_metadata().module_spec.id.clone();
    let remote_path = "/tmp/lk-edit-target";

    with_remote_core_session(move |mut backend, _cfg, ui_rx| {
        backend.download_editable_file(TEST_HOST, &edit_id, remote_path).unwrap();

        recv_host_until(&ui_rx, TEST_HOST, |d| {
            d.new_command_result.as_ref().is_some_and(|(_, result)| {
                result.command_id == edit_id && result.progress == 100 && result.error.is_empty()
            })
        });

        backend.write_cached_file(TEST_HOST, remote_path, b"new-bytes".to_vec()).unwrap();
        let invocation_id = backend.upload_file_from_cache(TEST_HOST, &edit_id, remote_path, false).unwrap();
        assert!(invocation_id > 0);

        backend.stop();
    });
}

#[test]
fn remote_core_send_nowait_messages() {
    init_log();

    with_remote_core_session(move |mut backend, _cfg, _ui_rx| {
        backend.refresh_host_monitors(TEST_HOST);
        backend.verify_host_key(TEST_HOST, "ssh", "test-key");
        backend.initialize_host(TEST_HOST);
        backend.interrupt_invocation(99);

        backend.stop();
    });
}

#[test]
fn remote_core_get_update_config() {
    init_log();

    with_remote_core_session(move |mut backend, config, ui_rx| {
        let _ = ui_rx.recv_timeout(Duration::from_secs(5));
        let (mut main0, hosts0, groups0) = config.get_config().unwrap();
        assert!(!main0.preferences.refresh_hosts_on_start);

        main0.preferences.refresh_hosts_on_start = true;
        config.update_config(main0, hosts0, groups0).unwrap();
        let (main2, _, _) = config.get_config().unwrap();
        assert!(main2.preferences.refresh_hosts_on_start);

        backend.stop();
    });
}

#[test]
fn remote_core_secret_store_remove() {
    init_log();

    with_remote_core_session(move |mut backend, config, _ui_rx| {
        let source_id = format!("host:{}", TEST_HOST);
        let module_id = "ssh";
        let setting_key = "password";
        let secret_value = format!("lk-remote-core-test-secret-{}", std::process::id());

        let placeholder = config
            .store_secret(&source_id, module_id, setting_key, &secret_value)
            .unwrap();
        assert!(placeholder.starts_with(lightkeeper::secrets_manager::KEYRING_PREFIX));

        config.remove_secret(&source_id, module_id, setting_key).unwrap();

        backend.stop();
    });
}

#[test]
fn remote_core_build_terminal_and_editor_commands() {
    init_log();

    let start_id = systemd::service::Start::get_metadata().module_spec.id.clone();

    with_remote_core_session(move |mut backend, _cfg, _ui_rx| {
        assert!(backend.local_backend().is_some());

        let terminal = backend.remote_terminal_command(
            TEST_HOST,
            &start_id,
            &["ssh.service".to_string()],
        );
        let terminal_command = terminal.to_vec();
        assert!(!terminal_command.is_empty(), "expected terminal command");
        assert_eq!(terminal_command[0], "ssh");
        assert!(terminal_command.windows(2).any(|pair| pair[0] == "-l" && pair[1] == "root"));
        assert!(terminal_command.iter().any(|arg| arg.starts_with("UserKnownHostsFile=")));
        assert!(terminal_command.iter().any(|arg| arg == "GlobalKnownHostsFile=/dev/null"));
        assert!(terminal_command.iter().any(|arg| arg == "127.0.0.1"));

        let editor = backend.remote_text_editor_command(TEST_HOST, "/tmp/lk-edit-target");
        let editor_command = editor.to_vec();
        assert!(!editor_command.is_empty(), "expected editor command");
        assert_eq!(editor_command[0], "ssh");
        assert!(editor_command.iter().any(|arg| arg == "/tmp/lk-edit-target"));

        backend.stop();
    });
}
