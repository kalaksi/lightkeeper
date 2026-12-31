/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::io::{self, BufRead, Read, Write};
use std::net::Shutdown;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use std::{process, thread};

use crate::configuration::Preferences;
use crate::error::LkError;
use crate::file_handler;
use crate::frontend::{HostDisplayData, UIUpdate};
use crate::metrics::lmserver::{self, Aggregation, LMSRequest, LMSServerResponse, LicenseStatus, RequestType};
use crate::module::monitoring::DataPoint;
use crate::utils::lrl;

//
// NOTE: MetricsManager handles connections to metrics server that stores host metrics for charts.
// Only LMServer (Light Metrics Server) is currently supported. It is a simple, lightweight, locally run,
// metrics server developed by the Lightkeeper project. It is closed-source to help make open-core model possible.
//
// Using LMServer and metrics is optional. The server is not installed by default.
// It's downloaded automatically if charts are enabled.
// Download is sourced from GitHub releases (built and signed in GitLab) and verified.
// The communication protocol is open, see lmserver/lmsrequest.rs. The protocol can not be used to send malicious input to Lightkeeper.
// The metrics server does not require network access (it uses unix sockets) and if using flatpak, this is enforced.
//

/// In milliseconds. Enough for Exit or disconnect after socket shutdown, plus lmserver idle watchdog.
const SERVICE_EXIT_WAIT_TIME: u64 = 2000;
/// Extra wait after SIGTERM (flatpak-spawn needs time to forward it).
const SERVICE_TERM_WAIT_TIME: u64 = 2000;
const LMSERVER_VERSION: &str = "v0.5.0";
/// Messages in both directions are prefixed with their length as a little-endian u32.
const MAX_LMSERVER_MESSAGE_SIZE: usize = 16 * 1024 * 1024;
/// Cap series size to about 2-3x a typical chart width in points.
const CHART_MAX_POINTS_PER_SERIES: u32 = 600;
/// After a failed start (e.g. offline download), wait before trying again on ingest/reconnect.
const LMSERVER_START_RETRY_BACKOFF: Duration = Duration::from_secs(120);

/// Prep/start lifecycle for lmserver. Client attachment is still tracked via `request_sender`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LmserverState {
    Idle,
    Downloading,
    /// Download finished; owner thread should spawn/attach on the next request.
    StartPending,
    Backoff(Instant),
}

pub struct MetricsManager {
    process_handle: Option<process::Child>,
    log_thread: Option<thread::JoinHandle<()>>,
    request_thread: Option<thread::JoinHandle<()>>,
    request_sender: Option<mpsc::Sender<LMSRequest>>,
    /// Clone of the client unix socket; shutdown() unblocks a stuck request-thread read.
    request_stream: Option<UnixStream>,

    /// Every request gets an invocation ID. Valid numbers begin from 1.
    invocation_id_counter: u64,
    // TODO: support remote database backends in the future?
    update_sender: mpsc::Sender<UIUpdate>,
    /// lmserver keeps the license per connection, so it's sent again on every (re)connect.
    license_key: String,
    /// Bumped to drop in-flight one-shot LRL fetches after key clear / stop / reconnect.
    lrl_fetch_generation: Arc<AtomicU64>,
    /// Last status and expiry reported by lmserver.
    license_status: Arc<Mutex<Option<(LicenseStatus, i64)>>>,
    /// Set by start_service() and cleared by stop(). Lost connections are only restored while enabled.
    enabled: bool,
    /// Shared with the download thread; Idle / Downloading / StartPending / Backoff.
    lmserver_state: Arc<Mutex<LmserverState>>,
}

impl MetricsManager {
    pub fn new(update_sender: mpsc::Sender<UIUpdate>, license_key: String) -> Self {
        MetricsManager {
            process_handle: None,
            log_thread: None,
            request_thread: None,
            request_sender: None,
            request_stream: None,
            invocation_id_counter: 1,
            update_sender: update_sender,
            license_key: license_key,
            lrl_fetch_generation: Arc::new(AtomicU64::new(0)),
            license_status: Arc::new(Mutex::new(None)),
            enabled: false,
            lmserver_state: Arc::new(Mutex::new(LmserverState::Idle)),
        }
    }

