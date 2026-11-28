/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::fmt::Display;

use crate::secrets_manager::SecretStoreStatus;

/// Runtime connection lifecycle for the desktop to remote core host link.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CoreConnectionState {
    #[default]
    Disconnected,
    ConnectingSsh,
    Handshaking,
    Connected,
    Failed,
}

impl Display for CoreConnectionState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CoreConnectionState::Disconnected => write!(f, "disconnected"),
            CoreConnectionState::ConnectingSsh => write!(f, "connecting_ssh"),
            CoreConnectionState::Handshaking => write!(f, "handshaking"),
            CoreConnectionState::Connected => write!(f, "connected"),
            CoreConnectionState::Failed => write!(f, "failed"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct CoreConnectionStatus {
    pub state: CoreConnectionState,
    /// Last actionable transport or handshake error for the UI.
    pub last_error: Option<String>,
    /// No compatible protocol major/minor overlap (after desktop downgrade attempts).
    pub version_mismatch: bool,
    /// Received in handshake and secret store action results.
    pub secret_store_status: Option<SecretStoreStatus>,
    /// False when this desktop is a read-only observer on a multi-client core.
    /// Defaults to true until `SessionAccess` says otherwise (or on older cores).
    pub writable: bool,
}

impl Default for CoreConnectionStatus {
    fn default() -> Self {
        Self {
            state: CoreConnectionState::default(),
            last_error: None,
            version_mismatch: false,
            secret_store_status: None,
            writable: true,
        }
    }
}

impl CoreConnectionStatus {
    pub fn set_state(&mut self, state: CoreConnectionState) {
        self.state = state;
        match state {
            CoreConnectionState::Connected => {
                self.last_error = None;
                self.version_mismatch = false;
            }
            CoreConnectionState::Disconnected => {
                self.last_error = None;
                self.version_mismatch = false;
                self.secret_store_status = None;
                self.writable = false;
            }
            CoreConnectionState::Failed => {}
            _ => {}
        }
    }

    pub fn set_failed(&mut self, message: impl Into<String>) {
        self.state = CoreConnectionState::Failed;
        self.last_error = Some(message.into());
        self.version_mismatch = false;
        self.secret_store_status = None;
        self.writable = false;
    }
}
