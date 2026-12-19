/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::{BTreeSet, HashMap};
use std::io::Read;
use std::os::unix::net::UnixStream;
use std::thread;
use std::time::Duration;

use lightkeeper::configuration::Configuration;
use lightkeeper::frontend::{DisplayOptions, HostDisplayData, UIUpdate};
use lightkeeper::mcp_access::{McpAccessGlobal, McpAccessHostOverride, McpAccessMode, McpModulesMode};
use lightkeeper::module::command::CommandResult;
use lightkeeper::module::monitoring::MonitoringData;
use lightkeeper::remote_core::authorize::authorize;
use lightkeeper::remote_core::protocol::{
    read_message, write_message, ClientMessage, ServerMessage, PROTOCOL_VERSION,
};
use lightkeeper::remote_core::server::run_clients_for_test_as;
use lightkeeper::remote_core::session_role::SessionRole;
use lightkeeper::remote_core::update_router::server_message_for_session;

fn wait_for_connect_reply(stream: &mut UnixStream) -> ServerMessage {
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    loop {
        match read_message::<ServerMessage, _>(stream).unwrap() {
            message @ ServerMessage::Connect { .. } => return message,
            ServerMessage::InitialState(_)
            | ServerMessage::Timers { .. }
            | ServerMessage::HostUpdate(_)
            | ServerMessage::Notification { .. } => {}
            other => panic!("unexpected before Connect: {:?}", std::mem::discriminant(&other)),
        }
    }
}

fn wait_for_server_message(stream: &mut UnixStream) -> ServerMessage {
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    loop {
        match read_message::<ServerMessage, _>(stream).unwrap() {
            ServerMessage::InitialState(_)
            | ServerMessage::Timers { .. }
            | ServerMessage::HostUpdate(_)
            | ServerMessage::Notification { .. }
            | ServerMessage::Connect { .. } => {}
            message => return message,
        }
    }
}

fn handshake_gui(client: &mut UnixStream) {
    write_message(
        client,
        &ClientMessage::Connect {
            protocol_version: PROTOCOL_VERSION,
        },
    )
    .unwrap();
    assert!(matches!(wait_for_connect_reply(client), ServerMessage::Connect { .. }));
    match wait_for_server_message(client) {
        ServerMessage::SessionAccess { writable: true } => {}
        other => panic!("expected writable SessionAccess, got {:?}", std::mem::discriminant(&other)),
    }
}

fn handshake_mcp(client: &mut UnixStream) {
    write_message(
        client,
        &ClientMessage::Connect {
            protocol_version: PROTOCOL_VERSION,
        },
    )
    .unwrap();
    assert!(matches!(wait_for_connect_reply(client), ServerMessage::Connect { .. }));
}

fn disconnect_drain(client: &mut UnixStream) {
    write_message(client, &ClientMessage::Disconnect).unwrap();
    let mut buf = [0u8; 64];
    loop {
        match client.read(&mut buf) {
            Ok(0) => break,
            Ok(_) => continue,
            Err(_) => break,
        }
    }
}

fn mcp_enabled_runtime(prefix: &str) -> (lightkeeper::remote_core::runtime::CoreRuntime, String) {
    let config_dir = crate::unique_target_dir(prefix);
    let config_dir_str = config_dir.to_string_lossy().to_string();
    Configuration::write_initial_config(&config_dir).unwrap();
    let (mut main_config, mut hosts, _groups) = Configuration::read(&config_dir_str).unwrap();
    main_config.mcp_access = McpAccessGlobal {
        enabled: true,
        default_mode: McpAccessMode::ReadOnly,
        default_modules: McpModulesMode::FollowHost,
        ..McpAccessGlobal::default()
    };
    for settings in hosts.hosts.values_mut() {
        settings.mcp_access = McpAccessHostOverride::default();
    }
    let runtime = crate::test_core_runtime(&main_config, &hosts, config_dir_str);
    let host_id = hosts.hosts.keys().next().cloned().unwrap();
    (runtime, host_id)
}

