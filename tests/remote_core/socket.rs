/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::thread;
use std::time::Duration;

use lightkeeper::configuration::Configuration;
use lightkeeper::file_handler;
use lightkeeper::remote_core::protocol::{
    protocol_version, read_message, write_message, ClientMessage, RemoteErrorCode, ServerMessage,
    PROTOCOL_MAJOR, PROTOCOL_VERSION,
};
use lightkeeper::remote_core::server::{self, CoreListener};
use lightkeeper::remote_core::session_role::SessionRole;
use lightkeeper::remote_core::socket::{self, DATA_DIR_MODE, SOCKET_FILE_MODE};

#[test]
fn prepare_socket_path_sets_data_dir_mode() {
    let dir = crate::unique_target_dir("core-sock-dir");
    let socket_path = dir.join("nested").join("core.sock");

    socket::prepare_socket_path(&socket_path).unwrap();

    let parent = socket_path.parent().unwrap();
    let mode = fs::metadata(parent).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, DATA_DIR_MODE);
}

#[test]
fn remove_stale_socket_rejects_regular_file() {
    let dir = crate::unique_target_dir("core-sock-file");
    let path = dir.join("not-a-socket");
    fs::write(&path, b"nope").unwrap();

    let error = socket::remove_stale_socket(&path).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
}

#[test]
fn bind_sets_socket_file_mode() {
    let dir = crate::unique_target_dir("core-sock-bind");
    let socket_path = dir.join("core.sock");
    socket::prepare_socket_path(&socket_path).unwrap();
    let _listener = socket::bind_listener(&socket_path, socket::SOCKET_FILE_MODE).unwrap();

    let mode = fs::metadata(&socket_path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, SOCKET_FILE_MODE);
}

#[test]
fn verify_peer_uid_accepts_same_uid() {
    let dir = crate::unique_target_dir("core-sock-peercred");
    let socket_path = dir.join("core.sock");
    socket::prepare_socket_path(&socket_path).unwrap();
    let listener = socket::bind_listener(&socket_path, socket::SOCKET_FILE_MODE).unwrap();

    let connect_path = socket_path.clone();
    let client = thread::spawn(move || UnixStream::connect(&connect_path).unwrap());

    let (server_stream, _) = listener.accept().unwrap();
    socket::verify_peer_uid(&server_stream).unwrap();
    drop(client.join().unwrap());
}

#[test]
fn read_peer_identity_reports_local_unix_peer() {
    let dir = crate::unique_target_dir("core-sock-peer-identity");
    let socket_path = dir.join("core.sock");
    socket::prepare_socket_path(&socket_path).unwrap();
    let listener = socket::bind_listener(&socket_path, socket::SOCKET_FILE_MODE).unwrap();

    let connect_path = socket_path.clone();
    let client = thread::spawn(move || UnixStream::connect(&connect_path).unwrap());

    let (server_stream, _) = listener.accept().unwrap();
    let identity = socket::read_peer_identity(&server_stream);
    drop(client.join().unwrap());

    #[cfg(target_os = "linux")]
    {
        assert_eq!(identity.uid, Some(file_handler::effective_uid().unwrap()));
        assert!(identity.pid.is_some_and(|pid| pid > 0));
        assert!(identity.peer.as_ref().is_some_and(|peer| !peer.is_empty()));
        assert_eq!(identity.ssh_client, None);
        let suffix = identity.log_suffix();
        assert!(suffix.contains("uid="));
        assert!(suffix.contains("pid="));
        assert!(suffix.contains("peer="));
        assert!(!suffix.contains("ssh_client="));
    }
    #[cfg(not(target_os = "linux"))]
    {
        assert_eq!(identity, socket::PeerIdentity::default());
    }
}

#[test]
fn second_client_is_accepted_while_first_is_connected() {
    let _ = env_logger::Builder::from_default_env().is_test(true).try_init();

    let socket_dir = crate::unique_target_dir("core-server-sock");
    let socket_path = socket_dir.join("core.sock");
    let listener = CoreListener::bind(socket_path.clone()).unwrap();
    let slots = listener.client_slots();

    let connect_path = socket_path.clone();
    let first_client = thread::spawn(move || {
        let stream = UnixStream::connect(&connect_path).unwrap();
        // Keep the connection open until the test releases the claim.
        thread::park();
        drop(stream);
    });

    let first = listener.recv().unwrap().unwrap();
    assert_eq!(slots.active_count(SessionRole::Full), 1);

    let second_path = socket_path.clone();
    let second_client = thread::spawn(move || UnixStream::connect(second_path).unwrap());
    let second = listener.recv().unwrap().unwrap();
    let _second = second_client.join().unwrap();
    assert_eq!(slots.active_count(SessionRole::Full), 2);

    drop(first);
    drop(second);
    listener.release_session_claim();
    listener.release_session_claim();
    first_client.thread().unpark();
    first_client.join().unwrap();
    drop(listener);
}

