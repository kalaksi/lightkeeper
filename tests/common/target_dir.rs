/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::cell::{Cell, RefCell};
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

/// Creates a unique directory under the crate `target/` dir. Left for cargo clean.
pub fn unique_target_dir(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join(format!(
        "lk-{}-{}-{}",
        prefix,
        std::process::id(),
        nanos
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Serializes process-wide env overrides. Nested guards on the same thread reuse the lock.
static ENV_MUTEX: Mutex<()> = Mutex::new(());

thread_local! {
    static ENV_MUTEX_GUARD: RefCell<Option<MutexGuard<'static, ()>>> = const { RefCell::new(None) };
    static ENV_MUTEX_DEPTH: Cell<usize> = const { Cell::new(0) };
}

struct EnvMutexGuard;

impl EnvMutexGuard {
    fn acquire() -> Self {
        ENV_MUTEX_DEPTH.with(|depth| {
            if depth.get() == 0 {
                let guard = ENV_MUTEX.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                ENV_MUTEX_GUARD.with(|slot| {
                    *slot.borrow_mut() = Some(guard);
                });
            }
            depth.set(depth.get() + 1);
        });
        Self
    }
}

impl Drop for EnvMutexGuard {
    fn drop(&mut self) {
        ENV_MUTEX_DEPTH.with(|depth| {
            let next = depth.get().saturating_sub(1);
            depth.set(next);
            if next == 0 {
                ENV_MUTEX_GUARD.with(|slot| {
                    slot.borrow_mut().take();
                });
            }
        });
    }
}

/// Restores a process environment variable when dropped. Does not delete any paths.
pub struct EnvVarGuard {
    key: &'static str,
    previous: Option<OsString>,
    _lock: EnvMutexGuard,
}

impl EnvVarGuard {
    pub fn set(key: &'static str, value: impl AsRef<OsStr>) -> Self {
        let lock = EnvMutexGuard::acquire();
        let previous = env::var_os(key);
        // SAFETY: EnvMutexGuard serializes env writers for the override lifetime.
        unsafe {
            env::set_var(key, value);
        }
        Self { key, previous, _lock: lock }
    }

    pub fn remove(key: &'static str) -> Self {
        let lock = EnvMutexGuard::acquire();
        let previous = env::var_os(key);
        // SAFETY: same as set(); restores prior process state for this key on drop.
        unsafe {
            env::remove_var(key);
        }
        Self { key, previous, _lock: lock }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        // SAFETY: paired with set(); restores prior process state for this key only.
        unsafe {
            match &self.previous {
                Some(value) => env::set_var(self.key, value),
                None => env::remove_var(self.key),
            }
        }
    }
}

/// Points `XDG_CACHE_HOME` at a unique `target/` dir so cache writes stay out of `$HOME`.
pub fn redirect_xdg_cache_home() -> EnvVarGuard {
    let dir = unique_target_dir("xdg-cache");
    EnvVarGuard::set("XDG_CACHE_HOME", &dir)
}

/// Points `XDG_CONFIG_HOME` at a unique `target/` dir so config writes stay out of `$HOME`.
pub fn redirect_xdg_config_home() -> EnvVarGuard {
    let dir = unique_target_dir("xdg-config");
    fs::create_dir_all(dir.join("lightkeeper")).unwrap();
    EnvVarGuard::set("XDG_CONFIG_HOME", &dir)
}
