/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::sync::OnceLock;
use std::{env, fs, io, path::Path, path::PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::file_handler;
use crate::utils::sha256;
use crate::Host;

const MAX_PATH_COMPONENTS: u8 = 2;
const APP_DIR_NAME: &str = "lightkeeper";
const METADATA_SUFFIX: &str = ".metadata.yml";
const TEMPORARY_FILE_MAX_AGE_DAYS: i64 = 3;

/// Owner rwx, group execute-only so `socket_group` can traverse to `mcp.sock` when MCP is enabled.
pub const DATA_DIR_MODE: u32 = 0o710;

static CONFIG_DIR_OVERRIDE: OnceLock<PathBuf> = OnceLock::new();

pub fn set_config_dir_override(path: impl Into<PathBuf>) {
    let _ = CONFIG_DIR_OVERRIDE.set(path.into());
}

pub fn get_config_dir() -> PathBuf {
    if let Some(path) = CONFIG_DIR_OVERRIDE.get() {
        return path.clone();
    }
    if let Some(path) = env::var_os("LIGHTKEEPER_CONFIG_DIR") {
        return PathBuf::from(path);
    }

    let mut config_dir = if let Some(path) = env::var_os("XDG_CONFIG_HOME") {
        PathBuf::from(path)
    }
    else if let Some(path) = env::var_os("HOME") {
        PathBuf::from(path).join(".config")
    }
    else {
        panic!("Cannot find configuration directory. $XDG_CONFIG_HOME or $HOME is not set.");
    };

    // If not running inside flatpak, we need to add a separate subdir for the app.
    if env::var("FLATPAK_ID").is_err() {
        config_dir = config_dir.join(APP_DIR_NAME);
    }

    config_dir
}

pub fn get_cache_dir() -> PathBuf {
    if let Some(path) = env::var_os("LIGHTKEEPER_CACHE_DIR") {
        return PathBuf::from(path);
    }

    // Prefer data dir over HOME/XDG so containerized core never writes under HOME.
    if env::var_os("LIGHTKEEPER_DATA_DIR").is_some() {
        if let Ok(data_dir) = get_data_dir() {
            return data_dir.join("cache");
        }
    }

    let mut cache_dir = if let Some(path) = env::var_os("XDG_CACHE_HOME") {
        PathBuf::from(path)
    }
    else if let Some(home_path) = env::var_os("HOME") {
        PathBuf::from(home_path).join(".cache")
    }
    else {
        panic!("Cannot find cache directory. $XDG_CACHE_HOME or $HOME is not set.");
    };

    // If not running inside flatpak, we need to add a separate subdir for the app.
    if env::var("FLATPAK_ID").is_err() {
        cache_dir = cache_dir.join(APP_DIR_NAME);
    }

    cache_dir
}

/// Runtime directory for sockets and other ephemeral per-user state.
/// Uses `$XDG_RUNTIME_DIR/lightkeeper`, or the data directory if unset.
pub fn get_runtime_dir() -> io::Result<PathBuf> {
    if let Some(path) = env::var_os("XDG_RUNTIME_DIR") {
        let mut runtime_dir = PathBuf::from(path);
        if env::var("FLATPAK_ID").is_err() {
            runtime_dir = runtime_dir.join(APP_DIR_NAME);
        }
        Ok(runtime_dir)
    }
    else {
        get_data_dir()
    }
}

/// Effective user id from `/proc/self/status` (avoids unsafe / libc).
pub fn effective_uid() -> io::Result<u32> {
    let status = fs::read_to_string("/proc/self/status")?;
    for line in status.lines() {
        let Some(rest) = line.strip_prefix("Uid:")
        else {
            continue;
        };
        // real, effective, saved, filesystem
        let mut fields = rest.split_whitespace();
        let _real = fields.next();
        let effective = fields
            .next()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Uid line missing effective uid"))?;
        return effective
            .parse::<u32>()
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()));
    }

    Err(io::Error::new(io::ErrorKind::NotFound, "Uid line not found in /proc/self/status"))
}