#[test]
fn gui_and_mcp_can_connect_together() {
    let _ = env_logger::Builder::from_default_env().is_test(true).try_init();

    let (mut runtime, host_id) = mcp_enabled_runtime("phase-b-coexist");
    let (mut gui, gui_server) = UnixStream::pair().unwrap();
    let (mut mcp, mcp_server) = UnixStream::pair().unwrap();

    let client_thread = thread::spawn(move || {
        handshake_gui(&mut gui);
        handshake_mcp(&mut mcp);

        write_message(&mut gui, &ClientMessage::GetConfig { request_id: 1 }).unwrap();
        match wait_for_server_message(&mut gui) {
            ServerMessage::Config { request_id: 1, .. } => {}
            other => panic!("expected Config, got {:?}", std::mem::discriminant(&other)),
        }

        write_message(&mut mcp, &ClientMessage::GetMcpCapabilities { request_id: 2 }).unwrap();
        match wait_for_server_message(&mut mcp) {
            ServerMessage::McpCapabilities {
                request_id: 2,
                capabilities,
            } => {
                assert!(capabilities.enabled);
                assert!(capabilities.hosts.iter().any(|host| host.host_id == host_id));
            }
            other => panic!("expected McpCapabilities, got {:?}", std::mem::discriminant(&other)),
        }

        disconnect_drain(&mut gui);
        disconnect_drain(&mut mcp);
    });

    run_clients_for_test_as(
        &mut runtime,
        vec![
            (gui_server, SessionRole::Full),
            (mcp_server, SessionRole::Mcp),
        ],
    )
    .unwrap();
    client_thread.join().unwrap();
}

#[test]
fn two_mcp_clients_can_connect_together() {
    let _ = env_logger::Builder::from_default_env().is_test(true).try_init();

    let (mut runtime, host_id) = mcp_enabled_runtime("phase-b-two-mcp");
    let (mut mcp_a, mcp_a_server) = UnixStream::pair().unwrap();
    let (mut mcp_b, mcp_b_server) = UnixStream::pair().unwrap();

    let client_thread = thread::spawn(move || {
        handshake_mcp(&mut mcp_a);
        handshake_mcp(&mut mcp_b);

        write_message(&mut mcp_a, &ClientMessage::GetMcpCapabilities { request_id: 1 }).unwrap();
        match wait_for_server_message(&mut mcp_a) {
            ServerMessage::McpCapabilities {
                request_id: 1,
                capabilities,
            } => {
                assert!(capabilities.enabled);
                assert!(capabilities.hosts.iter().any(|host| host.host_id == host_id));
            }
            other => panic!("expected McpCapabilities, got {:?}", std::mem::discriminant(&other)),
        }

        write_message(&mut mcp_b, &ClientMessage::GetMcpCapabilities { request_id: 2 }).unwrap();
        match wait_for_server_message(&mut mcp_b) {
            ServerMessage::McpCapabilities {
                request_id: 2,
                capabilities,
            } => {
                assert!(capabilities.enabled);
                assert!(capabilities.hosts.iter().any(|host| host.host_id == host_id));
            }
            other => panic!("expected McpCapabilities, got {:?}", std::mem::discriminant(&other)),
        }

        disconnect_drain(&mut mcp_a);
        disconnect_drain(&mut mcp_b);
    });

    run_clients_for_test_as(
        &mut runtime,
        vec![
            (mcp_a_server, SessionRole::Mcp),
            (mcp_b_server, SessionRole::Mcp),
        ],
    )
    .unwrap();
    client_thread.join().unwrap();
}

