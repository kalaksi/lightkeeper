/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::os::unix::net::UnixStream;
use std::thread;
use std::time::Duration;

use lightkeeper::configuration::Configuration;
use lightkeeper::remote_core::protocol::{
    read_message, write_message, ClientMessage, RemoteErrorCode, SecretStoreAction, ServerMessage, PROTOCOL_VERSION,
};
use lightkeeper::remote_core::server::{self, CoreListener};
use lightkeeper::remote_core::session_role::SessionRole;

fn wait_for_connect_reply(stream: &mut UnixStream) -> ServerMessage {
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    loop {
        match read_message::<ServerMessage, _>(stream).unwrap() {
            message @ ServerMessage::Connect { .. } => return message,
            ServerMessage::InitialState(_)
            | ServerMessage::Timers { .. }
            | ServerMessage::HostUpdate(_)
            | ServerMessage::Notification { .. }
            | ServerMessage::NotificationDeliveryFailures { .. } => {}
            other => panic!("unexpected message before Connect: {:?}", std::mem::discriminant(&other)),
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
            | ServerMessage::NotificationDeliveryFailures { .. }
            | ServerMessage::Connect { .. } => {}
            message => return message,
        }
    }
}

fn handshake_client(client: &mut UnixStream) -> bool {
    write_message(
        client,
        &ClientMessage::Connect {
            protocol_version: PROTOCOL_VERSION,
        },
    )
    .unwrap();
    match wait_for_connect_reply(client) {
        ServerMessage::Connect { writable, .. } => writable,
        other => panic!("expected Connect, got {:?}", std::mem::discriminant(&other)),
    }
}

#[test]
fn two_clients_can_connect() {
    let _ = env_logger::Builder::from_default_env().is_test(true).try_init();

    let config_dir = crate::unique_target_dir("multi-client-ok-config");
    let config_dir_str = config_dir.to_string_lossy().to_string();
    Configuration::write_initial_config(&config_dir).unwrap();
    let (main_config, hosts, _groups) = Configuration::read(&config_dir_str).unwrap();
    let mut runtime = crate::test_core_runtime(&main_config, &hosts, config_dir_str);

    let (mut client1, server1) = UnixStream::pair().unwrap();
    let (mut client2, server2) = UnixStream::pair().unwrap();

    let client_thread = thread::spawn(move || {
        assert!(handshake_client(&mut client1));
        assert!(!handshake_client(&mut client2));
        write_message(&mut client1, &ClientMessage::Disconnect).unwrap();
        write_message(&mut client2, &ClientMessage::Disconnect).unwrap();
    });

    server::run_clients_for_test(&mut runtime, vec![server1, server2]).unwrap();
    client_thread.join().unwrap();
}