    /// Ensures the binary is present (download runs in the background) and then spawns lmserver.
    /// While downloading, returns Ok but stays not running. Callers see that as unavailable until a later start.
    pub fn start_service(&mut self) -> Result<(), LkError> {
        if self.is_running() {
            return Ok(());
        }

        // Set before any early return so re-enable during an in-flight download still arms StartPending.
        self.enabled = true;

        {
            let state = *self.lmserver_state.lock().unwrap();
            match state {
                LmserverState::Downloading => return Ok(()),
                LmserverState::Backoff(retry_after) if Instant::now() < retry_after => {
                    return Err(LkError::other("Metrics server start is delayed after a recent failure."));
                }
                _ => {}
            }
        }

        let data_dir = file_handler::get_data_dir()?;
        let lmserver_path = data_dir.join("lmserver");
        // If data directory is missing, this is probably the first run, so create data directory.
        std::fs::create_dir_all(&data_dir)?;
        std::fs::set_permissions(&data_dir, std::fs::Permissions::from_mode(file_handler::DATA_DIR_MODE))?;

        if Self::lmserver_update_needed(&lmserver_path)? {
            // Drop any pre-update server so we do not keep using it after the binary is replaced.
            self.take_down_existing_lmserver();
            *self.lmserver_state.lock().unwrap() = LmserverState::Downloading;
            log::info!("Downloading metrics server");
            let lmserver_state = self.lmserver_state.clone();
            thread::spawn(move || {
                match Self::download_and_verify() {
                    Err(error) => {
                        log::error!("Failed to download metrics server. Charts will not be available: {}", error);
                        *lmserver_state.lock().unwrap() = LmserverState::Backoff(Instant::now() + LMSERVER_START_RETRY_BACKOFF);
                    }
                    Ok(()) => {
                        // Owner thread starts/attaches on the next send_request so the child is tracked.
                        *lmserver_state.lock().unwrap() = LmserverState::StartPending;
                    }
                }
            });
            // Not running yet. Callers treat missing lmserver the same as any other unavailable state.
            return Ok(());
        }

        // After a version bump download, never attach to a leftover pre-update process.
        let replace_existing = *self.lmserver_state.lock().unwrap() == LmserverState::StartPending;
        log::info!("Starting metrics server");
        self.spawn_and_attach(replace_existing)?;
        *self.lmserver_state.lock().unwrap() = LmserverState::Idle;
        Ok(())
    }

    fn lmserver_update_needed(lmserver_path: &Path) -> Result<bool, LkError> {
        let version_file_path = lmserver_path.with_extension("version");
        match std::fs::metadata(&version_file_path) {
            Err(_) => Ok(true),
            Ok(_) => {
                if std::fs::metadata(lmserver_path).is_err() {
                    return Ok(true);
                }
                let version = std::fs::read_to_string(&version_file_path)?;
                let version = version.trim();
                Ok(version != LMSERVER_VERSION && !(cfg!(debug_assertions) && version == "dev"))
            }
        }
    }

    fn verify_installed_lmserver(lmserver_path: &Path) -> Result<(), LkError> {
        if cfg!(debug_assertions) {
            return Ok(());
        }
        let signature_path = lmserver_path.with_extension("sig");
        let sign_cert = include_bytes!("../../certs/sign.crt");
        verify_signature(lmserver_path, &signature_path, sign_cert).map_err(LkError::from)
    }

    fn download_and_verify() -> Result<(), LkError> {
        let data_dir = file_handler::get_data_dir()?;
        let lmserver_path = data_dir.join("lmserver");
        let signature_path = lmserver_path.with_extension("sig");
        let version_file_path = lmserver_path.with_extension("version");

        // Sometimes there can be a one-time network problem.
        for retry_count in 0..2 {
            if let Err(error) = Self::download_lmserver(&lmserver_path, &signature_path) {
                if retry_count > 0 {
                    return Err(LkError::from(error));
                }

                continue;
            }

            // Verify signature only if not in debug mode.
            if !cfg!(debug_assertions) {
                let sign_cert = include_bytes!("../../certs/sign.crt");
                if let Err(error) = verify_signature(&lmserver_path, &signature_path, sign_cert) {
                    // Delete files to force re-download and to lower the risk of accidentally running possibly unverified binary.
                    let _ = std::fs::remove_file(&lmserver_path);
                    let _ = std::fs::remove_file(&signature_path);
                    let _ = std::fs::remove_file(&version_file_path);

                    if retry_count > 0 {
                        return Err(LkError::from(error));
                    }
                    continue;
                }
            }

            break;
        }
        Ok(())
    }

