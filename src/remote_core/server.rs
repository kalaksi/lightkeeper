/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::HashMap;
use std::fs;
use std::io;
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use crate::configuration::{Configuration, Groups, Hosts};
use crate::error::{ErrorKind, LkError};
use crate::frontend::UIUpdate;
use crate::remote_core::protocol::{read_message, ClientMessage, RemoteErrorCode, SecretStoreAction, ServerMessage, PROTOCOL_VERSION};
use crate::remote_core::runtime::CoreRuntime;
use crate::remote_core::session::RemoteSession;
use crate::remote_core::socket;
use crate::remote_core::update_router::{
    client_should_receive, server_message_for_update, update_recipients, UpdateRecipients,
};
use crate::secrets_manager::{self, SecretStoreStatus};

const HANDSHAKE_READ_TIMEOUT: Duration = Duration::from_secs(5);
/// TODO: assign real ids in session registry.
const SESSION_CLIENT_ID: u64 = 1;

/// Events for the runtime-owned session loop.
enum RuntimeEvent {
    ClientMessage(ClientMessage),
    Update(UIUpdate),
    ClientDisconnected,
    ClientReadError(String),
}

enum SessionClaim {
    Claim,
    AlreadyClaimed,
}

/// Clears the accept-thread session claim when dropped, if armed.
/// Armed immediately for streams already claimed by the accept thread so failed
/// handshakes still release Busy; armed after a successful in-band claim otherwise.
struct SessionClaimGuard {
    flag: Arc<Mutex<bool>>,
    armed: bool,
}

impl Drop for SessionClaimGuard {
    fn drop(&mut self) {
        if self.armed {
            if let Ok(mut active) = self.flag.lock() {
                *active = false;
            }
        }
    }
}

pub fn run_remote_client_session(
    stream: UnixStream,
    runtime: &mut CoreRuntime,
    client_session_active: &Arc<Mutex<bool>>,
) -> Result<(), LkError> {
    run_remote_client_session_with_claim(stream, runtime, client_session_active, SessionClaim::Claim)
}

/// Runs a session for a stream whose session claim was already taken by the accept thread.
pub fn run_claimed_remote_client_session(
    stream: UnixStream,
    runtime: &mut CoreRuntime,
    client_session_active: &Arc<Mutex<bool>>,
) -> Result<(), LkError> {
    run_remote_client_session_with_claim(stream, runtime, client_session_active, SessionClaim::AlreadyClaimed)
}

fn run_remote_client_session_with_claim(
    mut stream: UnixStream,
    runtime: &mut CoreRuntime,
    client_session_active: &Arc<Mutex<bool>>,
    claim: SessionClaim,
) -> Result<(), LkError> {
    let mut claim_guard = SessionClaimGuard {
        flag: client_session_active.clone(),
        armed: matches!(claim, SessionClaim::AlreadyClaimed),
    };

    stream.set_read_timeout(Some(HANDSHAKE_READ_TIMEOUT))?;

    let protocol_version = match read_message::<ClientMessage, _>(&mut stream) {
        Ok(ClientMessage::Connect { protocol_version }) => protocol_version,
        Ok(_) => {
            let session = RemoteSession::new(stream.try_clone()?);
            session.send_error(RemoteErrorCode::InvalidRequest, "Expected connect as the first message")?;
            return Ok(());
        }
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
        Err(error) if error.kind() == io::ErrorKind::TimedOut || error.kind() == io::ErrorKind::WouldBlock => {
            return Err(LkError::other("Client handshake timed out"));
        }
        Err(error) => return Err(error.into()),
    };

    if protocol_version != PROTOCOL_VERSION {
        let session = RemoteSession::new(stream.try_clone()?);
        session.send_error(
            RemoteErrorCode::UnsupportedVersion,
            format!(
                "Unsupported protocol version {}. lightkeeper-core {} uses protocol {}.",
                protocol_version,
                env!("CARGO_PKG_VERSION"),
                PROTOCOL_VERSION,
            ),
        )?;
        return Ok(());
    }

    match claim {
        SessionClaim::Claim => {
            let mut active = client_session_active.lock().unwrap();
            if *active {
                let session = RemoteSession::new(stream.try_clone()?);
                session.send_error(RemoteErrorCode::Busy, "Another desktop client is already connected")?;
                return Ok(());
            }
            *active = true;
            claim_guard.armed = true;
        }
        SessionClaim::AlreadyClaimed => {}
    }

    stream.set_read_timeout(None)?;
    handle_connected_client_loop(stream, runtime)
}