pub fn get_data_dir() -> io::Result<PathBuf> {
    if let Some(path) = env::var_os("LIGHTKEEPER_DATA_DIR") {
        return Ok(PathBuf::from(path));
    }

    let mut data_dir = if let Some(path) = env::var_os("XDG_DATA_HOME") {
        PathBuf::from(path)
    }
    else if let Some(home_path) = env::var_os("HOME") {
        PathBuf::from(home_path).join(".local").join("share")
    }
    else {
        return Err(io::Error::new(
            io::ErrorKind::Other,
            "Cannot find data directory. $XDG_DATA_HOME or $HOME is not set.",
        ));
    };

    // If not running inside flatpak, we need to add a separate subdir for the app.
    if env::var("FLATPAK_ID").is_err() {
        data_dir = data_dir.join(APP_DIR_NAME)
    }

    Ok(data_dir)
}

/// Create a local file. Local path is based on remote host name and remote file path.
/// Will overwrite any existing files.
pub fn create_file(host: &Host, remote_file_path: &str, mut metadata: FileMetadata, contents: Vec<u8>) -> io::Result<String> {
    let (dir_path, file_path) = convert_to_local_paths(host, remote_file_path);

    fs::create_dir_all(&dir_path)?;

    metadata.local_path = Some(file_path.clone());
    let metadata_file_path = convert_to_local_metadata_path(host, remote_file_path);
    let metadata_file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(metadata_file_path)?;

    fs::write(&file_path, contents)?;
    serde_yaml::to_writer(metadata_file, &metadata).map_err(|error| io::Error::new(io::ErrorKind::Other, error.to_string()))?;

    Ok(file_path)
}

/// Updates existing local file. File has to exist and have accompanying metadata file.
pub fn write_file(local_file_path: &String, contents: Vec<u8>) -> io::Result<()> {
    // Verify, just in case, that path belongs to cache directory.
    let cache_dir = get_cache_dir();
    if Path::new(local_file_path)
        .ancestors()
        .all(|ancestor| ancestor != cache_dir.as_path())
    {
        Err(io::Error::new(io::ErrorKind::Other, "Path does not belong to cache directory"))
    }
    else {
        fs::write(local_file_path, contents)?;
        Ok(())
    }
}

pub fn write_file_metadata(metadata: FileMetadata) -> io::Result<()> {
    let local_file_path = metadata
        .local_path
        .clone()
        .ok_or(io::Error::new(io::ErrorKind::Other, "Metadata does not contain local file path"))?;

    let metadata_path = get_metadata_path(&local_file_path);
    let metadata_file = fs::OpenOptions::new().write(true).create(true).truncate(true).open(metadata_path)?;

    serde_yaml::to_writer(metadata_file, &metadata).map_err(|error| io::Error::new(io::ErrorKind::Other, error.to_string()))?;

    Ok(())
}

/// Removes temporary cache files whose download_time is older than 3 days.
pub fn remove_expired_temporary_files() -> io::Result<()> {
    let cache_dir = get_cache_dir();
    if !cache_dir.is_dir() {
        return Ok(());
    }

    let threshold = Utc::now() - chrono::Duration::days(TEMPORARY_FILE_MAX_AGE_DAYS);

    for subdirectory in fs::read_dir(&cache_dir)? {
        let subdirectory = match subdirectory {
            Ok(entry) => entry,
            Err(error) => {
                log::error!("Error while reading cache directory: {}", error);
                continue;
            }
        };

        if !subdirectory.path().is_dir() || subdirectory.file_name() == "qmlcachedir" {
            continue;
        }

        for entry in fs::read_dir(subdirectory.path())? {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    log::error!("Error while reading cache directory: {}", error);
                    continue;
                }
            };

            let file_path = entry.path();
            let Some(path_str) = file_path.to_str()
            else {
                continue;
            };
            if !path_str.ends_with(METADATA_SUFFIX) {
                continue;
            }

            let metadata_string = match fs::read_to_string(&file_path) {
                Ok(contents) => contents,
                Err(error) => {
                    log::error!("Error while reading cache metadata {}: {}", path_str, error);
                    continue;
                }
            };
            let metadata: FileMetadata = match serde_yaml::from_str(&metadata_string) {
                Ok(metadata) => metadata,
                Err(error) => {
                    log::error!("Error while parsing cache metadata {}: {}", path_str, error);
                    continue;
                }
            };

            if metadata.temporary && metadata.download_time < threshold {
                let path = path_str.to_string();
                match remove_file(&path) {
                    Ok(()) => log::debug!("Removed expired temporary cache file {}", path_str),
                    Err(error) => log::error!("Failed to remove expired cache file {}: {}", path_str, error),
                }
            }
        }
    }

    Ok(())
}