#[test]
fn failed_handshake_releases_session_claim() {
    let _ = env_logger::Builder::from_default_env().is_test(true).try_init();

    let socket_dir = crate::unique_target_dir("core-handshake-release");
    let socket_path = socket_dir.join("core.sock");
    let listener = CoreListener::bind(socket_path.clone()).unwrap();

    let config_dir = crate::unique_target_dir("core-handshake-config");
    let config_dir_str = config_dir.to_string_lossy().to_string();
    Configuration::write_initial_config(&config_dir).unwrap();
    let (main_config, hosts, _groups) = Configuration::read(&config_dir_str).unwrap();
    let mut runtime = crate::test_core_runtime(&main_config, &hosts, config_dir_str);

    let connect_path = socket_path.clone();
    let bad_client = thread::spawn(move || {
        let mut stream = UnixStream::connect(&connect_path).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        write_message(
            &mut stream,
            &ClientMessage::Connect {
                protocol_version: PROTOCOL_VERSION.wrapping_add(1),
            },
        )
        .unwrap();

        match read_message::<ServerMessage, _>(&mut stream).unwrap() {
            ServerMessage::Error { code, .. } => assert_eq!(code, RemoteErrorCode::UnsupportedVersion),
            _ => panic!("expected unsupported version error"),
        }
    });

    let incoming = listener.recv().unwrap().unwrap();
    assert_eq!(
        listener.client_slots().active_count(SessionRole::Full),
        1,
        "accept thread should claim a slot before handoff"
    );

    server::run_claimed_remote_client_session(incoming.stream, &mut runtime, &listener.client_slots())
        .unwrap();
    bad_client.join().unwrap();

    assert_eq!(
        listener.client_slots().active_count(SessionRole::Full),
        0,
        "failed handshake must release the session slot"
    );

    let connect_path = socket_path.clone();
    let second_client = thread::spawn(move || UnixStream::connect(&connect_path).unwrap());
    let accepted = listener.recv().unwrap().unwrap();
    second_client.join().unwrap();
    assert_eq!(
        listener.client_slots().active_count(SessionRole::Full),
        1,
        "a new client should be able to claim after recovery"
    );
    drop(accepted);
    listener.release_session_claim();
    drop(listener);
}

#[test]
fn older_major_client_is_rejected() {
    let _ = env_logger::Builder::from_default_env().is_test(true).try_init();

    let socket_dir = crate::unique_target_dir("core-handshake-older-major");
    let socket_path = socket_dir.join("core.sock");
    let listener = CoreListener::bind(socket_path.clone()).unwrap();

    let config_dir = crate::unique_target_dir("core-handshake-older-config");
    let config_dir_str = config_dir.to_string_lossy().to_string();
    Configuration::write_initial_config(&config_dir).unwrap();
    let (main_config, hosts, _groups) = Configuration::read(&config_dir_str).unwrap();
    let mut runtime = crate::test_core_runtime(&main_config, &hosts, config_dir_str);

    let older = protocol_version(PROTOCOL_MAJOR - 1, 26);

    let connect_path = socket_path.clone();
    let client = thread::spawn(move || {
        let mut stream = UnixStream::connect(&connect_path).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        write_message(
            &mut stream,
            &ClientMessage::Connect {
                protocol_version: older,
            },
        )
        .unwrap();

        match read_message::<ServerMessage, _>(&mut stream).unwrap() {
            ServerMessage::Error { code, .. } => {
                assert_eq!(code, RemoteErrorCode::UnsupportedVersion);
            }
            _ => panic!("expected UnsupportedVersion"),
        }
    });

    let incoming = listener.recv().unwrap().unwrap();
    server::run_claimed_remote_client_session(incoming.stream, &mut runtime, &listener.client_slots())
        .unwrap();
    client.join().unwrap();
    drop(listener);
}