/// Returns hosts whose state was reset, for the GUI to re-initialize like local reload.
fn reconfigure_and_resend_state(
    runtime: &mut CoreRuntime,
    session: &mut RemoteSession,
    main_config: &Configuration,
    hosts_config: &Hosts,
) -> Result<Vec<String>, LkError> {
    // Update bus stays attached; start_timers pushes Timers through RuntimeEvent::Update.
    let reset_hosts = runtime.reconfigure(main_config, hosts_config);
    session.send_message(&ServerMessage::InitialState(runtime.core.host_manager.borrow().get_display_data()))?;
    Ok(reset_hosts)
}

fn reject_busy_client(stream: UnixStream) {
    if let Ok(clone) = stream.try_clone() {
        let session = RemoteSession::new(clone);
        let _ = session.send_error(RemoteErrorCode::Busy, "Another desktop client is already connected");
    }
}

fn handle_connected_client_loop(stream: UnixStream, runtime: &mut CoreRuntime) -> Result<(), LkError> {
    // Writer owns a clone; the reader thread owns `stream` for subsequent ClientMessages.
    let mut session = RemoteSession::new(stream.try_clone()?);
    session.send_message(&ServerMessage::Connect {
        protocol_version: PROTOCOL_VERSION,
        secret_store_status: runtime.secret_store.status()?,
    })?;

    let display_data = runtime.core.host_manager.borrow().get_display_data();
    session.send_message(&ServerMessage::InitialState(display_data))?;
    let (hosts_secs_left, certs_secs_left) = runtime.core.monitor_manager.timers_secs_left();
    session.send_message(&ServerMessage::Timers { hosts_secs_left, certs_secs_left })?;

    let (event_tx, event_rx) = mpsc::channel();
    let (update_tx, update_rx) = mpsc::channel();
    runtime.attach_session_updates(update_tx, true);
    let update_event_tx = event_tx.clone();
    let update_bridge = thread::spawn(move || {
        while let Ok(update) = update_rx.recv() {
            if update_event_tx.send(RuntimeEvent::Update(update)).is_err() {
                break;
            }
        }
    });
    let reader = thread::spawn(move || client_read_loop(stream, event_tx));

    let mut ownership = HashMap::new();
    let result = handle_client_messages(&event_rx, runtime, &mut session, &mut ownership);
    runtime.clear_session_update_sender();
    // Unblocks a reader still waiting on the socket, then join so the claim guard can drop cleanly.
    drop(session);
    drop(event_rx);
    let _ = update_bridge.join();
    if let Err(error) = reader.join() {
        log::error!("Client reader thread failed: {:?}", error);
    }
    result
}

