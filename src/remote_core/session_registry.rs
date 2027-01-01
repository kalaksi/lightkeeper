/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::{HashMap, VecDeque};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

use crate::remote_core::session::RemoteSession;
use crate::remote_core::session_role::SessionRole;

pub const MAX_GUI_CLIENTS: usize = 8;
pub const MAX_MCP_CLIENTS: usize = 8;

/// Per-role concurrent client counters (GUI and MCP do not share a limit).
pub struct ClientSlots {
    gui: AtomicUsize,
    mcp: AtomicUsize,
}

impl ClientSlots {
    pub fn new() -> Self {
        Self {
            gui: AtomicUsize::new(0),
            mcp: AtomicUsize::new(0),
        }
    }

    fn counter(&self, role: SessionRole) -> &AtomicUsize {
        match role {
            SessionRole::Full => &self.gui,
            SessionRole::Mcp => &self.mcp,
        }
    }

    fn limit(role: SessionRole) -> usize {
        match role {
            SessionRole::Full => MAX_GUI_CLIENTS,
            SessionRole::Mcp => MAX_MCP_CLIENTS,
        }
    }

    pub fn try_acquire(&self, role: SessionRole) -> bool {
        let limit = Self::limit(role);
        let active = self.counter(role);
        let mut current = active.load(Ordering::SeqCst);
        loop {
            if current >= limit {
                return false;
            }
            match active.compare_exchange_weak(current, current + 1, Ordering::SeqCst, Ordering::SeqCst) {
                Ok(_) => return true,
                Err(seen) => current = seen,
            }
        }
    }

    pub fn release(&self, role: SessionRole) {
        self.counter(role).fetch_sub(1, Ordering::SeqCst);
    }

    pub fn active_count(&self, role: SessionRole) -> usize {
        self.counter(role).load(Ordering::SeqCst)
    }
}

pub struct RegisteredSession {
    pub session: RemoteSession,
    /// Clone used to force-disconnect on shutdown or drop-for-slow-client.
    pub shutdown_stream: UnixStream,
    /// Exactly one GUI holds config write access; others may observe, refresh, execute, interrupt, and unlock.
    pub writable: bool,
    /// Client dialect echoed at Connect (major.minor compatibility).
    pub negotiated_version: u16,
    pub role: SessionRole,
    /// Times of recent execute and refresh requests, used for MCP rate limiting.
    pub recent_actions: VecDeque<Instant>,
    /// Kernel/SSH origin captured at admit, printed on connect and disconnect.
    pub origin: String,
}

pub struct SessionRegistry {
    next_client_id: u64,
    sessions: HashMap<u64, RegisteredSession>,
    /// Monitor / command invocation_id -> client_id (not lmserver chart ids).
    pub invocation_ownership: HashMap<u64, u64>,
    /// lmserver chart / metrics request_id -> client_id (separate namespace from invocations).
    pub chart_ownership: HashMap<u64, u64>,
}

impl SessionRegistry {
    pub fn new() -> Self {
        Self {
            next_client_id: 1,
            sessions: HashMap::new(),
            invocation_ownership: HashMap::new(),
            chart_ownership: HashMap::new(),
        }
    }

    pub fn insert(&mut self, registered: RegisteredSession) -> u64 {
        let client_id = self.next_client_id;
        self.next_client_id = self.next_client_id.wrapping_add(1).max(1);
        self.sessions.insert(client_id, registered);
        client_id
    }

    pub fn remove(&mut self, client_id: u64) -> Option<RegisteredSession> {
        self.clear_ownership_for(client_id);
        self.sessions.remove(&client_id)
    }

    pub fn clear_ownership_for(&mut self, client_id: u64) {
        self.invocation_ownership.retain(|_, owner| *owner != client_id);
        self.chart_ownership.retain(|_, owner| *owner != client_id);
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
    role: SessionRole,
    armed: bool,
}

impl SlotGuard {
    pub fn armed(slots: Arc<ClientSlots>, role: SessionRole) -> Self {
        Self { slots, role, armed: true }
    }

    pub fn unarmed(slots: Arc<ClientSlots>, role: SessionRole) -> Self {
        Self { slots, role, armed: false }
    }

    pub fn arm(&mut self) {
        self.armed = true;
    }
}

impl Drop for SlotGuard {
    fn drop(&mut self) {
        if self.armed {
            self.slots.release(self.role);
        }
    }
}
