/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::HashMap;
use std::sync::Arc;

#[cfg(feature = "native")]
use keyring::Entry;
#[cfg(feature = "native")]
use keyring::Error as KeyringError;

#[cfg(feature = "flatpak")]
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use crate::error::LkError;
#[cfg(any(feature = "native", feature = "flatpak"))]
use crate::utils::strip_unprintable;

/// Plaintext secret value wiped on drop.
pub type Secret = Zeroizing<String>;

#[cfg(any(feature = "native", feature = "flatpak"))]
const SERVICE_NAME: &str = "lightkeeper";

/// UI / config identifier for the OS keyring secrets backend.
pub const KEYRING_BACKEND: &str = "keyring";
/// UI / config identifier for the encrypted file secrets backend.
pub const SECRETSFILE_BACKEND: &str = "secretsfile";
/// UI / config identifier for plaintext secrets (stored in config as-is).
pub const PLAINTEXT_BACKEND: &str = "plaintext";

pub const NATIVE_KEYRING_PREFIX: &str = "keyring:";
pub const PORTAL_KEYRING_PREFIX: &str = "pkeyring:";
pub const SECRETSFILE_PREFIX: &str = "secretsfile:";

#[cfg(feature = "native")]
pub const KEYRING_PREFIX: &str = NATIVE_KEYRING_PREFIX;
#[cfg(feature = "flatpak")]
pub const KEYRING_PREFIX: &str = PORTAL_KEYRING_PREFIX;
#[cfg(not(any(feature = "native", feature = "flatpak")))]
pub const KEYRING_PREFIX: &str = NATIVE_KEYRING_PREFIX;

const ALL_SECRET_PREFIXES: &[&str] = &[NATIVE_KEYRING_PREFIX, PORTAL_KEYRING_PREFIX, SECRETSFILE_PREFIX];

#[cfg(feature = "flatpak")]
static TOKIO_RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
#[cfg(feature = "flatpak")]
static OO7_KEYRING: OnceLock<oo7::Keyring> = OnceLock::new();

#[cfg(feature = "flatpak")]
fn runtime() -> &'static tokio::runtime::Runtime {
    TOKIO_RUNTIME.get_or_init(|| {
        tokio::runtime::Runtime::new().expect("Failed to create tokio runtime")
    })
}

#[cfg(feature = "flatpak")]
fn keyring() -> &'static oo7::Keyring {
    OO7_KEYRING.get_or_init(|| {
        runtime().block_on(async {
            oo7::Keyring::new().await.expect("Failed to initialize oo7 keyring")
        })
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, strum::Display)]
pub enum SecretStoreStatus {
    /// Key is missing while a store may still exist; re-init backs the store up and starts fresh.
    NoKey,
    Unlocked,
    UnlockedWithPassphrase,
    Locked,
    /// No key or store yet; ready for first-time setup.
    Uninitialized,
}

/// Passphrase methods may block for a while (KDF), so don't call them from the UI thread.
pub trait SecretStore: Send + Sync {
    fn get(&self, key: &str) -> Result<Option<Secret>, LkError>;
    fn set(&self, key: &str, value: &str) -> Result<(), LkError>;
    fn delete(&self, key: &str) -> Result<(), LkError>;

    /// Prefix written into config for secrets held by this store (e.g. `keyring:` / `secretsfile:`).
    fn identifier_prefix(&self) -> &'static str;

    fn status(&self) -> Result<SecretStoreStatus, LkError> {
        Ok(SecretStoreStatus::Unlocked)
    }

    /// Creates a new key. Empty passphrase stores it unencrypted.
    fn initialize_store(&self, _passphrase: &str) -> Result<(), LkError> {
        Ok(())
    }

    fn unlock_store(&self, _passphrase: &str) -> Result<(), LkError> {
        Ok(())
    }

    fn protect_store(&self, _passphrase: &str) -> Result<(), LkError> {
        Err(LkError::other("Not supported"))
    }