fn client_read_loop(mut stream: UnixStream, event_tx: mpsc::Sender<RuntimeEvent>) {
    loop {
        match read_message::<ClientMessage, _>(&mut stream) {
            Ok(message) => {
                if event_tx.send(RuntimeEvent::ClientMessage(message)).is_err() {
                    break;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
                let _ = event_tx.send(RuntimeEvent::ClientDisconnected);
                break;
            }
            Err(error) => {
                let _ = event_tx.send(RuntimeEvent::ClientReadError(error.to_string()));
                break;
            }
        }
    }
}

fn note_owned(ownership: &mut HashMap<u64, u64>, invocation_ids: impl IntoIterator<Item = u64>) {
    for invocation_id in invocation_ids {
        ownership.insert(invocation_id, SESSION_CLIENT_ID);
    }
}

fn dispatch_update(
    session: &RemoteSession,
    ownership: &mut HashMap<u64, u64>,
    update: UIUpdate,
) -> Result<(), LkError> {
    let recipients = update_recipients(&update, ownership);
    if !client_should_receive(&recipients, SESSION_CLIENT_ID) {
        return Ok(());
    }
    if let UpdateRecipients::Owner(_) = &recipients {
        match &update {
            UIUpdate::Host(data) => {
                if let Some((id, _)) = &data.new_command_result {
                    ownership.remove(id);
                }
                else if let Some((id, _)) = &data.new_monitoring_data {
                    ownership.remove(id);
                }
            }
            UIUpdate::Chart(response) => {
                ownership.remove(&response.request_id);
            }
            _ => {}
        }
    }
    if let Some(message) = server_message_for_update(update) {
        if matches!(&message, ServerMessage::Error { .. }) {
            log::error!("Stopping client session after a fatal core error");
        }
        session.send_update(message)?;
    }
    Ok(())
}

fn handle_client_messages(
    events: &mpsc::Receiver<RuntimeEvent>,
    runtime: &mut CoreRuntime,
    session: &mut RemoteSession,
    ownership: &mut HashMap<u64, u64>,
) -> Result<(), LkError> {
    loop {
        let event = match events.recv() {
            Ok(event) => event,
            Err(_) => return Ok(()),
        };

        let message = match event {
            RuntimeEvent::ClientMessage(message) => message,
            RuntimeEvent::Update(update) => {
                dispatch_update(session, ownership, update)?;
                continue;
            }
            RuntimeEvent::ClientDisconnected => return Ok(()),
            RuntimeEvent::ClientReadError(message) => {
                return Err(LkError::other(format!("Client read failed: {}", message)));
            }
        };

        match message {
            ClientMessage::Disconnect => return Ok(()),
            ClientMessage::Connect { .. } => {
                session.send_error(RemoteErrorCode::InvalidRequest, "Connect may only be sent once")?;
            }
            ClientMessage::ExecuteCommand {
                request_id,
                host_id,
                command_id,
                parameters,
            } => match runtime.core.command_handler.execute(&host_id, &command_id, &parameters) {
                Ok(invocation_id) => {
                    note_owned(ownership, [invocation_id]);
                    session.send_message(&ServerMessage::ExecuteCommand { request_id, invocation_id })?;
                }
                Err(error) => {
                    session.send_request_error(request_id, RemoteErrorCode::Internal, error.to_string())?;
                }
            },
            ClientMessage::CommandsForHost { request_id, host_id } => {
                session.send_message(&ServerMessage::CommandsForHost {
                    request_id,
                    host_id: host_id.clone(),
                    commands: runtime.core.command_handler.get_commands_for_host(host_id.clone()),
                })?;
            }
            ClientMessage::CommandForHost { request_id, host_id, command_id } => {
                session.send_message(&ServerMessage::CommandForHost {
                    request_id,
                    host_id: host_id.clone(),
                    command_id: command_id.clone(),
                    command: runtime.core.command_handler.get_command_for_host(&host_id, &command_id),
                })?;
            }
            ClientMessage::CustomCommandsForHost { request_id, host_id } => {
                session.send_message(&ServerMessage::CustomCommandsForHost {
                    request_id,
                    host_id: host_id.clone(),
                    commands: runtime.core.command_handler.get_custom_commands_for_host(&host_id),
                })?;
            }
            ClientMessage::AllHostCategories { request_id, host_id } => {
                session.send_message(&ServerMessage::AllHostCategories {
                    request_id,
                    host_id: host_id.clone(),
                    categories: runtime.core.monitor_manager.get_all_host_categories(&host_id),
                })?;
            }
            ClientMessage::VerifyHostKey {
                request_id,
                host_id,
                connector_id,
                key_id,
            } => {
                runtime.core.command_handler.verify_host_key(&host_id, &connector_id, &key_id);
                session.send_message(&ServerMessage::Ack { request_id })?;
            }
            ClientMessage::InterruptInvocation { request_id, invocation_id } => {
                runtime.core.command_handler.interrupt_invocation(invocation_id);
                session.send_message(&ServerMessage::Ack { request_id })?;
            }
            ClientMessage::RefreshHostMonitors { request_id, host_id } => {
                let mut invocation_ids = Vec::new();
                for category in runtime.core.monitor_manager.get_all_host_categories(&host_id) {
                    invocation_ids.extend(
                        runtime.core.monitor_manager.refresh_monitors_of_category(&host_id, &category),
                    );
                }
                note_owned(ownership, invocation_ids);
                session.send_message(&ServerMessage::Ack { request_id })?;
            }
            ClientMessage::RefreshPlatformInfo { request_id, host_id } => {
                runtime.core.monitor_manager.refresh_platform_info(&host_id);
                session.send_message(&ServerMessage::Ack { request_id })?;
            }
            ClientMessage::RefreshPlatformInfoAll { request_id } => {
                let host_ids = runtime.core.monitor_manager.refresh_platform_info_all();
                session.send_message(&ServerMessage::InitializeHostsResult { request_id, host_ids })?;
            }
            ClientMessage::RefreshMonitorsForCommand { request_id, host_id, command_id } => {
                let invocation_ids = match runtime.core.command_handler.get_command_for_host(&host_id, &command_id) {
                    None => Vec::new(),
                    Some(command) => {
                        if command.display_options.parent_id.is_empty() {
                            runtime
                                .core
                                .monitor_manager
                                .refresh_monitors_of_category(&host_id, &command.display_options.category)
                        }
                        else {
                            runtime
                                .core
                                .monitor_manager
                                .refresh_monitors_by_id(&host_id, &command.display_options.parent_id)
                        }
                    }
                };
                note_owned(ownership, invocation_ids.iter().copied());
                session.send_message(&ServerMessage::RefreshInvocationIds { request_id, invocation_ids })?;
            }
            ClientMessage::RefreshMonitorsOfCategory { request_id, host_id, category } => {
                let invocation_ids = runtime.core.monitor_manager.refresh_monitors_of_category(&host_id, &category);
                note_owned(ownership, invocation_ids.iter().copied());
                session.send_message(&ServerMessage::RefreshInvocationIds { request_id, invocation_ids })?;
            }
            ClientMessage::RefreshCertificateMonitors { request_id } => {
                let invocation_ids = runtime.core.monitor_manager.refresh_certificate_monitors();
                note_owned(ownership, invocation_ids.iter().copied());
                session.send_message(&ServerMessage::RefreshInvocationIds { request_id, invocation_ids })?;
            }
            ClientMessage::ResolveTextEditorPath {
                request_id,
                host_id,
                command_id,
                parameters,
            } => {
                let path = if let Some(path) = parameters.first().cloned() {
                    Some(path)
                }
                else {
                    runtime.core.command_handler.get_connector_message(&host_id, &command_id)
                };
                session.send_message(&ServerMessage::ResolveTextEditorPath { request_id, path })?;
            }
            ClientMessage::DownloadEditableFile {
                request_id,
                host_id,
                command_id,
                remote_file_path,
            } => {
                match runtime
                    .core
                    .command_handler
                    .download_editable_file(&host_id, &command_id, &remote_file_path)
                {
                    Ok((invocation_id, _)) => {
                        note_owned(ownership, [invocation_id]);
                        session.send_message(&ServerMessage::DownloadEditableFileResult { request_id, invocation_id })?;
                    }
                    Err(error) => {
                        session.send_request_error(request_id, RemoteErrorCode::Internal, error.to_string())?;
                    }
                }
            }
            ClientMessage::WriteCachedFile {
                request_id,
                host_id,
                remote_file_path,
                contents,
            } => {
                match runtime
                    .core
                    .command_handler
                    .cache_file_path_for_remote(&host_id, &remote_file_path)
                    .and_then(|path| runtime.core.command_handler.write_file(&path, contents))
                {
                    Ok(()) => {
                        session.send_message(&ServerMessage::WriteCachedFileResult { request_id })?;
                    }
                    Err(error) => {
                        session.send_request_error(request_id, RemoteErrorCode::Internal, error.to_string())?;
                    }
                }
            }
            ClientMessage::RemoveCachedFile { request_id, host_id, remote_file_path } => {
                match runtime
                    .core
                    .command_handler
                    .cache_file_path_for_remote(&host_id, &remote_file_path)
                    .and_then(|path| runtime.core.command_handler.remove_file(&path))
                {
                    Ok(()) => {
                        session.send_message(&ServerMessage::RemoveCachedFileResult { request_id })?;
                    }
                    Err(error) => {
                        session.send_request_error(request_id, RemoteErrorCode::Internal, error.to_string())?;
                    }
                }
            }
            ClientMessage::HasCachedFileChanged {
                request_id,
                host_id,
                remote_file_path,
                content_hash,
            } => {
                match runtime
                    .core
                    .command_handler
                    .has_file_changed(&host_id, &remote_file_path, &content_hash)
                {
                    Ok(changed) => {
                        session.send_message(&ServerMessage::HasCachedFileChangedResult { request_id, changed })?;
                    }
                    Err(error) => {
                        session.send_request_error(request_id, RemoteErrorCode::Internal, error.to_string())?;
                    }
                }
            }
            ClientMessage::UploadFileFromCache {
                request_id,
                host_id,
                command_id,
                remote_file_path,
                force,
            } => {
                match runtime
                    .core
                    .command_handler
                    .cache_file_path_for_remote(&host_id, &remote_file_path)
                    .and_then(|path| runtime.core.command_handler.upload_file(&host_id, &command_id, &path, force))
                {
                    Ok(invocation_id) => {
                        note_owned(ownership, [invocation_id]);
                        session.send_message(&ServerMessage::UploadFileFromCacheResult { request_id, invocation_id })?;
                    }
                    Err(error) => {
                        session.send_request_error(request_id, RemoteErrorCode::Internal, error.to_string())?;
                    }
                }
            }
            ClientMessage::GetConfig { request_id } => {
                let result: Result<(String, String, String, Vec<String>), LkError> = (|| {
                    let (main, hosts, groups) = Configuration::read(&runtime.config_dir)?;
                    let main_yml = serde_yaml::to_string(&main)?;
                    let hosts_yml = serde_yaml::to_string(&hosts)?;
                    let groups_yml = serde_yaml::to_string(&groups)?;
                    Ok((main_yml, hosts_yml, groups_yml, main.config_errors))
                })();
                match result {
                    Ok((main_yml, hosts_yml, groups_yml, config_errors)) => {
                        session.send_message(&ServerMessage::Config {
                            request_id,
                            main_yml,
                            hosts_yml,
                            groups_yml,
                            config_errors,
                        })?;
                    }
                    Err(error) => {
                        session.send_request_error(request_id, RemoteErrorCode::Internal, error.to_string())?;
                    }
                }
            }
            ClientMessage::WriteConfig {
                request_id,
                main_yml,
                hosts_yml,
                groups_yml,
            } => {
                let parsed = (|| -> Result<(Configuration, Hosts, Groups), LkError> {
                    Ok((
                        serde_yaml::from_str(&main_yml)?,
                        serde_yaml::from_str(&hosts_yml)?,
                        serde_yaml::from_str(&groups_yml)?,
                    ))
                })();

                let (main, hosts, groups) = match parsed {
                    Ok(configs) => configs,
                    Err(error) => {
                        session.send_request_error(request_id, RemoteErrorCode::Internal, error.to_string())?;
                        continue;
                    }
                };

                // Applying is done separately with ApplyConfig, like local reload.
                if let Err(error) = Configuration::write_all_configs_transactional(&runtime.config_dir, &main, &hosts, &groups) {
                    session.send_request_error(request_id, RemoteErrorCode::Internal, error.to_string())?;
                    continue;
                }
                session.send_message(&ServerMessage::WriteConfigOk { request_id })?;
            }
            ClientMessage::ApplyConfig { request_id } => {
                let (main_config, hosts_config) = match Configuration::read(&runtime.config_dir) {
                    Ok((main_config, hosts_config, _groups)) => (main_config, hosts_config),
                    Err(error) => {
                        session.send_request_error(request_id, RemoteErrorCode::Internal, error.to_string())?;
                        continue;
                    }
                };

                // Soft updates (e.g. alert acks, show_charts) are applied in place and streamed like in local mode.
                // Reset hosts are returned for the GUI to re-initialize, like local reload.
                let reset_hosts = if !runtime.apply_soft_update(&main_config, &hosts_config) {
                    reconfigure_and_resend_state(runtime, session, &main_config, &hosts_config)?
                }
                else {
                    Vec::new()
                };
                session.send_message(&ServerMessage::ApplyConfigResult { request_id, reset_hosts })?;
            }
            ClientMessage::StoreSecret {
                request_id,
                source_id,
                module_id,
                setting_key,
                secret_value,
            } => {
                let lookup_key = secrets_manager::secret_lookup_key(&module_id, &source_id, &setting_key);
                match runtime.secret_store.set(&lookup_key, &secret_value) {
                    Ok(()) => {
                        let placeholder = format!("{}{}", runtime.secret_store.identifier_prefix(), lookup_key);
                        session.send_message(&ServerMessage::StoreSecretResult { request_id, placeholder })?;
                    }
                    Err(error) => {
                        let code = match runtime.secret_store.status() {
                            Ok(SecretStoreStatus::Locked) => RemoteErrorCode::SecretStoreLocked,
                            _ => RemoteErrorCode::Internal,
                        };
                        session.send_request_error(request_id, code, error.to_string())?;
                    }
                }
            }
            ClientMessage::RemoveSecret {
                request_id,
                source_id,
                module_id,
                setting_key,
            } => {
                let lookup_key = secrets_manager::secret_lookup_key(&module_id, &source_id, &setting_key);
                match runtime.secret_store.delete(&lookup_key) {
                    Ok(()) => {
                        session.send_message(&ServerMessage::RemoveSecretResult { request_id })?;
                    }
                    Err(error) => {
                        let code = match runtime.secret_store.status() {
                            Ok(SecretStoreStatus::Locked) => RemoteErrorCode::SecretStoreLocked,
                            _ => RemoteErrorCode::Internal,
                        };
                        session.send_request_error(request_id, code, error.to_string())?;
                    }
                }
            }
            ClientMessage::SecretStoreAction { request_id, action } => {
                // Unlock / first init / re-init make secrets available for host config resolution.
                let needs_reconfigure = matches!(
                    runtime.secret_store.status(),
                    Ok(SecretStoreStatus::Locked | SecretStoreStatus::Uninitialized | SecretStoreStatus::NoKey)
                );
                let result = match &action {
                    SecretStoreAction::Unlock { passphrase } => runtime.secret_store.unlock_store(passphrase),
                    SecretStoreAction::Protect { passphrase } => runtime.secret_store.protect_store(passphrase),
                    SecretStoreAction::ChangePassphrase { old_passphrase, new_passphrase } => {
                        runtime.secret_store.change_store_passphrase(old_passphrase, new_passphrase)
                    }
                    SecretStoreAction::Unprotect { passphrase } => runtime.secret_store.unprotect_store(passphrase),
                    SecretStoreAction::Initialize { passphrase } => runtime.secret_store.initialize_store(passphrase),
                };

                if let Err(error) = result {
                    log::warn!("Secret store action failed: {}", error);
                    session.send_request_error(request_id, RemoteErrorCode::Internal, error.to_string())?;
                    continue;
                }

                // Reset hosts are intentionally not re-initialized; user or timer refreshes them.
                if needs_reconfigure {
                    let (main_config, hosts_config) = runtime.applied_config.clone();
                    reconfigure_and_resend_state(runtime, session, &main_config, &hosts_config)?;
                }
                session.send_message(&ServerMessage::SecretStoreActionResult {
                    request_id,
                    status: runtime.secret_store.status()?,
                })?;
            }
            ClientMessage::TerminalShellPlan {
                request_id,
                host_id,
                command_id,
                parameters,
            } => match runtime
                .core
                .command_handler
                .build_terminal_shell_plan(&host_id, &command_id, &parameters)
            {
                Ok(plan) => {
                    session.send_message(&ServerMessage::RemoteShellPlanResult { request_id, plan })?;
                }
                Err(error) => {
                    session.send_request_error(request_id, RemoteErrorCode::Internal, error.to_string())?;
                }
            },
            ClientMessage::RemoteEditorShellPlan { request_id, host_id, remote_file_path } => {
                match runtime.core.command_handler.build_editor_shell_plan(&host_id, &remote_file_path) {
                    Ok(plan) => {
                        session.send_message(&ServerMessage::RemoteShellPlanResult { request_id, plan })?;
                    }
                    Err(error) => {
                        session.send_request_error(request_id, RemoteErrorCode::Internal, error.to_string())?;
                    }
                }
            }
            ClientMessage::FileTransferPlan {
                request_id,
                host_id,
                command_id,
                remote_path,
            } => match runtime
                .core
                .command_handler
                .build_file_transfer_plan(&host_id, &command_id, &remote_path)
            {
                Ok(plan) => {
                    session.send_message(&ServerMessage::FileTransferPlanResult { request_id, plan })?;
                }
                Err(error) => {
                    session.send_request_error(request_id, RemoteErrorCode::Internal, error.to_string())?;
                }
            },
            ClientMessage::GetMetrics {
                request_id,
                host_id,
                monitor_id,
                start_time,
                end_time,
            } => match runtime.get_metrics(&host_id, &monitor_id, start_time, end_time) {
                Ok(invocation_id) => {
                    note_owned(ownership, [invocation_id]);
                    session.send_message(&ServerMessage::MetricsQuery { request_id, invocation_id })?;
                }
                Err(error) => {
                    session.send_request_error(request_id, RemoteErrorCode::Internal, error.to_string())?;
                }
            },
            ClientMessage::GetAlerts {
                request_id,
                host_id,
                monitor_id,
                search_text,
                start_time,
                end_time,
            } => match runtime.get_alerts(&host_id, &monitor_id, &search_text, start_time, end_time) {
                Ok(invocation_id) => {
                    note_owned(ownership, [invocation_id]);
                    session.send_message(&ServerMessage::MetricsQuery { request_id, invocation_id })?;
                }
                Err(error) => {
                    session.send_request_error(request_id, RemoteErrorCode::Internal, error.to_string())?;
                }
            },
        }
    }
}

pub struct CoreListener {
    socket_path: PathBuf,
    client_session_active: Arc<Mutex<bool>>,
    /// None is sent to wake up the receiver for shutdown.
    incoming: mpsc::Receiver<Option<UnixStream>>,
    incoming_sender: mpsc::Sender<Option<UnixStream>>,
    _accept_thread: thread::JoinHandle<()>,
}

impl CoreListener {
    pub fn bind(socket_path: PathBuf) -> Result<Self, LkError> {
        socket::prepare_socket_path(&socket_path)?;
        let listener = socket::bind_listener(&socket_path)?;

        let (incoming_tx, incoming_rx) = mpsc::channel();
        let incoming_sender = incoming_tx.clone();
        let client_session_active = Arc::new(Mutex::new(false));
        let accept_active = client_session_active.clone();

        let accept_thread = thread::spawn(move || loop {
            let stream = match listener.accept() {
                Ok((stream, _)) => stream,
                Err(error) => match error.kind() {
                    io::ErrorKind::Interrupted
                    | io::ErrorKind::ConnectionAborted
                    | io::ErrorKind::ConnectionReset
                    | io::ErrorKind::WouldBlock => {
                        log::debug!("Ignoring transient accept error: {}", error);
                        continue;
                    }
                    _ => {
                        log::error!("Accept failed: {}", error);
                        break;
                    }
                },
            };

            if let Err(error) = socket::verify_peer_uid(&stream) {
                log::warn!("Rejecting core client: {}", error);
                let _ = stream.shutdown(Shutdown::Both);
                continue;
            }

            {
                let mut active = accept_active.lock().unwrap();
                if *active {
                    drop(active);
                    reject_busy_client(stream);
                    continue;
                }
                *active = true;
            }

            if incoming_tx.send(Some(stream)).is_err() {
                if let Ok(mut active) = accept_active.lock() {
                    *active = false;
                }
                break;
            }
        });

        Ok(CoreListener {
            socket_path,
            client_session_active,
            incoming: incoming_rx,
            incoming_sender,
            _accept_thread: accept_thread,
        })
    }

    /// Returns None when shutdown was requested.
    pub fn recv(&self) -> Result<Option<UnixStream>, LkError> {
        self.incoming.recv().map_err(|_| LkError::other("Accept thread stopped"))
    }

    pub fn session_active_flag(&self) -> Arc<Mutex<bool>> {
        self.client_session_active.clone()
    }

    pub fn release_session_claim(&self) {
        if let Ok(mut active) = self.client_session_active.lock() {
            *active = false;
        }
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }
}

impl Drop for CoreListener {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_file(&self.socket_path) {
            if error.kind() != io::ErrorKind::NotFound {
                log::warn!("Failed to remove socket {}: {}", self.socket_path.display(), error);
            }
        }
    }
}