/// Removes local copy of the (possible) content file and metadata file.
pub fn remove_file(path: &String) -> io::Result<()> {
    // Verify, just in case, that path belongs to cache directory.
    let cache_dir = get_cache_dir();
    if Path::new(path).ancestors().all(|ancestor| ancestor != cache_dir.as_path()) {
        return Err(io::Error::new(io::ErrorKind::Other, "Path does not belong to cache directory"));
    }

    if path.ends_with(METADATA_SUFFIX) {
        // Some files may not be written to disk even though metadata might still exist.
        if let Some(file_path) = get_content_file_path(path) {
            fs::remove_file(file_path)?;
        }

        fs::remove_file(path)?;
    }
    else {
        fs::remove_file(get_metadata_path(path))?;
        fs::remove_file(path)?;
    }
    Ok(())
}

pub fn read_file(local_file_path: &str) -> io::Result<(FileMetadata, Vec<u8>)> {
    let contents = fs::read(local_file_path)?;

    let metadata_path = get_metadata_path(local_file_path);
    let metadata_string = fs::read_to_string(metadata_path)?;
    let metadata: FileMetadata =
        serde_yaml::from_str(&metadata_string).map_err(|error| io::Error::new(io::ErrorKind::Other, error.to_string()))?;

    Ok((metadata, contents))
}

pub fn read_file_metadata(local_file_path: &String) -> io::Result<FileMetadata> {
    let metadata_path = get_metadata_path(local_file_path);
    let metadata_string = fs::read_to_string(metadata_path)?;
    let metadata: FileMetadata =
        serde_yaml::from_str(&metadata_string).map_err(|error| io::Error::new(io::ErrorKind::Other, error.to_string()))?;

    Ok(metadata)
}

/// Provides the local metadata file path based on remote host name and remote file path.
pub fn convert_to_local_metadata_path(host: &Host, remote_file_path: &str) -> String {
    let (_, file_path) = convert_to_local_paths(host, remote_file_path);
    get_metadata_path(&file_path)
}

pub fn get_content_file_path(metadata_path: &str) -> Option<String> {
    if let Some(file_path) = metadata_path.strip_suffix(METADATA_SUFFIX) {
        if Path::new(&file_path).is_file() {
            return Some(file_path.to_string());
        }
    }

    None
}

pub fn get_metadata_path(local_file_path: &str) -> String {
    format!("{}{}", local_file_path, METADATA_SUFFIX)
}

/// Provides the local directory and file paths based on remote host name and remote file path.
pub fn convert_to_local_paths(host: &Host, remote_file_path: &str) -> (String, String) {
    let cache_dir = file_handler::get_cache_dir();
    let file_dir = cache_dir.join(host.name.clone());

    // Using only hash as the file name would suffice but providing some parts of
    // the file path and name will help the user to identify the file in e.g. text editor.
    let hash = sha256::hash(remote_file_path.as_bytes());
    let mut components = Path::new(remote_file_path).components().rev();

    let mut file_name = hash;

    for _ in 0..MAX_PATH_COMPONENTS {
        if let Some(next_component) = components.next() {
            file_name = format!("{}_{}", next_component.as_os_str().to_string_lossy(), file_name);
        }
        else {
            break;
        }
    }

    (
        Path::new(&file_dir).to_string_lossy().to_string(),
        Path::new(&file_dir).join(file_name).to_string_lossy().to_string(),
    )
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileMetadata {
    /// When download was completed and file saved.
    pub download_time: DateTime<Utc>,
    pub local_path: Option<String>,
    pub remote_path: String,
    pub remote_file_hash: String,
    pub owner_uid: u32,
    pub owner_gid: u32,
    pub permissions: u32,
    /// Temporary files are deleted when the editor session ends.
    /// Leftovers older than 3 days are removed on startup.
    pub temporary: bool,
}

impl FileMetadata {
    pub fn update_hash(&mut self, new_hash: String) {
        self.remote_file_hash = new_hash;
    }
}