    /// Stops a tracked lmserver child and removes the socket so a new binary can bind.
    fn take_down_existing_lmserver(&mut self) {
        if let Some(mut process_handle) = self.process_handle.take() {
            Self::terminate_child(&mut process_handle);
            let _ = process_handle.wait();
        }
        if let Some(log_thread) = self.log_thread.take() {
            let _ = log_thread.join();
        }
        if let Ok(data_dir) = file_handler::get_data_dir() {
            let socket_path = data_dir.join("lmserver.sock");
            if socket_path.exists() {
                log::info!("Removing existing metrics server socket for update");
                let _ = std::fs::remove_file(&socket_path);
            }
        }
    }

    fn spawn_and_attach(&mut self, replace_existing: bool) -> Result<(), LkError> {
        let data_dir = file_handler::get_data_dir()?;
        let lmserver_path = data_dir.join("lmserver");
        let socket_path = lmserver_path.with_extension("sock");

        if replace_existing {
            self.take_down_existing_lmserver();
        }
        else if socket_path.exists() {
            log::debug!("Found existing socket file. Connecting to existing server.");

            if let Err(_error) = self.attach_client(&socket_path) {
                log::debug!("Failed to connect to metrics server, removing socket file");
                std::fs::remove_file(&socket_path)?;
            }
        }

        if !socket_path.exists() {
            Self::verify_installed_lmserver(&lmserver_path)?;
            // Start Light Metrics Server process. Failure is not critical, but charts will be unavailable.
            // Logs are printed to stderr by default. With flatpak, access is further restricted.
            let is_flatpak = std::env::var("FLATPAK_ID").is_ok();
            let mut process_handle = if is_flatpak {
                // --watch-bus: portal tears down lmserver if flatpak-spawn disappears from the bus.
                Command::new("flatpak-spawn")
                    .arg("--no-network")
                    .arg("--watch-bus")
                    .arg(lmserver_path)
                    .arg("-d")
                    .arg(data_dir)
                    .stderr(process::Stdio::piped())
                    .spawn()?
            }
            else {
                Command::new(lmserver_path)
                    .arg("-d")
                    .arg(data_dir)
                    .stderr(process::Stdio::piped())
                    .spawn()?
            };

            let log_thread;
            if let Some(stderr) = process_handle.stderr.take() {
                let stderr_reader = std::io::BufReader::new(stderr);
                log_thread = thread::spawn(move || {
                    for line in stderr_reader.lines() {
                        match line {
                            Ok(line) => log::info!("[lmserver] {}", line),
                            Err(error) => {
                                log::error!("Error while reading process output: {}", error);
                            }
                        }
                    }
                });
            }
            else {
                return Err(LkError::other("Couldn't capture process output."));
            }

            self.process_handle = Some(process_handle);
            self.log_thread = Some(log_thread);

            // Wait a little bit for server to start.
            // TODO: replace with some kind of signalling.
            thread::sleep(Duration::from_millis(100));

            if let Err(error) = self.attach_client(&socket_path) {
                log::error!("Failed to connect to metrics server: {}", error);
            }
        }

        Ok(())
    }

    /// Connects (or reconnects) the request thread to an already-running lmserver.
    fn attach_client(&mut self, socket_path: &Path) -> Result<(), LkError> {
        let (tls_stream, shutdown_stream) = lmserver::setup_connection(socket_path)
            .map_err(|error| LkError::other(format!("Failed to connect to metrics server: {}", error)))?;
        let (request_sender, request_receiver) = mpsc::channel();
        let new_update_sender = self.update_sender.clone();
        let license_status = self.license_status.clone();
        self.request_sender = Some(request_sender);
        self.request_stream = Some(shutdown_stream);
        self.request_thread = Some(thread::spawn(move || {
            Self::process_requests(tls_stream, request_receiver, new_update_sender, license_status);
        }));
        // Older lmserver versions never respond to unknown requests, so free users shouldn't send them.
        if !self.license_key.is_empty() {
            // Disk cache only here; a one-shot background fetch may follow up with a newer list.
            self.send_request(Self::license_request(&self.license_key))?;
            self.fetch_lrl_in_background();
        }
        else {
            self.cancel_lrl_fetch();
        }
        Ok(())
    }

