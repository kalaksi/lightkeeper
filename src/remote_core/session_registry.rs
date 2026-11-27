/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::HashMap;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use crate::remote_core::session::RemoteSession;
use crate::remote_core::session_role::SessionRole;

pub const MAX_GUI_CLIENTS: usize = 8;

/// Bounded concurrent GUI client counter (`AtomicUsize` + CAS up to `MAX_GUI_CLIENTS`).
pub struct ClientSlots {
    active: AtomicUsize,
}

impl ClientSlots {
    pub fn new() -> Self {
        Self {
            active: AtomicUsize::new(0),
        }
    }

    pub fn try_acquire(&self) -> bool {
        let mut current = self.active.load(Ordering::SeqCst);
        loop {
            if current >= MAX_GUI_CLIENTS {
                return false;
            }
            match self
                .active
                .compare_exchange_weak(current, current + 1, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => return true,
                Err(seen) => current = seen,
            }
        }
    }

    pub fn release(&self) {
        self.active.fetch_sub(1, Ordering::SeqCst);
    }

    pub fn active_count(&self) -> usize {
        self.active.load(Ordering::SeqCst)
    }
}

pub struct RegisteredSession {
    pub session: RemoteSession,
    /// Clone used to force-disconnect on shutdown or drop-for-slow-client.
    pub shutdown_stream: UnixStream,
    /// Exactly one GUI should be writable; others are read-only observers.
    pub writable: bool,
    /// Client dialect echoed at Connect (major.minor compatibility).
    pub negotiated_version: u16,
    pub role: SessionRole,
}

pub struct SessionRegistry {
    next_client_id: u64,
    sessions: HashMap<u64, RegisteredSession>,
    /// invocation_id / chart request_id -> client_id
    pub ownership: HashMap<u64, u64>,
}

impl SessionRegistry {
    pub fn new() -> Self {
        Self {
            next_client_id: 1,
            sessions: HashMap::new(),
            ownership: HashMap::new(),
        }
    }

    pub fn insert(&mut self, registered: RegisteredSession) -> u64 {
        let client_id = self.next_client_id;
        self.next_client_id = self.next_client_id.wrapping_add(1).max(1);
        self.sessions.insert(client_id, registered);
        client_id
    }

    pub fn remove(&mut self, client_id: u64) -> Option<RegisteredSession> {
        self.ownership.retain(|_, owner| *owner != client_id);
        self.sessions.remove(&client_id)
    }

    /// Removes the session without clearing ownership (message handler still needs the map).
    pub fn remove_session_keeping_ownership(&mut self, client_id: u64) -> Option<RegisteredSession> {
        self.sessions.remove(&client_id)
    }

    pub fn reinsert(&mut self, client_id: u64, registered: RegisteredSession) {
        self.sessions.insert(client_id, registered);
    }

    pub fn get(&self, client_id: u64) -> Option<&RegisteredSession> {
        self.sessions.get(&client_id)
    }

    pub fn get_mut(&mut self, client_id: u64) -> Option<&mut RegisteredSession> {
        self.sessions.get_mut(&client_id)
    }

    pub fn sessions(&self) -> impl Iterator<Item = (&u64, &RegisteredSession)> {
        self.sessions.iter()
    }

    pub fn client_ids(&self) -> Vec<u64> {
        self.sessions.keys().copied().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty()
    }

    pub fn has_writable_session(&self) -> bool {
        self.sessions.values().any(|session| session.writable)
    }

    /// Lowest client id among writable sessions (stable fallback for unowned confirmations).
    pub fn writable_client_id(&self) -> Option<u64> {
        self.sessions
            .iter()
            .filter(|(_, session)| session.writable)
            .map(|(client_id, _)| *client_id)
            .min()
    }
}

/// Releases a slot when dropped (failed handshake or session end).
pub struct SlotGuard {
    slots: Arc<ClientSlots>,
    armed: bool,
}

impl SlotGuard {
    pub fn armed(slots: Arc<ClientSlots>) -> Self {
        Self { slots, armed: true }
    }

    pub fn unarmed(slots: Arc<ClientSlots>) -> Self {
        Self { slots, armed: false }
    }

    pub fn arm(&mut self) {
        self.armed = true;
    }
}

impl Drop for SlotGuard {
    fn drop(&mut self) {
        if self.armed {
            self.slots.release();
        }
    }
}
