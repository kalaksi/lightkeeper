/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::file_handler;

const LRL_URL: &str = "https://raw.githubusercontent.com/kalaksi/lmserver-dist/main/lrl.txt";
const LRL_SIG_URL: &str = "https://raw.githubusercontent.com/kalaksi/lmserver-dist/main/lrl.txt.sig";
const CACHE_META: &str = "lrl-cache.yml";
const CACHE_LIST: &str = "lrl.txt";
const CACHE_SIG: &str = "lrl.txt.sig";
const MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Serialize, Deserialize, Default)]
struct CacheMeta {
    checked_at: u64,
}

/// Returns cached `(list, signature)` when both files exist.
pub fn load_cache() -> Option<(Vec<u8>, Vec<u8>)> {
    let dir = cache_dir();
    let list = fs::read(dir.join(CACHE_LIST)).ok()?;
    let signature = fs::read(dir.join(CACHE_SIG)).ok()?;
    if list.is_empty() || signature.is_empty() {
        return None;
    }
    Some((list, signature))
}

/// Fetches from the network when the cache is stale or missing.
/// On success returns the list (and stores it when possible). Failures do not update `checked_at`.
pub fn fetch_if_stale() -> Option<(Vec<u8>, Vec<u8>)> {
    if cache_is_fresh() {
        return load_cache();
    }
    fetch_and_store()
}

fn cache_is_fresh() -> bool {
    let path = cache_dir().join(CACHE_META);
    let Ok(contents) = fs::read_to_string(&path)
    else {
        return false;
    };
    let Ok(meta) = serde_yaml::from_str::<CacheMeta>(&contents)
    else {
        return false;
    };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    now.saturating_sub(meta.checked_at) < MAX_AGE.as_secs()
}

fn fetch_and_store() -> Option<(Vec<u8>, Vec<u8>)> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(3)))
        .build()
        .new_agent();

    let list = fetch_bytes(&agent, LRL_URL).filter(|bytes| !bytes.is_empty())?;
    let signature = fetch_bytes(&agent, LRL_SIG_URL).filter(|bytes| !bytes.is_empty())?;

    if write_cache(&list, &signature).is_ok() {
        touch_checked_at();
    }
    Some((list, signature))
}

fn write_cache(list: &[u8], signature: &[u8]) -> std::io::Result<()> {
    let dir = cache_dir();
    fs::create_dir_all(&dir)?;
    let list_tmp = dir.join(format!("{}.tmp", CACHE_LIST));
    let sig_tmp = dir.join(format!("{}.tmp", CACHE_SIG));
    fs::write(&list_tmp, list)?;
    fs::write(&sig_tmp, signature)?;
    // lmserver verifies the pair; a crash between renames yields a rejected list, not a silent mismatch.
    fs::rename(&list_tmp, dir.join(CACHE_LIST))?;
    fs::rename(&sig_tmp, dir.join(CACHE_SIG))?;
    Ok(())
}

fn fetch_bytes(agent: &ureq::Agent, url: &str) -> Option<Vec<u8>> {
    let mut response = match agent
        .get(url)
        .header("User-Agent", concat!("Lightkeeper/", env!("CARGO_PKG_VERSION")))
        .call()
    {
        Ok(response) => response,
        Err(error) => {
            log::debug!("LRL request failed: {}", error);
            return None;
        }
    };

    if response.status().as_u16() != 200 {
        log::debug!("LRL HTTP status: {}", response.status());
        return None;
    }

    let mut body = Vec::new();
    if let Err(error) = response.body_mut().as_reader().read_to_end(&mut body) {
        log::debug!("LRL body read failed: {}", error);
        return None;
    }
    Some(body)
}

fn touch_checked_at() {
    let checked_at = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let meta = CacheMeta { checked_at };
    let dir = cache_dir();
    let _ = fs::create_dir_all(&dir);
    let _ = fs::write(dir.join(CACHE_META), serde_yaml::to_string(&meta).unwrap_or_default());
}

fn cache_dir() -> PathBuf {
    file_handler::get_cache_dir()
}