    /// Starts or stops the service and updates the license key to match preferences.
    pub fn apply_preferences(&mut self, preferences: &Preferences) -> Result<(), LkError> {
        if !preferences.show_charts {
            return self.stop();
        }
        // Explicit enable clears backoff from a previous failed start (e.g. was offline).
        {
            let mut state = self.lmserver_state.lock().unwrap();
            if matches!(*state, LmserverState::Backoff(_)) {
                *state = LmserverState::Idle;
            }
        }
        // Set before starting so the first connection already sends the current key.
        self.set_license_key(&preferences.license_key)?;
        if !self.is_running() {
            self.start_service()?;
        }
        Ok(())
    }

    pub fn set_license_key(&mut self, license_key: &str) -> Result<(), LkError> {
        if self.license_key != license_key {
            self.license_key = license_key.to_string();
            if self.is_running() {
                self.send_request(Self::license_request(&self.license_key))?;
            }
            if self.license_key.is_empty() {
                self.cancel_lrl_fetch();
            }
            else if self.is_running() {
                self.fetch_lrl_in_background();
            }
        }
        Ok(())
    }

    pub fn license_status(&self) -> Option<(LicenseStatus, i64)> {
        *self.license_status.lock().unwrap()
    }

    fn license_request(license_key: &str) -> RequestType {
        let (revocation_list, revocation_list_signature) = lrl::load_cache().unwrap_or_default();
        RequestType::SetLicense {
            license_key: license_key.to_string(),
            revocation_list,
            revocation_list_signature,
        }
    }

    fn cancel_lrl_fetch(&self) {
        self.lrl_fetch_generation.fetch_add(1, Ordering::SeqCst);
    }

    fn fetch_lrl_in_background(&self) {
        let Some(request_sender) = self.request_sender.clone()
        else {
            return;
        };
        if self.license_key.is_empty() {
            return;
        }

        self.cancel_lrl_fetch();
        let generation = self.lrl_fetch_generation.load(Ordering::SeqCst);
        let generation_flag = self.lrl_fetch_generation.clone();
        let license_key = self.license_key.clone();
        let previous = lrl::load_cache();
        thread::spawn(move || {
            let Some(fresh) = lrl::fetch_if_stale()
            else {
                return;
            };
            if generation_flag.load(Ordering::SeqCst) != generation {
                return;
            }
            if previous.as_ref() == Some(&fresh) {
                return;
            }
            let request = LMSRequest {
                request_id: 0,
                time: SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_millis() as u32,
                request_type: RequestType::SetLicense {
                    license_key,
                    revocation_list: fresh.0,
                    revocation_list_signature: fresh.1,
                },
            };
            let _ = request_sender.send(request);
        });
    }

    /// Rejoins a dead request thread and re-attaches to lmserver, restarting it if needed.
    fn reconnect_client(&mut self) -> Result<(), LkError> {
        // Download still running. Avoid teardown/restart noise on every ingest.
        if *self.lmserver_state.lock().unwrap() == LmserverState::Downloading {
            return Err(LkError::other("Metrics server download is still in progress."));
        }

        self.cancel_lrl_fetch();
        self.request_sender = None;
        self.request_stream = None;
        if let Some(request_thread) = self.request_thread.take() {
            if request_thread.join().is_err() {
                log::error!("Error while waiting for metrics request thread");
            }
        }

        let data_dir = file_handler::get_data_dir()?;
        let socket_path = data_dir.join("lmserver.sock");
        if socket_path.exists() {
            log::warn!("Reconnecting metrics client after stream error");
            if self.attach_client(&socket_path).is_ok() {
                return Ok(());
            }
            log::warn!("Failed to attach to existing metrics server, removing socket");
            let _ = std::fs::remove_file(&socket_path);
        }

        // Socket gone or stale (e.g. peer closed lmserver). Clear child handle and spawn again.
        let had_process = self.process_handle.is_some();
        if let Some(mut process_handle) = self.process_handle.take() {
            Self::terminate_child(&mut process_handle);
            let _ = process_handle.wait();
        }
        if let Some(log_thread) = self.log_thread.take() {
            let _ = log_thread.join();
        }

        if had_process {
            log::warn!("Restarting metrics server after client disconnect");
        }
        self.start_service()?;
        if !self.is_running() {
            return Err(LkError::other("Metrics are not available."));
        }
        Ok(())
    }