#[test]
fn mcp_update_stream_skips_host_and_filters_invocation_events() {
    let (runtime, host_id) = mcp_enabled_runtime("phase-b-redact");
    let mut hosts = runtime.applied_config.1.clone();
    let mut main_config = runtime.applied_config.0.clone();
    hosts.hosts.get_mut(&host_id).unwrap().mcp_access = McpAccessHostOverride {
        mode: Some(McpAccessMode::Off),
        ..McpAccessHostOverride::default()
    };

    let off_runtime = crate::test_core_runtime(&main_config, &hosts, runtime.config_dir.clone());
    let mut off_data = HostDisplayData::default();
    off_data.host_state.host.name = host_id.clone();
    assert!(server_message_for_session(&off_runtime, SessionRole::Mcp, UIUpdate::Host(off_data)).is_none());
    assert!(server_message_for_session(
        &off_runtime,
        SessionRole::Mcp,
        UIUpdate::Timers {
            hosts_secs_left: 1,
            certs_secs_left: 1,
        },
    )
    .is_none());
    // Completions are still delivered for owner waiters even if the host is later set to off.
    match server_message_for_session(
        &off_runtime,
        SessionRole::Mcp,
        UIUpdate::InvocationEvent(lightkeeper::frontend::InvocationEvent::Finished {
            invocation_id: 1,
            host_id: host_id.clone(),
            errors: Vec::new(),
        }),
    )
    .unwrap()
    {
        ServerMessage::InvocationEvent(event) => assert_eq!(event.invocation_id(), 1),
        other => panic!("expected InvocationEvent, got {:?}", std::mem::discriminant(&other)),
    }

    hosts.hosts.get_mut(&host_id).unwrap().mcp_access = McpAccessHostOverride {
        mode: Some(McpAccessMode::ReadOnly),
        modules: Some(McpModulesMode::None),
        extra_monitors: vec!["os".into()],
        ..McpAccessHostOverride::default()
    };
    main_config.mcp_access.default_modules = McpModulesMode::None;
    let exposed_runtime = crate::test_core_runtime(&main_config, &hosts, off_runtime.config_dir.clone());

    // HostUpdates are not sent to MCP (avoid HostDisplayData on the wire).
    let mut host_data = HostDisplayData::default();
    host_data.host_state.host.name = host_id.clone();
    assert!(server_message_for_session(&exposed_runtime, SessionRole::Mcp, UIUpdate::Host(host_data)).is_none());

    match server_message_for_session(
        &exposed_runtime,
        SessionRole::Mcp,
        UIUpdate::InvocationEvent(lightkeeper::frontend::InvocationEvent::Monitor {
            invocation_id: 9,
            host_id,
            data: MonitoringData::new(String::from("os"), DisplayOptions::default()),
        }),
    )
    .unwrap()
    {
        ServerMessage::InvocationEvent(event) => assert_eq!(event.invocation_id(), 9),
        other => panic!("expected InvocationEvent, got {:?}", std::mem::discriminant(&other)),
    }
}

#[test]
fn mcp_command_invocation_message_is_capped() {
    let (runtime, host_id) = mcp_enabled_runtime("phase-b-truncate");
    let mut hosts = runtime.applied_config.1.clone();
    let mut main_config = runtime.applied_config.0.clone();
    hosts.hosts.get_mut(&host_id).unwrap().mcp_access = McpAccessHostOverride {
        mode: Some(McpAccessMode::ReadOnly),
        modules: Some(McpModulesMode::None),
        extra_commands: vec!["logs".into()],
        ..McpAccessHostOverride::default()
    };
    main_config.mcp_access.default_modules = McpModulesMode::None;
    let runtime = crate::test_core_runtime(&main_config, &hosts, runtime.config_dir.clone());

    let mut result = CommandResult::new_info("x".repeat(
        lightkeeper::remote_core::update_router::MCP_COMMAND_MESSAGE_MAX_BYTES + 100,
    ));
    result.command_id = String::from("logs");

    match server_message_for_session(
        &runtime,
        SessionRole::Mcp,
        UIUpdate::InvocationEvent(lightkeeper::frontend::InvocationEvent::Command {
            invocation_id: 11,
            host_id,
            result,
        }),
    )
    .unwrap()
    {
        ServerMessage::InvocationEvent(lightkeeper::frontend::InvocationEvent::Command { result, .. }) => {
            assert!(result.message.ends_with("\n... truncated"));
            assert!(
                result.message.len()
                    <= lightkeeper::remote_core::update_router::MCP_COMMAND_MESSAGE_MAX_BYTES
                        + "\n... truncated".len()
            );
        }
        other => panic!("expected Command InvocationEvent, got {:?}", std::mem::discriminant(&other)),
    }
}

