/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use lightkeeper::configuration::Configuration;
use lightkeeper::remote_core::protocol::{
    read_message, write_message, ClientMessage, RemoteErrorCode, ServerMessage, PROTOCOL_VERSION,
};
use lightkeeper::remote_core::server::run_claimed_remote_client_session_as;
use lightkeeper::remote_core::session_registry::ClientSlots;
use lightkeeper::remote_core::session_role::SessionRole;
use lightkeeper::remote_core::socket;

#[test]
fn mcp_role_denies_config_and_secrets() {
    assert!(SessionRole::Mcp
        .denial_reason(&ClientMessage::GetConfig { request_id: 1 })
        .is_some());
    assert!(SessionRole::Mcp
        .denial_reason(&ClientMessage::WriteConfig {
            request_id: 1,
            main_yml: String::new(),
            hosts_yml: String::new(),
            groups_yml: String::new(),
        })
        .is_some());
    assert!(SessionRole::Mcp
        .denial_reason(&ClientMessage::StoreSecret {
            request_id: 1,
            source_id: String::new(),
            module_id: String::new(),
            setting_key: String::new(),
            secret_value: String::new(),
        })
        .is_some());
    assert!(SessionRole::Mcp
        .denial_reason(&ClientMessage::CustomCommandsForHost {
            request_id: 1,
            host_id: "web1".into(),
        })
        .is_some());
    assert!(SessionRole::Mcp
        .denial_reason(&ClientMessage::ExecuteCommand {
            request_id: 1,
            host_id: "web1".into(),
            command_id: "logs".into(),
            parameters: Vec::new(),
        })
        .is_some());
    assert!(SessionRole::Full
        .denial_reason(&ClientMessage::GetConfig { request_id: 1 })
        .is_none());
}

#[test]
fn mcp_session_rejects_write_config() {
    let _ = env_logger::Builder::from_default_env().is_test(true).try_init();

    let (mut client, server) = UnixStream::pair().unwrap();
    client.set_read_timeout(Some(Duration::from_secs(2))).unwrap();

    let config_dir = crate::unique_target_dir("mcp-session-config");
    let config_dir_str = config_dir.to_string_lossy().to_string();
    Configuration::write_initial_config(&config_dir).unwrap();
    let (main_config, hosts, _groups) = Configuration::read(&config_dir_str).unwrap();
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

        // MCP sessions only get Connect (capabilities via GetMcpCapabilities).
        let _ = read_message::<ServerMessage, _>(&mut client).unwrap();

        write_message(
            &mut client,
            &ClientMessage::WriteConfig {
                request_id: 42,
                main_yml: "preferences: {}".into(),
                hosts_yml: "hosts: {}".into(),
                groups_yml: "groups: {}".into(),
            },
        )
        .unwrap();

        match read_message::<ServerMessage, _>(&mut client).unwrap() {
            ServerMessage::Error {
                request_id: Some(42),
                code: RemoteErrorCode::InvalidRequest,
                message,
            } => {
                assert!(message.contains("configuration"), "{}", message);
            }
            _ => panic!("expected WriteConfig denial"),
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
fn mcp_socket_modes_are_group_accessible() {
    let dir = crate::unique_target_dir("mcp-sock-modes");
    let socket_path = dir.join("mcp").join("mcp.sock");
    socket::prepare_mcp_socket_path(&socket_path).unwrap();
    let _listener = socket::bind_mcp_listener(&socket_path).unwrap();

    let parent = socket_path.parent().unwrap();
    let dir_mode = std::fs::metadata(parent).unwrap().permissions().mode() & 0o777;
    let file_mode = std::fs::metadata(&socket_path).unwrap().permissions().mode() & 0o777;
    assert_eq!(dir_mode, socket::MCP_SOCKET_DIR_MODE);
    assert_eq!(file_mode, socket::MCP_SOCKET_FILE_MODE);
}

#[test]
fn apply_socket_group_refuses_primary_group() {
    let dir = crate::unique_target_dir("mcp-sock-primary-group");
    let socket_path = dir.join("mcp.sock");
    socket::prepare_mcp_socket_path(&socket_path).unwrap();
    let _listener = socket::bind_mcp_listener(&socket_path).unwrap();

    let primary = primary_group_name();
    let error = socket::validate_socket_group(&primary).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    assert!(error.to_string().contains("primary group"), "{}", error);

    let error = socket::apply_socket_group(&socket_path, &primary).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
}

fn primary_group_name() -> String {
    let output = std::process::Command::new("id")
        .arg("-gn")
        .output()
        .unwrap();
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}