    fn download_lmserver(lmserver_path: &Path, signature_path: &Path) -> io::Result<()> {
        // Check and store version info for triggering updates.
        let version_file_path = lmserver_path.with_extension("version");
        let download_lmserver = match std::fs::metadata(&version_file_path) {
            Err(_) => true,
            Ok(_) => {
                if std::fs::metadata(&lmserver_path).is_err() {
                    true
                }
                else {
                    let version = std::fs::read_to_string(&version_file_path)?;
                    let version = version.trim();
                    if version != LMSERVER_VERSION && !(cfg!(debug_assertions) && version == "dev") {
                        log::debug!("New version of Light Metrics Server available");
                        true
                    }
                    else {
                        false
                    }
                }
            }
        };

        // The binary is not included by default so download it first.
        if download_lmserver {
            log::debug!("Downloading Light Metrics Server");

            // Built and signed with GitLab CI, published as GitHub release assets.
            // Artifact names match process arch (x86_64 keeps legacy names).
            let (remote_binary, remote_signature) = match std::env::consts::ARCH {
                "x86_64" => ("lmserver", "lmserver.sig"),
                "aarch64" => ("lmserver-aarch64", "lmserver-aarch64.sig"),
                arch => {
                    return Err(io::Error::new(
                        io::ErrorKind::Other,
                        format!("Unsupported architecture for Light Metrics Server: {}", arch),
                    ));
                }
            };

            let release_url = format!("https://github.com/kalaksi/lmserver-dist/releases/download/{}", LMSERVER_VERSION);
            download_file(&format!("{}/{}", release_url, remote_signature), signature_path)?;
            download_file(&format!("{}/{}", release_url, remote_binary), lmserver_path)?;

            // Update version info.
            std::fs::write(&version_file_path, LMSERVER_VERSION)?;

            // Make sure lmserver is executable.
            std::fs::set_permissions(&lmserver_path, std::fs::Permissions::from_mode(0o700))?;
        }

        Ok(())
    }