    fn change_store_passphrase(&self, _old_passphrase: &str, _new_passphrase: &str) -> Result<(), LkError> {
        Err(LkError::other("Not supported"))
    }

    fn unprotect_store(&self, _passphrase: &str) -> Result<(), LkError> {
        Err(LkError::other("Not supported"))
    }
}

/// Empty `new_passphrase` removes protection, or initializes without one. `current_passphrase` is ignored if
/// the store is not passphrase-protected yet. May block on the KDF.
pub fn set_store_passphrase(store: &dyn SecretStore, current_passphrase: &str, new_passphrase: &str) -> Result<(), LkError> {
    match (store.status()?, new_passphrase.is_empty()) {
        (SecretStoreStatus::Uninitialized | SecretStoreStatus::NoKey, _) => store.initialize_store(new_passphrase),
        (SecretStoreStatus::UnlockedWithPassphrase, true) => store.unprotect_store(current_passphrase),
        (SecretStoreStatus::UnlockedWithPassphrase, false) => {
            store.change_store_passphrase(current_passphrase, new_passphrase)
        }
        (SecretStoreStatus::Unlocked, false) => store.protect_store(new_passphrase),
        (SecretStoreStatus::Locked, _) => Err(LkError::other("Secret store is locked")),
        (_, true) => Err(LkError::other("Secret store is not password-protected")),
    }
}

pub struct KeyringSecretStore;

impl SecretStore for KeyringSecretStore {
    fn identifier_prefix(&self) -> &'static str {
        KEYRING_PREFIX
    }

    #[cfg(feature = "native")]
    fn get(&self, key: &str) -> Result<Option<Secret>, LkError> {
        let entry = Entry::new(SERVICE_NAME, key)?;
        match entry.get_password() {
            Ok(mut value) => {
                let cleaned = Secret::new(strip_unprintable(&value));
                value.zeroize();
                Ok(Some(cleaned))
            }
            Err(KeyringError::NoEntry) => {
                log::warn!("Secret not found in keyring: {}", key);
                Ok(None)
            },
            Err(e) => Err(e.into()),
        }
    }

    #[cfg(feature = "flatpak")]
    fn get(&self, key: &str) -> Result<Option<Secret>, LkError> {
        let attributes = [("service", SERVICE_NAME), ("key", key)];
        let items = runtime().block_on(keyring().search_items(&attributes))?;
        match items.first() {
            Some(item) => {
                let secret = runtime().block_on(item.secret())?;
                let mut value = match &secret {
                    oo7::Secret::Text(text) => text.clone(),
                    oo7::Secret::Blob(bytes) => String::from_utf8_lossy(bytes).to_string(),
                };
                let cleaned = Secret::new(strip_unprintable(&value));
                value.zeroize();
                Ok(Some(cleaned))
            }
            None => {
                log::warn!("Secret not found in keyring: {}", key);
                Ok(None)
            }
        }
    }

    #[cfg(feature = "native")]
    fn set(&self, key: &str, value: &str) -> Result<(), LkError> {
        let value = strip_unprintable(value);
        let entry = Entry::new(SERVICE_NAME, key)?;
        entry.set_password(&value)?;
        let label = format!("lightkeeper/{}", key);
        let attrs = HashMap::from([("application", "lightkeeper"), ("label", label.as_str())]);
        entry.update_attributes(&attrs)?;
        Ok(())
    }

    #[cfg(feature = "flatpak")]
    fn set(&self, key: &str, value: &str) -> Result<(), LkError> {
        let value = strip_unprintable(value);
        let label = format!("lightkeeper/{}", key);
        let attributes = [("service", SERVICE_NAME), ("key", key)];
        runtime().block_on(keyring().create_item(&label, &attributes, oo7::Secret::text(&value), true))?;
        Ok(())
    }

    #[cfg(feature = "native")]
    fn delete(&self, key: &str) -> Result<(), LkError> {
        let entry = Entry::new(SERVICE_NAME, key)?;
        match entry.delete_credential() {
            Ok(()) | Err(KeyringError::NoEntry) => Ok(()),
            Err(error) => {
                log::warn!("Failed to remove keyring secret for {}: {}", key, error);
                Err(error.into())
            }
        }
    }

    #[cfg(feature = "flatpak")]
    fn delete(&self, key: &str) -> Result<(), LkError> {
        let attributes = [("service", SERVICE_NAME), ("key", key)];
        runtime().block_on(keyring().delete(&attributes))?;
        Ok(())
    }

    #[cfg(not(any(feature = "native", feature = "flatpak")))]
    fn get(&self, _key: &str) -> Result<Option<Secret>, LkError> {
        Err(LkError::other("Keyring support is not enabled in this build"))
    }

    #[cfg(not(any(feature = "native", feature = "flatpak")))]
    fn set(&self, _key: &str, _value: &str) -> Result<(), LkError> {
        Err(LkError::other("Keyring support is not enabled in this build"))
    }

    #[cfg(not(any(feature = "native", feature = "flatpak")))]
    fn delete(&self, _key: &str) -> Result<(), LkError> {
        Err(LkError::other("Keyring support is not enabled in this build"))
    }
}