#[test]
fn observer_client_can_refresh_execute_and_interrupt_but_cannot_write_config() {
    let _ = env_logger::Builder::from_default_env().is_test(true).try_init();

    let config_dir = crate::unique_target_dir("multi-client-readonly");
    let config_dir_str = config_dir.to_string_lossy().to_string();
    Configuration::write_initial_config(&config_dir).unwrap();
    let (main_config, hosts, _groups) = Configuration::read(&config_dir_str).unwrap();
    let mut runtime = crate::test_core_runtime(&main_config, &hosts, config_dir_str);

    let (mut client1, server1) = UnixStream::pair().unwrap();
    let (mut client2, server2) = UnixStream::pair().unwrap();

    let client_thread = thread::spawn(move || {
        assert!(handshake_client(&mut client1));
        assert!(!handshake_client(&mut client2));

        write_message(
            &mut client2,
            &ClientMessage::RefreshHostMonitors {
                request_id: 1,
                host_id: String::from("localhost"),
            },
        )
        .unwrap();
        match wait_for_server_message(&mut client2) {
            ServerMessage::Ack { request_id: 1 } => {}
            other => panic!("expected Ack, got {:?}", std::mem::discriminant(&other)),
        }

        write_message(
            &mut client2,
            &ClientMessage::ExecuteCommand {
                request_id: 2,
                host_id: String::from("example-host"),
                command_id: String::from("uptime"),
                parameters: Vec::new(),
            },
        )
        .unwrap();
        match wait_for_server_message(&mut client2) {
            ServerMessage::ExecuteCommand { request_id: 2, .. } => {}
            ServerMessage::Error {
                request_id: Some(2),
                code: RemoteErrorCode::ReadOnly,
                ..
            } => panic!("observer execute should be allowed"),
            // Command runtime errors are fine; authorize must not reject the observer.
            ServerMessage::Error { request_id: Some(2), .. } => {}
            other => panic!(
                "expected ExecuteCommand or non-ReadOnly error, got {:?}",
                std::mem::discriminant(&other)
            ),
        }

        write_message(
            &mut client2,
            &ClientMessage::InterruptInvocation {
                request_id: 3,
                invocation_id: 1,
            },
        )
        .unwrap();
        match wait_for_server_message(&mut client2) {
            ServerMessage::Ack { request_id: 3 } => {}
            other => panic!("expected Ack, got {:?}", std::mem::discriminant(&other)),
        }

        write_message(
            &mut client2,
            &ClientMessage::GetConfig {
                request_id: 4,
            },
        )
        .unwrap();
        match wait_for_server_message(&mut client2) {
            ServerMessage::Config { request_id: 4, .. } => {}
            other => panic!("expected Config, got {:?}", std::mem::discriminant(&other)),
        }

        write_message(
            &mut client2,
            &ClientMessage::ApplyConfig { request_id: 5 },
        )
        .unwrap();
        match wait_for_server_message(&mut client2) {
            ServerMessage::Error {
                request_id: Some(5),
                code: RemoteErrorCode::ReadOnly,
                ..
            } => {}
            other => panic!("expected ReadOnly, got {:?}", std::mem::discriminant(&other)),
        }

        write_message(
            &mut client2,
            &ClientMessage::SecretStoreAction {
                request_id: 6,
                action: SecretStoreAction::Unlock {
                    passphrase: String::from("unused"),
                },
            },
        )
        .unwrap();
        match wait_for_server_message(&mut client2) {
            ServerMessage::Error {
                request_id: Some(6),
                code: RemoteErrorCode::ReadOnly,
                ..
            } => panic!("observer unlock should be allowed"),
            ServerMessage::SecretStoreActionResult { request_id: 6, .. }
            | ServerMessage::Error { request_id: Some(6), .. } => {}
            other => panic!(
                "expected unlock result or non-ReadOnly error, got {:?}",
                std::mem::discriminant(&other)
            ),
        }

        write_message(
            &mut client2,
            &ClientMessage::SecretStoreAction {
                request_id: 7,
                action: SecretStoreAction::Protect {
                    passphrase: String::from("unused"),
                },
            },
        )
        .unwrap();
        match wait_for_server_message(&mut client2) {
            ServerMessage::Error {
                request_id: Some(7),
                code: RemoteErrorCode::ReadOnly,
                ..
            } => {}
            other => panic!("expected ReadOnly, got {:?}", std::mem::discriminant(&other)),
        }

        write_message(&mut client1, &ClientMessage::Disconnect).unwrap();
        write_message(&mut client2, &ClientMessage::Disconnect).unwrap();
    });

    server::run_clients_for_test(&mut runtime, vec![server1, server2]).unwrap();
    client_thread.join().unwrap();
}

#[test]
fn client_past_limit_gets_busy() {
    let _ = env_logger::Builder::from_default_env().is_test(true).try_init();

    let socket_dir = crate::unique_target_dir("multi-client-busy-sock");
    let socket_path = socket_dir.join("core.sock");
    let listener = CoreListener::bind(socket_path.clone()).unwrap();
    let slots = listener.client_slots();

    // Fill every slot without running handshakes so the next accept is rejected.
    let mut held = Vec::new();
    for index in 0..lightkeeper::remote_core::session_registry::MAX_GUI_CLIENTS {
        let path = socket_path.clone();
        let client = thread::spawn(move || UnixStream::connect(path).unwrap());
        held.push(listener.recv().unwrap().unwrap());
        client.join().unwrap();
        assert_eq!(slots.active_count(SessionRole::Full), index + 1);
    }

    let busy_path = socket_path.clone();
    let busy_client = thread::spawn(move || {
        let mut stream = UnixStream::connect(busy_path).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        match read_message::<ServerMessage, _>(&mut stream).unwrap() {
            ServerMessage::Error { code, .. } => assert_eq!(code, RemoteErrorCode::Busy),
            _ => panic!("expected Busy"),
        }
    });
    busy_client.join().unwrap();
    assert_eq!(slots.active_count(SessionRole::Full), lightkeeper::remote_core::session_registry::MAX_GUI_CLIENTS);

    drop(held);
    for _ in 0..lightkeeper::remote_core::session_registry::MAX_GUI_CLIENTS {
        listener.release_session_claim();
    }
    drop(listener);
}

#[test]
fn gui_and_mcp_clients_use_separate_slot_limits() {
    let slots = lightkeeper::remote_core::session_registry::ClientSlots::new();
    assert!(slots.try_acquire(SessionRole::Full));
    for index in 0..lightkeeper::remote_core::session_registry::MAX_MCP_CLIENTS {
        assert!(slots.try_acquire(SessionRole::Mcp));
        assert_eq!(slots.active_count(SessionRole::Mcp), index + 1);
    }
    assert_eq!(slots.active_count(SessionRole::Full), 1);
    // MCP clients past the cap are rejected without taking a GUI slot.
    assert!(!slots.try_acquire(SessionRole::Mcp));
    slots.release(SessionRole::Full);
    for _ in 0..lightkeeper::remote_core::session_registry::MAX_MCP_CLIENTS {
        slots.release(SessionRole::Mcp);
    }
}