#[test]
fn mcp_cannot_interrupt_foreign_invocation_but_gui_can() {
    let (runtime, _host_id) = mcp_enabled_runtime("phase-b-interrupt");
    let mut ownership = HashMap::new();
    ownership.insert(42, 1);

    let mcp_deny = authorize(
        &runtime,
        SessionRole::Mcp,
        2,
        false,
        &ownership,
        &ClientMessage::InterruptInvocation {
            request_id: 1,
            invocation_id: 42,
        },
    );
    assert!(mcp_deny.is_err());
    assert!(mcp_deny.unwrap_err().detail.contains("their own"));

    assert!(authorize(
        &runtime,
        SessionRole::Mcp,
        1,
        false,
        &ownership,
        &ClientMessage::InterruptInvocation {
            request_id: 2,
            invocation_id: 42,
        },
    )
    .is_ok());

    assert!(authorize(
        &runtime,
        SessionRole::Full,
        99,
        true,
        &ownership,
        &ClientMessage::InterruptInvocation {
            request_id: 3,
            invocation_id: 42,
        },
    )
    .is_ok());
}

#[test]
fn mcp_execute_allowed_on_effective_set_and_refresh_stays_on_allowlist() {
    let (runtime, host_id) = mcp_enabled_runtime("phase-b-params");
    let mut hosts = runtime.applied_config.1.clone();
    let mut main_config = runtime.applied_config.0.clone();
    hosts.hosts.get_mut(&host_id).unwrap().mcp_access = McpAccessHostOverride {
        mode: Some(McpAccessMode::ReadOnly),
        modules: Some(McpModulesMode::None),
        extra_commands: vec!["logs".into()],
        extra_monitors: vec!["os".into()],
        ..McpAccessHostOverride::default()
    };
    main_config.mcp_access.default_modules = McpModulesMode::None;
    let runtime = crate::test_core_runtime(&main_config, &hosts, runtime.config_dir.clone());
    let ownership = HashMap::new();

    assert!(authorize(
        &runtime,
        SessionRole::Mcp,
        1,
        false,
        &ownership,
        &ClientMessage::ExecuteCommand {
            request_id: 1,
            host_id: host_id.clone(),
            command_id: String::from("logs"),
            parameters: vec![String::from("nginx.service")],
        },
    )
    .is_ok());
    assert!(authorize(
        &runtime,
        SessionRole::Mcp,
        1,
        false,
        &ownership,
        &ClientMessage::ExecuteCommand {
            request_id: 2,
            host_id: host_id.clone(),
            command_id: String::from("not-a-real-command"),
            parameters: Vec::new(),
        },
    )
    .is_err());

    let effective = runtime.mcp_effective_for_host(&host_id).unwrap();
    assert_eq!(
        effective.monitors,
        BTreeSet::from([String::from("os")])
    );
    assert!(authorize(
        &runtime,
        SessionRole::Mcp,
        1,
        false,
        &ownership,
        &ClientMessage::RefreshHostMonitors {
            request_id: 3,
            host_id: host_id.clone(),
        },
    )
    .is_ok());
    assert!(authorize(
        &runtime,
        SessionRole::Mcp,
        1,
        false,
        &ownership,
        &ClientMessage::RefreshMonitorsOfCategory {
            request_id: 4,
            host_id,
            category: String::from("host"),
        },
    )
    .is_ok());
}