/// Cached reads against a [`SecretStore`].
pub struct SecretsManager {
    store: Arc<dyn SecretStore>,
    cache: HashMap<String, Option<Secret>>,
}

impl SecretsManager {
    pub fn new(store: Arc<dyn SecretStore>) -> Self {
        SecretsManager {
            store,
            cache: HashMap::new(),
        }
    }

    pub fn get(&mut self, key: &str) -> Result<Option<Secret>, LkError> {
        if let Some(cached) = self.cache.get(key) {
            return Ok(cached.clone());
        }

        let value = self.store.get(key)?;
        self.cache.insert(key.to_string(), value.clone());
        Ok(value)
    }
}

impl Drop for SecretsManager {
    fn drop(&mut self) {
        self.cache.values_mut().flatten().for_each(|value| value.zeroize());
    }
}

/// Returns [`KEYRING_BACKEND`], [`SECRETSFILE_BACKEND`], or [`PLAINTEXT_BACKEND`] for a config secret value.
/// Empty / non-prefixed values are plaintext; UI defaults for unset secrets come from supported backends.
pub fn detect_secret_backend(value: &str) -> &'static str {
    if value.starts_with(SECRETSFILE_PREFIX) {
        SECRETSFILE_BACKEND
    }
    else if value.starts_with(NATIVE_KEYRING_PREFIX) || value.starts_with(PORTAL_KEYRING_PREFIX) {
        KEYRING_BACKEND
    }
    else {
        PLAINTEXT_BACKEND
    }
}

pub fn is_stored_secrets_backend(backend: &str) -> bool {
    backend == KEYRING_BACKEND || backend == SECRETSFILE_BACKEND
}

/// True if `value` is a placeholder of some other secrets backend than the active one.
pub fn uses_inactive_backend(value: &str, active_prefix: &str) -> bool {
    ALL_SECRET_PREFIXES.iter().any(|prefix| *prefix != active_prefix && value.starts_with(prefix))
}

/// Keyring key for placeholder "keyring:SOURCE_ID". Works for any module and setting.
/// source_id is "group:<id>" or "host:<id>".
pub fn secret_lookup_key(connector_id: &str, source_id: &str, setting_key: &str) -> String {
    format!("{}:{}:{}", connector_id, source_id, setting_key)
}

#[cfg(feature = "native")]
impl From<KeyringError> for LkError {
    fn from(e: KeyringError) -> Self {
        LkError::other(e.to_string())
    }
}

#[cfg(feature = "flatpak")]
impl From<oo7::Error> for LkError {
    fn from(e: oo7::Error) -> Self {
        LkError::other(e.to_string())
    }
}
