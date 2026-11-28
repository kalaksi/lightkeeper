/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::os::unix::net::UnixStream;
use std::thread;
use std::time::Duration;

use lightkeeper::remote_core::protocol::ServerMessage;
use lightkeeper::remote_core::session::RemoteSession;

fn timers_update() -> ServerMessage {
    ServerMessage::Timers {
        hosts_secs_left: 1,
        certs_secs_left: 1,
    }
}

#[test]
fn full_update_queue_disconnects_only_that_session() {
    let (client_slow, server_slow) = UnixStream::pair().unwrap();
    let (client_ok, server_ok) = UnixStream::pair().unwrap();
    // Drop the slow client's socket so the writer exits; the outbox still accepts until the cap.
    drop(client_slow);
    let _client_ok = client_ok;

    let slow = RemoteSession::new(server_slow);
    let ok = RemoteSession::new(server_ok);
    thread::sleep(Duration::from_millis(50));

    let mut slow_disconnected = false;
    for _ in 0..10_000 {
        if slow.send_update(timers_update()).is_err() {
            slow_disconnected = true;
            break;
        }
    }
    assert!(slow_disconnected, "slow session should disconnect after the update queue fills");
    ok.send_update(timers_update()).unwrap();
}
