/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::os::unix::net::UnixStream;
use std::thread;
use std::time::Duration;

use lightkeeper::configuration::Configuration;
use lightkeeper::remote_core::protocol::{
    read_message, write_message, ClientMessage, RemoteErrorCode, ServerMessage, PROTOCOL_VERSION,
};
use lightkeeper::remote_core::server::{self, CoreListener};

fn wait_for_connect_reply(stream: &mut UnixStream) -> ServerMessage {
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    loop {
        match read_message::<ServerMessage, _>(stream).unwrap() {
            message @ ServerMessage::Connect { .. } => return message,
            ServerMessage::InitialState(_) | ServerMessage::Timers { .. } | ServerMessage::HostUpdate(_) => {}
            other => panic!("unexpected message before Connect: {:?}", std::mem::discriminant(&other)),
        }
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
        write_message(
            &mut client1,
            &ClientMessage::Connect {
                protocol_version: PROTOCOL_VERSION,
            },
        )
        .unwrap();
        assert!(matches!(wait_for_connect_reply(&mut client1), ServerMessage::Connect { .. }));

        write_message(
            &mut client2,
            &ClientMessage::Connect {
                protocol_version: PROTOCOL_VERSION,
            },
        )
        .unwrap();
        assert!(matches!(wait_for_connect_reply(&mut client2), ServerMessage::Connect { .. }));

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
        assert_eq!(slots.active_count(), index + 1);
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
    assert_eq!(slots.active_count(), lightkeeper::remote_core::session_registry::MAX_GUI_CLIENTS);

    drop(held);
    for _ in 0..lightkeeper::remote_core::session_registry::MAX_GUI_CLIENTS {
        listener.release_session_claim();
    }
    drop(listener);
}
