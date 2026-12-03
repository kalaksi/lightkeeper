/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::io::Read;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use lightkeeper::configuration::Configuration;
use lightkeeper::mcp_access::{McpAccessGlobal, McpAccessHostOverride, McpAccessMode, McpModulesMode};
use lightkeeper::remote_core::protocol::{
    read_message, write_message, ClientMessage, ServerMessage, PROTOCOL_VERSION,
};
use lightkeeper::remote_core::server::run_claimed_remote_client_session_as;
use lightkeeper::remote_core::session_registry::ClientSlots;
use lightkeeper::remote_core::session_role::SessionRole;

#[test]
fn get_mcp_capabilities_returns_filtered_hosts() {
    let _ = env_logger::Builder::from_default_env().is_test(true).try_init();

    let (mut client, server) = UnixStream::pair().unwrap();
    client.set_read_timeout(Some(Duration::from_secs(2))).unwrap();

    let config_dir = crate::unique_target_dir("mcp-capabilities-config");
    let config_dir_str = config_dir.to_string_lossy().to_string();
    Configuration::write_initial_config(&config_dir).unwrap();
    let (mut main_config, hosts, _groups) = Configuration::read(&config_dir_str).unwrap();
    main_config.mcp_access = McpAccessGlobal {
        enabled: true,
        default_mode: McpAccessMode::ReadOnly,
        default_modules: McpModulesMode::FollowHost,
        ..McpAccessGlobal::default()
    };
    let mut runtime = crate::test_core_runtime(&main_config, &hosts, config_dir_str);
    let client_slots = Arc::new(ClientSlots::new());
    assert!(client_slots.try_acquire(SessionRole::Mcp));

    let client_thread = thread::spawn(move || {
        write_message(
            &mut client,
            &ClientMessage::Connect {
                protocol_version: PROTOCOL_VERSION,
            },
        )
        .unwrap();
        let _ = read_message::<ServerMessage, _>(&mut client).unwrap();

        write_message(&mut client, &ClientMessage::GetMcpCapabilities { request_id: 7 }).unwrap();
        match read_message::<ServerMessage, _>(&mut client).unwrap() {
            ServerMessage::McpCapabilities {
                request_id: 7,
                capabilities,
            } => {
                assert!(capabilities.enabled);
                assert!(!capabilities.hosts.is_empty());
            }
            _ => panic!("expected McpCapabilities"),
        }

        write_message(&mut client, &ClientMessage::Disconnect).unwrap();
        let mut buf = [0u8; 64];
        loop {
            match client.read(&mut buf) {
                Ok(0) => break,
                Ok(_) => continue,
                Err(_) => break,
            }
        }
    });

    run_claimed_remote_client_session_as(server, &mut runtime, &client_slots, SessionRole::Mcp).unwrap();
    client_thread.join().unwrap();
}

#[test]
fn mcp_capabilities_disabled_when_global_off() {
    let config_dir = crate::unique_target_dir("mcp-capabilities-off");
    let config_dir_str = config_dir.to_string_lossy().to_string();
    Configuration::write_initial_config(&config_dir).unwrap();
    let (main_config, hosts, _groups) = Configuration::read(&config_dir_str).unwrap();
    let runtime = crate::test_core_runtime(&main_config, &hosts, config_dir_str);
    let capabilities = runtime.mcp_capabilities();
    assert!(!capabilities.enabled);
    assert!(capabilities.hosts.is_empty());
}

#[test]
fn mcp_deny_helpers_block_custom_and_unknown() {
    let config_dir = crate::unique_target_dir("mcp-deny-helpers");
    let config_dir_str = config_dir.to_string_lossy().to_string();
    Configuration::write_initial_config(&config_dir).unwrap();
    let (mut main_config, hosts, _groups) = Configuration::read(&config_dir_str).unwrap();
    main_config.mcp_access = McpAccessGlobal {
        enabled: true,
        default_mode: McpAccessMode::ReadOnly,
        default_modules: McpModulesMode::FollowHost,
        ..McpAccessGlobal::default()
    };
    let runtime = crate::test_core_runtime(&main_config, &hosts, config_dir_str);
    let host_id = hosts.hosts.keys().next().unwrap();

    assert!(runtime
        .mcp_deny_command(host_id, "_custom-command")
        .unwrap()
        .contains("custom commands"));
    assert!(runtime
        .mcp_deny_command(host_id, "not-a-real-command")
        .unwrap()
        .contains("not allowed"));
}