/// Blocks SIGTERM and SIGINT so that `CoreServer` can handle them for graceful shutdown.
/// Has to be created before spawning any threads since threads inherit the signal mask.
pub struct ShutdownSignals {
    signal_set: libc::sigset_t,
}

impl ShutdownSignals {
    pub fn block() -> io::Result<Self> {
        let mut signal_set = unsafe { std::mem::zeroed::<libc::sigset_t>() };
        let result = unsafe {
            libc::sigemptyset(&mut signal_set);
            libc::sigaddset(&mut signal_set, libc::SIGTERM);
            libc::sigaddset(&mut signal_set, libc::SIGINT);
            libc::pthread_sigmask(libc::SIG_BLOCK, &signal_set, std::ptr::null_mut())
        };

        if result != 0 {
            return Err(io::Error::from_raw_os_error(result));
        }
        Ok(ShutdownSignals { signal_set })
    }
}

/// Kept under one lock so a session starting during shutdown can't miss the shutdown request.
#[derive(Default)]
struct ActiveSession {
    stream: Option<UnixStream>,
    shutdown_requested: bool,
}

pub struct CoreServer {
    listener: CoreListener,
    runtime: CoreRuntime,
    active_session: Arc<Mutex<ActiveSession>>,
}

impl CoreServer {
    pub fn start(socket_path: PathBuf, runtime: CoreRuntime, shutdown_signals: ShutdownSignals) -> Result<(), LkError> {
        let listener = CoreListener::bind(socket_path)?;
        let active_session = Arc::new(Mutex::new(ActiveSession::default()));

        let wake_sender = listener.incoming_sender.clone();
        let signal_session = active_session.clone();
        thread::spawn(move || {
            let mut signal = 0;
            let result = unsafe { libc::sigwait(&shutdown_signals.signal_set, &mut signal) };
            if result != 0 {
                log::error!("Waiting for shutdown signals failed: {}", io::Error::from_raw_os_error(result));
                return;
            }

            log::info!("Received signal {}, shutting down", signal);
            let mut session = signal_session.lock().unwrap();
            session.shutdown_requested = true;
            if let Some(stream) = session.stream.take() {
                let _ = stream.shutdown(Shutdown::Both);
            }
            let _ = wake_sender.send(None);
        });

        let mut server = CoreServer { listener, runtime, active_session };
        server.run()
    }

    fn run(&mut self) -> Result<(), LkError> {
        log::info!("Listening on {}", self.listener.socket_path().display());

        while let Some(stream) = self.listener.recv()? {
            {
                let mut session = self.active_session.lock().unwrap();
                if session.shutdown_requested {
                    break;
                }
                session.stream = Some(stream.try_clone()?);
            }

            let session_active = self.listener.session_active_flag();
            let result = run_claimed_remote_client_session(stream, &mut self.runtime, &session_active);
            self.active_session.lock().unwrap().stream = None;

            if let Err(error) = result {
                log::error!("Client session failed: {}", error);
                if error.kind == ErrorKind::Fatal {
                    return Err(error);
                }
            }
        }

        log::info!("Core server stopped");
        Ok(())
    }
}