    pub fn is_running(&self) -> bool {
        self.request_sender.is_some()
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// No-op unless started, so a socket of another instance's lmserver isn't removed.
    pub fn stop(&mut self) -> Result<(), LkError> {
        if !self.enabled {
            return Ok(());
        }
        self.enabled = false;
        {
            let mut state = self.lmserver_state.lock().unwrap();
            if *state != LmserverState::Downloading {
                *state = LmserverState::Idle;
            }
        }
        self.cancel_lrl_fetch();
        *self.license_status.lock().unwrap() = None;
        // Prefer a clean Exit write. Only shutdown the socket if that does not stop the process
        // (e.g. request thread blocked mid-read); immediate shutdown races Exit and causes EPIPE.
        if let Some(request_sender) = self.request_sender.take() {
            let _ = request_sender.send(LMSRequest::exit());
        }
        let mut shutdown_stream = self.request_stream.take();

        let stop_success = if let Some(mut process_handle) = self.process_handle.take() {
            let mut exited = Self::wait_for_child_exit(&mut process_handle, SERVICE_EXIT_WAIT_TIME);
            if !exited {
                if let Some(stream) = shutdown_stream.take() {
                    let _ = stream.shutdown(Shutdown::Both);
                }
                exited = Self::wait_for_child_exit(&mut process_handle, SERVICE_EXIT_WAIT_TIME);
            }
            if !exited {
                log::warn!("Metrics server still running, sending SIGTERM.");
                Self::terminate_child(&mut process_handle);
                exited = Self::wait_for_child_exit(&mut process_handle, SERVICE_TERM_WAIT_TIME);
                if !exited {
                    log::error!("Metrics server did not exit after SIGTERM.");
                }
            }
            exited
        }
        else {
            // No child handle to wait on; shut down so a stuck reader cannot hang the join.
            if let Some(stream) = shutdown_stream.take() {
                let _ = stream.shutdown(Shutdown::Both);
            }
            true
        };

        if stop_success {
            let data_dir = file_handler::get_data_dir()?;
            let socket_path = data_dir.join("lmserver.sock");
            if socket_path.exists() {
                std::fs::remove_file(&socket_path)?;
            }
        }

        if let Some(request_thread) = self.request_thread.take() {
            if request_thread.join().is_err() {
                log::error!("Error while waiting for request thread");
            }
        }

        if let Some(log_thread) = self.log_thread.take() {
            if log_thread.join().is_err() {
                log::error!("Error while waiting for log thread");
            }
        }

        Ok(())
    }

    fn wait_for_child_exit(child: &mut process::Child, wait_ms: u64) -> bool {
        let mut waited = 0;
        loop {
            if let Ok(Some(_)) = child.try_wait() {
                return true;
            }
            if waited >= wait_ms {
                return false;
            }
            thread::sleep(Duration::from_millis(100));
            waited += 100;
        }
    }

    /// SIGTERM so flatpak-spawn can forward to lmserver (SIGKILL cannot).
    fn terminate_child(child: &mut process::Child) {
        let pid = child.id() as libc::pid_t;
        if pid > 0 {
            unsafe {
                libc::kill(pid, libc::SIGTERM);
            }
        }
    }

    pub fn insert_metrics(&mut self, host_id: &str, monitor_id: &str, metrics: &[super::Metric]) -> Result<u64, LkError> {
        let invocation_id = self.send_request(RequestType::MetricsInsert {
            host_id: host_id.to_string(),
            metric_id: monitor_id.to_string(),
            metrics: metrics.iter().map(|metric| lmserver::Metric::from(metric.clone())).collect(),
        })?;

        Ok(invocation_id)
    }

    /// Stores alert transitions and chart data points from new monitoring data.
    pub fn ingest_host_update(&mut self, display_data: &HostDisplayData) {
        let Some((invocation_id, monitoring_data)) = &display_data.new_monitoring_data
        else {
            return;
        };
        // Ack updates reuse the current sample and are not new monitor results.
        if *invocation_id == 0 {
            return;
        }
        if !self.enabled {
            return;
        }

        let host_id = &display_data.host_state.host.name;
        let previous = display_data
            .host_state
            .monitor_data
            .get(&monitoring_data.monitor_id)
            .and_then(|monitor_data| monitor_data.values.iter().rev().nth(1));

        if let Some(current) = monitoring_data.values.back() {
            if let Err(error) = self.insert_alert_transitions(
                host_id,
                &monitoring_data.monitor_id,
                previous,
                current,
                monitoring_data.display_options.use_alert_rows(),
                &monitoring_data.display_options.display_text,
            ) {
                log::error!("Error inserting alert history: {}", error);
            }
        }

        if monitoring_data.display_options.use_with_charts {
            for data_point in &monitoring_data.values {
                if let Err(error) = self.insert_data_point(host_id, &monitoring_data.monitor_id, data_point) {
                    log::error!("Error inserting chart data point: {}", error);
                }
            }
        }
    }

    fn insert_data_point(&mut self, host_id: &str, monitor_id: &str, data_point: &DataPoint) -> Result<(), LkError> {
        let current_unix_ms = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_err(|_| LkError::other("Time calculation error"))?
            .as_millis() as i64;

        let mut metrics = Vec::new();
        Self::collect_metrics(data_point, "", current_unix_ms, &mut metrics);
        self.insert_metrics(host_id, monitor_id, &metrics)?;
        Ok(())
    }

    fn insert_alert_transitions(
        &mut self,
        host_id: &str,
        monitor_id: &str,
        previous: Option<&DataPoint>,
        current: &DataPoint,
        use_alert_rows: bool,
        root_label: &str,
    ) -> Result<(), LkError> {
        let time_sec = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_err(|_| LkError::other("Time calculation error"))?
            .as_secs() as i64;

        let events = DataPoint::criticality_transitions(previous, current, use_alert_rows, root_label)
            .into_iter()
            .map(|transition| lmserver::AlertEvent {
                time: time_sec,
                host_id: host_id.to_string(),
                monitor_id: monitor_id.to_string(),
                entry_id: transition.entry_id,
                label: transition.label,
                value: transition.value,
                from_level: transition.from_level as u8,
                to_level: transition.to_level as u8,
            })
            .collect::<Vec<_>>();

        if !events.is_empty() {
            self.insert_alerts(events)?;
        }
        Ok(())
    }

    fn collect_metrics(data_point: &DataPoint, parent_label: &str, time: i64, metrics: &mut Vec<super::Metric>) {
        let label = if parent_label.is_empty() || data_point.label.is_empty() {
            data_point.label.clone()
        }
        else {
            format!("{}/{}", parent_label, data_point.label)
        };

        // Prefer leaf series for nested multivalue (e.g. HAProxy proxy / FRONTEND / BACKEND / server).
        if data_point.multivalue.is_empty() {
            metrics.push(super::Metric {
                label,
                value: data_point.value_float,
                time,
            });
        }
        else {
            for child in data_point.multivalue.iter() {
                Self::collect_metrics(child, &label, time, metrics);
            }
        }
    }

    pub fn get_metrics(&mut self, host_id: &str, monitor_id: &str, start_time: i64, end_time: i64) -> Result<u64, LkError> {
        let invocation_id = self.send_request(RequestType::MetricsQuery {
            host_id: host_id.to_string(),
            metric_id: monitor_id.to_string(),
            start_time: start_time,
            end_time: end_time,
            max_points: CHART_MAX_POINTS_PER_SERIES,
            aggregation: Aggregation::MinMax,
        })?;

        Ok(invocation_id)
    }

    pub fn insert_alerts(&mut self, events: Vec<lmserver::AlertEvent>) -> Result<u64, LkError> {
        if events.is_empty() {
            return Ok(0);
        }

        self.send_request(RequestType::AlertInsert { events })
    }

    pub fn get_alerts(
        &mut self,
        host_id: &str,
        monitor_id: &str,
        search_text: &str,
        start_time: i64,
        end_time: i64,
    ) -> Result<u64, LkError> {
        self.send_request(RequestType::AlertQuery {
            host_id: host_id.to_string(),
            monitor_id: monitor_id.to_string(),
            start_time,
            end_time,
            search_text: search_text.to_string(),
        })
    }

    fn send_request(&mut self, request_type: RequestType) -> Result<u64, LkError> {
        let invocation_id = self.invocation_id_counter;
        self.invocation_id_counter += 1;

        let current_unix_ms = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_err(|_| LkError::other(format!("Time calculation error")))?
            .as_millis() as u32;

        let service_request = LMSRequest {
            request_id: invocation_id,
            time: current_unix_ms,
            request_type,
        };

        let failed_request = match self.request_sender.as_ref() {
            Some(request_sender) => match request_sender.send(service_request) {
                Ok(()) => return Ok(invocation_id),
                Err(error) => error.0,
            },
            None => service_request,
        };

        if !self.enabled {
            return Err(LkError::other("Metrics are not available."));
        }

        // Download finished: start on this thread so process_handle stays tracked, then retry once.
        if *self.lmserver_state.lock().unwrap() == LmserverState::StartPending && !self.is_running() {
            self.start_service()?;
            if let Some(request_sender) = self.request_sender.as_ref() {
                request_sender
                    .send(failed_request)
                    .map_err(|error| LkError::other(format!("Failed to send request: {}", error)))?;
                return Ok(invocation_id);
            }
        }

        // Request thread exited after a stream error; reconnect client only and retry once.
        self.reconnect_client()?;
        self.request_sender
            .as_ref()
            .ok_or_else(|| LkError::other("Metrics are not available."))?
            .send(failed_request)
            .map_err(|error| LkError::other(format!("Failed to send request: {}", error)))?;
        Ok(invocation_id)
    }

    fn process_requests(
        mut tls_stream: rustls::StreamOwned<rustls::ClientConnection, UnixStream>,
        request_receiver: mpsc::Receiver<LMSRequest>,
        update_sender: mpsc::Sender<UIUpdate>,
        license_status: Arc<Mutex<Option<(LicenseStatus, i64)>>>,
    ) {
        loop {
            // These should never fail.
            let service_request = request_receiver.recv().unwrap();
            let serialized = bincode::serialize(&service_request).unwrap();
            if serialized.len() > MAX_LMSERVER_MESSAGE_SIZE {
                log::error!("Request is too large: {} bytes", serialized.len());
                continue;
            }

            let mut message = (serialized.len() as u32).to_le_bytes().to_vec();
            message.extend_from_slice(&serialized);

            // TODO: send errors to UI?
            if let Err(error) = tls_stream.write_all(&message) {
                log::error!("Failed to send request: {}", error);
                break;
            }

            if let Err(error) = tls_stream.flush() {
                log::error!("Failed to send request: {}", error);
                break;
            }

            // Server closes the socket on Exit; do not wait for a TLS response (often no close_notify).
            if matches!(service_request.request_type, RequestType::Exit) {
                break;
            }

            let mut length_bytes = [0; 4];
            if let Err(error) = tls_stream.read_exact(&mut length_bytes) {
                log::error!("Failed to read response: {}", error);
                break;
            }

            let length = u32::from_le_bytes(length_bytes) as usize;
            if length > MAX_LMSERVER_MESSAGE_SIZE {
                log::error!("Response is too large: {} bytes", length);
                if let Err(error) = io::copy(&mut (&mut tls_stream).take(length as u64), &mut io::sink()) {
                    log::error!("Failed to read response: {}", error);
                    break;
                }
                continue;
            }

            let mut buffer = vec![0; length];
            if let Err(error) = tls_stream.read_exact(&mut buffer) {
                log::error!("Failed to read response: {}", error);
                break;
            }

            let LMSServerResponse {
                response,
                license_status: status,
                license_expiry,
            } = match bincode::deserialize::<LMSServerResponse>(&buffer) {
                Ok(response) => response,
                Err(error) => {
                    log::error!("Failed to deserialize response: {}", error);
                    continue;
                }
            };

            if matches!(service_request.request_type, RequestType::SetLicense { .. }) {
                *license_status.lock().unwrap() = Some((status, license_expiry));
                if let Err(error) = update_sender.send(UIUpdate::LicenseStatus(status, license_expiry)) {
                    log::error!("Failed to send update: {}", error);
                }
                continue;
            }

            if response.lag > 100 {
                log::debug!("Request took {} ms", response.lag);
            }
            else if response.lag > 500 {
                log::warn!("Request took {} ms", response.lag);
            }

            if response.errors.len() > 0 {
                log::error!("Metrics server error {}", response.errors.join(". "));
            }

            // Insert ACKs have empty metrics/alerts and are currently unused by the UI,
            // so skipping them as optimization.
            if matches!(
                service_request.request_type,
                RequestType::MetricsInsert { .. } | RequestType::AlertInsert { .. }
            ) {
                continue;
            }

            if let Err(error) = update_sender.send(UIUpdate::Chart(response)) {
                log::error!("Failed to send update: {}", error);
            }
        }
    }
}

/// Function to download a file using ureq.
fn download_file(url: &str, output_path: &Path) -> io::Result<()> {
    let agent = ureq::Agent::config_builder()
        // Keep connect timeout short so it doesn't block startup too long in case there's no access to internet.
        // Body download gets more time so the binary can be downloaded on slower connections.
        .timeout_connect(Some(Duration::from_secs(3)))
        .timeout_global(Some(Duration::from_secs(120)))
        .build()
        .new_agent();
    let mut response = agent.get(url).call().map_err(|error| io::Error::new(io::ErrorKind::Other, error))?;

    if response.status().as_u16() == 200 {
        let mut file = std::fs::File::create(output_path)?;
        let mut reader = response.body_mut().as_reader();
        io::copy(&mut reader, &mut file)?;

        log::debug!("Downloaded file: {}", output_path.display());
        Ok(())
    }
    else {
        Err(io::Error::new(io::ErrorKind::Other, "Failed to download file."))
    }
}

fn verify_signature(file_path: &std::path::Path, signature_path: &std::path::Path, sign_cert: &[u8]) -> io::Result<()> {
    let file_bytes = std::fs::read(file_path)?;
    let signature = std::fs::read(signature_path)?;
    let sign_cert = openssl::x509::X509::from_pem(sign_cert)?.public_key()?;

    let mut verifier = openssl::sign::Verifier::new(openssl::hash::MessageDigest::sha256(), &sign_cert)?;
    verifier.update(&file_bytes)?;

    if !verifier.verify(&signature)? {
        log::error!(
            "{} integrity verification failed.",
            file_path.file_name().unwrap_or_default().to_string_lossy()
        );
        Err(io::Error::new(io::ErrorKind::Other, "Integrity verification failed."))
    }
    else {
        log::debug!(
            "{} integrity verified.",
            file_path.file_name().unwrap_or_default().to_string_lossy()
        );
        Ok(())
    }
}