#[test]
fn mcp_deny_host_hides_off_vs_missing() {
    let config_dir = crate::unique_target_dir("mcp-deny-host-oracle");
    let config_dir_str = config_dir.to_string_lossy().to_string();
    Configuration::write_initial_config(&config_dir).unwrap();
    let (mut main_config, mut hosts, _groups) = Configuration::read(&config_dir_str).unwrap();
    main_config.mcp_access = McpAccessGlobal {
        enabled: true,
        default_mode: McpAccessMode::ReadOnly,
        default_modules: McpModulesMode::FollowHost,
        ..McpAccessGlobal::default()
    };
    let host_id = hosts.hosts.keys().next().cloned().unwrap();
    hosts.hosts.get_mut(&host_id).unwrap().mcp_access = McpAccessHostOverride {
        mode: Some(McpAccessMode::Off),
        ..McpAccessHostOverride::default()
    };
    let runtime = crate::test_core_runtime(&main_config, &hosts, config_dir_str);

    let off_reason = runtime.mcp_deny_host(&host_id).unwrap();
    let missing_reason = runtime.mcp_deny_host("no-such-host").unwrap();
    assert_eq!(off_reason, format!("host '{host_id}' is not available over MCP"));
    assert_eq!(missing_reason, "host 'no-such-host' is not available over MCP");
}

#[test]
fn mcp_session_rejects_disallowed_execute() {
    let _ = env_logger::Builder::from_default_env().is_test(true).try_init();

    let (mut client, server) = UnixStream::pair().unwrap();
    client.set_read_timeout(Some(Duration::from_secs(2))).unwrap();

    let config_dir = crate::unique_target_dir("mcp-deny-execute");
    let config_dir_str = config_dir.to_string_lossy().to_string();
    Configuration::write_initial_config(&config_dir).unwrap();
    let (mut main_config, hosts, _groups) = Configuration::read(&config_dir_str).unwrap();
    main_config.mcp_access = McpAccessGlobal {
        enabled: true,
        default_mode: McpAccessMode::ReadOnly,
        default_modules: McpModulesMode::None,
        ..McpAccessGlobal::default()
    };
    let host_id = hosts.hosts.keys().next().cloned().unwrap();
    let mut runtime = crate::test_core_runtime(&main_config, &hosts, config_dir_str);
    let client_slots = Arc::new(ClientSlots::new());
    assert!(client_slots.try_acquire(SessionRole::Mcp));

    let client_thread = thread::spawn(move || {
        write_message(
            &mut client,
            &ClientMessage::Connect {
                protocol_version: PROTOCOL_VERSION,
            },
        )
        .unwrap();
        let _ = read_message::<ServerMessage, _>(&mut client).unwrap();

        write_message(
            &mut client,
            &ClientMessage::ExecuteCommand {
                request_id: 9,
                host_id,
                command_id: "logs".into(),
                parameters: Vec::new(),
            },
        )
        .unwrap();

        match read_message::<ServerMessage, _>(&mut client).unwrap() {
            ServerMessage::Error {
                request_id: Some(9),
                code: lightkeeper::remote_core::protocol::RemoteErrorCode::InvalidRequest,
                message,
            } => {
                assert!(
                    message.contains("not allowed") || message.contains("not available"),
                    "{}",
                    message
                );
            }
            _ => panic!("expected ExecuteCommand denial"),
        }

        write_message(&mut client, &ClientMessage::Disconnect).unwrap();
        let mut buf = [0u8; 64];
        loop {
            match client.read(&mut buf) {
                Ok(0) => break,
                Ok(_) => continue,
                Err(_) => break,
            }
        }
    });

    run_claimed_remote_client_session_as(server, &mut runtime, &client_slots, SessionRole::Mcp).unwrap();
    client_thread.join().unwrap();
}
