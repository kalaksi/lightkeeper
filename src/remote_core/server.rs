/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io;
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::configuration::{Configuration, Groups, Hosts};
use crate::error::{ErrorKind, LkError};
use crate::frontend::UIUpdate;
use crate::remote_core::authorize::{authorize, AuthorizeDenial};
use crate::remote_core::protocol::{
    is_compatible_client,
    protocol_major,
    protocol_minor,
    read_message,
    ClientMessage,
    RemoteErrorCode,
    SecretStoreAction,
    ServerMessage,
    PROTOCOL_VERSION,
};
use crate::remote_core::runtime::CoreRuntime;
use crate::remote_core::session::RemoteSession;
use crate::remote_core::session_registry::{
    ClientSlots,
    RegisteredSession,
    SessionRegistry,
    SlotGuard,
    MAX_GUI_CLIENTS,
    MAX_MCP_CLIENTS,
};
use crate::remote_core::session_role::{client_message_request_id, SessionRole};
use crate::remote_core::socket;
use crate::remote_core::update_router::{
    host_update_without_private_command_data,
    server_message_for_session,
    update_recipients,
    UpdateRecipients,
};
use crate::secrets_manager::{self, SecretStoreStatus};

pub struct IncomingClient {
    pub stream: UnixStream,
    pub role: SessionRole,
}

const HANDSHAKE_READ_TIMEOUT: Duration = Duration::from_secs(5);
const MCP_RATE_LIMIT_ACTIONS: usize = 30;
const MCP_RATE_LIMIT_WINDOW: Duration = Duration::from_secs(60);

/// Events for the runtime-owned session loop.
enum RuntimeEvent {
    IncomingClient(IncomingClient),
    ClientMessage { client_id: u64, message: ClientMessage },
    Update(UIUpdate),
    ClientDisconnected { client_id: u64 },
    ClientReadError { client_id: u64, message: String },
    Shutdown,
}

enum ClientSlotLease {
    /// Acquire during/after handshake.
    AcquireOnConnect,
    /// Accept thread already called try_acquire.
    AlreadyHeld,
}

pub fn run_remote_client_session(
    stream: UnixStream,
    runtime: &mut CoreRuntime,
    client_slots: &Arc<ClientSlots>,
) -> Result<(), LkError> {
    run_remote_client_session_with_claim(stream, runtime, client_slots, ClientSlotLease::AcquireOnConnect, SessionRole::Full)
}

/// Runs several already-paired client streams on one runtime (integration tests).
/// Each stream must send `Connect` before its turn in the handshake sequence.
pub fn run_clients_for_test(runtime: &mut CoreRuntime, streams: Vec<UnixStream>) -> Result<(), LkError> {
    run_clients_for_test_as(runtime, streams.into_iter().map(|stream| (stream, SessionRole::Full)).collect())
}

/// Like `run_clients_for_test`, with an explicit role per stream (GUI + MCP coexistence tests).
pub fn run_clients_for_test_as(runtime: &mut CoreRuntime, clients: Vec<(UnixStream, SessionRole)>) -> Result<(), LkError> {
    let client_slots = ClientSlots::new();
    let mut registry = SessionRegistry::new();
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

    for (stream, role) in clients {
        if !client_slots.try_acquire(role) {
            runtime.clear_session_update_sender();
            let _ = update_bridge.join();
            return Err(LkError::other("Client limit reached"));
        }
        if let Err(error) = handshake_and_admit(stream, runtime, &mut registry, event_tx.clone(), role) {
            client_slots.release(role);
            runtime.clear_session_update_sender();
            let _ = update_bridge.join();
            return Err(error);
        }
    }

    let result = run_registry_event_loop(&event_rx, runtime, &mut registry);
    runtime.clear_session_update_sender();
    drop(registry);
    drop(event_rx);
    let _ = update_bridge.join();
    result
}

/// Runs a session for a stream whose session slot was already taken by the accept thread.
pub fn run_claimed_remote_client_session(
    stream: UnixStream,
    runtime: &mut CoreRuntime,
    client_slots: &Arc<ClientSlots>,
) -> Result<(), LkError> {
    run_claimed_remote_client_session_as(stream, runtime, client_slots, SessionRole::Full)
}

pub fn run_claimed_remote_client_session_as(
    stream: UnixStream,
    runtime: &mut CoreRuntime,
    client_slots: &Arc<ClientSlots>,
    role: SessionRole,
) -> Result<(), LkError> {
    run_remote_client_session_with_claim(stream, runtime, client_slots, ClientSlotLease::AlreadyHeld, role)
}

fn run_remote_client_session_with_claim(
    mut stream: UnixStream,
    runtime: &mut CoreRuntime,
    client_slots: &Arc<ClientSlots>,
    slot_lease: ClientSlotLease,
    role: SessionRole,
) -> Result<(), LkError> {
    let mut slot_guard = match slot_lease {
        ClientSlotLease::AlreadyHeld => SlotGuard::armed(client_slots.clone(), role),
        ClientSlotLease::AcquireOnConnect => SlotGuard::unarmed(client_slots.clone(), role),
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

    // Same major and client minor <= core minor. Reply with the client's version (negotiated dialect).
    if !is_compatible_client(protocol_version, PROTOCOL_VERSION) {
        let session = RemoteSession::new(stream.try_clone()?);
        session.send_error(
            RemoteErrorCode::UnsupportedVersion,
            format!(
                "Unsupported protocol version {} ({}.{}). lightkeeper-core {} uses {} ({}.{}).",
                protocol_version,
                protocol_major(protocol_version),
                protocol_minor(protocol_version),
                env!("CARGO_PKG_VERSION"),
                PROTOCOL_VERSION,
                protocol_major(PROTOCOL_VERSION),
                protocol_minor(PROTOCOL_VERSION),
            ),
        )?;
        return Ok(());
    }

    match slot_lease {
        ClientSlotLease::AcquireOnConnect => {
            if !client_slots.try_acquire(role) {
                reject_busy_client(stream.try_clone()?, role);
                return Ok(());
            }
            slot_guard.arm();
        }
        ClientSlotLease::AlreadyHeld => {}
    }

    stream.set_read_timeout(None)?;
    handle_connected_client_loop(stream, runtime, protocol_version, role)
}

/// Returns hosts whose state was reset, for the GUI to re-initialize like local reload.
/// If reconfigured, sends `InitialState` to the requesting session and every other connected GUI.
fn apply_config_and_resend_state(
    runtime: &mut CoreRuntime,
    session: &mut RemoteSession,
    registry: &mut SessionRegistry,
    main_config: &Configuration,
    hosts_config: &Hosts,
    force_reconfigure: bool,
) -> Result<Vec<String>, LkError> {
    // Update bus stays attached; start_timers pushes Timers through RuntimeEvent::Update.
    // Soft updates (e.g. alert acks, show_charts) are applied in place and streamed like in local mode.
    let Some(reset_hosts) = runtime.apply_config(main_config, hosts_config, force_reconfigure)
    else {
        return Ok(Vec::new());
    };
    let initial_state = ServerMessage::InitialState(runtime.core.host_manager.borrow().get_display_data());
    session.send_message(&initial_state)?;
    // Requester is temporarily removed from the registry while its message is handled.
    for client_id in registry.client_ids() {
        if let Some(other) = registry.get_mut(client_id) {
            if other.role != SessionRole::Full {
                continue;
            }
            other.session.send_message(&initial_state)?;
        }
    }
    Ok(reset_hosts)
}

fn reject_busy_client(stream: UnixStream, role: SessionRole) {
    let detail = match role {
        SessionRole::Full => {
            format!("Maximum number of desktop clients already connected ({MAX_GUI_CLIENTS})")
        }
        SessionRole::Mcp => {
            format!("Maximum number of MCP clients already connected ({MAX_MCP_CLIENTS})")
        }
    };
    let session = RemoteSession::new(stream);
    let _ = session.send_error(RemoteErrorCode::Busy, detail);
}

fn handle_connected_client_loop(
    stream: UnixStream,
    runtime: &mut CoreRuntime,
    negotiated_version: u16,
    role: SessionRole,
) -> Result<(), LkError> {
    let mut registry = SessionRegistry::new();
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

    let client_id = match admit_connected_client(stream, runtime, &mut registry, event_tx, negotiated_version, role) {
        Ok(client_id) => client_id,
        Err(error) => {
            runtime.clear_session_update_sender();
            let _ = update_bridge.join();
            return Err(error);
        }
    };

    let result = run_registry_event_loop(&event_rx, runtime, &mut registry);
    let _ = client_id;
    runtime.clear_session_update_sender();
    drop(registry);
    drop(event_rx);
    let _ = update_bridge.join();
    result
}

fn admit_connected_client(
    stream: UnixStream,
    runtime: &mut CoreRuntime,
    registry: &mut SessionRegistry,
    event_tx: mpsc::Sender<RuntimeEvent>,
    negotiated_version: u16,
    role: SessionRole,
) -> Result<u64, LkError> {
    // MCP sessions never take the GUI writable flag.
    let writable = role == SessionRole::Full && !registry.has_writable_session();
    let shutdown_stream = stream.try_clone()?;
    let session = RemoteSession::new(stream.try_clone()?);
    session.send_message(&ServerMessage::Connect {
        protocol_version: negotiated_version,
        secret_store_status: runtime.secret_store.status()?,
        writable,
    })?;

    // MCP uses GetMcpCapabilities instead of GUI InitialState/Timers, but still joins the
    // registry update fan-out for HostUpdate / Chart completions after execute and refresh.
    if role == SessionRole::Full {
        let display_data = runtime.core.host_manager.borrow().get_display_data();
        session.send_message(&ServerMessage::InitialState(display_data))?;
        let (hosts_secs_left, certs_secs_left) = runtime.core.monitor_manager.timers_secs_left();
        session.send_message(&ServerMessage::Timers { hosts_secs_left, certs_secs_left })?;
        if let Some((status, expiry)) = runtime.license_status() {
            session.send_message(&ServerMessage::LicenseStatus { status, expiry })?;
        }
        session.send_message(&ServerMessage::NotificationDeliveryFailures {
            failures: runtime.notification_delivery_failures(),
        })?;
    }

    let origin = socket::read_peer_identity(&stream).log_suffix();
    let client_id = registry.insert(RegisteredSession {
        session,
        shutdown_stream,
        writable,
        negotiated_version,
        role,
        recent_actions: VecDeque::new(),
        origin,
    });
    if let Some(registered) = registry.get(client_id) {
        log_client_session("connected", client_id, role, &registered.origin);
    }
    thread::spawn(move || client_read_loop(stream, client_id, event_tx));
    Ok(client_id)
}

fn log_client_session(action: &str, client_id: u64, role: SessionRole, origin: &str) {
    let client_label = format!("{}:{client_id}", role.as_str());
    if origin.is_empty() {
        log::info!("Client {client_label} {action}");
    }
    else {
        log::info!("Client {client_label} {action} ({origin})");
    }
}

fn client_read_loop(mut stream: UnixStream, client_id: u64, event_tx: mpsc::Sender<RuntimeEvent>) {
    loop {
        match read_message::<ClientMessage, _>(&mut stream) {
            Ok(message) => {
                if event_tx.send(RuntimeEvent::ClientMessage { client_id, message }).is_err() {
                    break;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
                let _ = event_tx.send(RuntimeEvent::ClientDisconnected { client_id });
                break;
            }
            Err(error) => {
                let _ = event_tx.send(RuntimeEvent::ClientReadError { client_id, message: error.to_string() });
                break;
            }
        }
    }
}

fn note_owned(ownership: &mut HashMap<u64, u64>, client_id: u64, ids: impl IntoIterator<Item = u64>) {
    for id in ids {
        ownership.insert(id, client_id);
    }
}

fn forget_delivered_ownership(registry: &mut SessionRegistry, update: &UIUpdate) {
    match update {
        // Keep ownership through HostUpdate so a following InvocationEvent still routes to the owner.
        UIUpdate::InvocationEvent(event) => {
            registry.invocation_ownership.remove(&event.invocation_id());
        }
        UIUpdate::Chart(response) => {
            registry.chart_ownership.remove(&response.request_id);
        }
        _ => {}
    }
}

fn dispatch_update(runtime: &mut CoreRuntime, registry: &mut SessionRegistry, update: UIUpdate) -> Result<(), LkError> {
    // Command output stays owner-only, but other GUIs still need the cleared pending command state.
    if let UIUpdate::Host(data) = &update {
        if data.new_command_result.is_some() {
            return dispatch_command_result_update(runtime, registry, data.clone());
        }
    }

    let recipients = update_recipients(
        &update,
        &registry.invocation_ownership,
        &registry.chart_ownership,
        registry.writable_client_id(),
    );

    match recipients {
        UpdateRecipients::All => {
            for (_id, registered) in registry.sessions() {
                let Some(message) = server_message_for_session(runtime, registered.role, update.clone())
                else {
                    continue;
                };
                if matches!(&message, ServerMessage::Error { .. }) {
                    log::error!("Stopping client sessions after a fatal core error");
                }
                // Slow / closed clients are dropped; keep fan-out going for the rest.
                if registered.session.send_update(message).is_err() {
                    let _ = registered.shutdown_stream.shutdown(Shutdown::Both);
                }
            }
        }
        UpdateRecipients::Owner(client_id) => {
            let role = match registry.get(client_id) {
                Some(registered) => registered.role,
                None => return Ok(()),
            };
            // Build the wire message before forgetting ownership so a role filter drop
            // (e.g. MCP host off) does not clear ownership without a delivery attempt.
            let Some(message) = server_message_for_session(runtime, role, update.clone())
            else {
                return Ok(());
            };
            forget_delivered_ownership(registry, &update);
            if let Some(registered) = registry.get(client_id) {
                if matches!(&message, ServerMessage::Error { .. }) {
                    log::error!("Stopping client sessions after a fatal core error");
                }
                if registered.session.send_update(message).is_err() {
                    let _ = registered.shutdown_stream.shutdown(Shutdown::Both);
                }
            }
        }
        UpdateRecipients::None => {}
    }
    Ok(())
}

fn dispatch_command_result_update(
    runtime: &mut CoreRuntime,
    registry: &SessionRegistry,
    data: crate::frontend::HostDisplayData,
) -> Result<(), LkError> {
    let invocation_id = data.new_command_result.as_ref().map(|(id, _)| *id).unwrap_or(0);
    let owner_id = registry.invocation_ownership.get(&invocation_id).copied().or_else(|| {
        if data.confirmation_requests.is_empty() {
            None
        }
        else {
            registry.writable_client_id()
        }
    });

    if let Some(owner_id) = owner_id {
        if let Some(role) = registry.get(owner_id).map(|registered| registered.role) {
            if let Some(message) = server_message_for_session(runtime, role, UIUpdate::Host(data.clone())) {
                if let Some(registered) = registry.get(owner_id) {
                    if registered.session.send_update(message).is_err() {
                        let _ = registered.shutdown_stream.shutdown(Shutdown::Both);
                    }
                }
            }
        }
    }

    let finished_command = data.new_command_result.clone().map(|(invocation_id, result)| {
        (invocation_id, data.host_state.host.name.clone(), result)
    });
    let shared = UIUpdate::Host(host_update_without_private_command_data(data));
    for (client_id, registered) in registry.sessions() {
        if Some(*client_id) == owner_id {
            continue;
        }
        let Some(message) = server_message_for_session(runtime, registered.role, shared.clone())
        else {
            continue;
        };
        if registered.session.send_update(message).is_err() {
            let _ = registered.shutdown_stream.shutdown(Shutdown::Both);
        }
    }

    if let Some((invocation_id, host_id, result)) = finished_command {
        let client_label = registry
            .invocation_ownership
            .get(&invocation_id)
            .and_then(|client_id| registry.get(*client_id).map(|registered| format!("{}:{client_id}", registered.role.as_str())))
            .unwrap_or_else(|| "core".to_string());
        runtime.core.refresh_monitors_after_command(&client_label, invocation_id, &host_id, &result);
    }

    Ok(())
}

fn run_registry_event_loop(
    events: &mpsc::Receiver<RuntimeEvent>,
    runtime: &mut CoreRuntime,
    registry: &mut SessionRegistry,
) -> Result<(), LkError> {
    loop {
        let event = match events.recv() {
            Ok(event) => event,
            Err(_) => return Ok(()),
        };

        match event {
            RuntimeEvent::IncomingClient(_) | RuntimeEvent::Shutdown => {
                // Single-session helper ignores server-level events.
                continue;
            }
            RuntimeEvent::Update(update) => {
                dispatch_update(runtime, registry, update)?;
            }
            RuntimeEvent::ClientDisconnected { client_id } => {
                if let Some(registered) = registry.remove(client_id) {
                    log_client_session("disconnected", client_id, registered.role, &registered.origin);
                }
                if registry.is_empty() {
                    return Ok(());
                }
            }
            RuntimeEvent::ClientReadError { client_id, message } => {
                // Reset after Disconnect is expected when the client_label closes with unread updates.
                if let Some(registered) = registry.remove(client_id) {
                    log_client_session("disconnected", client_id, registered.role, &registered.origin);
                    return Err(LkError::other(format!("Client {client_id} read failed: {message}")));
                }
            }
            RuntimeEvent::ClientMessage { client_id, message } => {
                let Some(mut registered) = registry.remove_session_keeping_ownership(client_id)
                else {
                    continue;
                };
                match handle_one_client_message(runtime, &mut registered, registry, client_id, message) {
                    Ok(true) => {
                        registry.reinsert(client_id, registered);
                    }
                    Ok(false) => {
                        // Socket shutdown from Drop triggers ClientDisconnected; session already gone.
                        log_client_session("disconnected", client_id, registered.role, &registered.origin);
                        registry.clear_ownership_for(client_id);
                        if registry.is_empty() {
                            return Ok(());
                        }
                    }
                    Err(error) => {
                        log_client_session("disconnected", client_id, registered.role, &registered.origin);
                        registry.clear_ownership_for(client_id);
                        return Err(error);
                    }
                }
            }
        }
    }
}

/// Sliding window limit for MCP execute and refresh requests. Records the request if allowed.
fn mcp_rate_limited(recent_actions: &mut VecDeque<Instant>, message: &ClientMessage) -> bool {
    match message {
        ClientMessage::ExecuteCommand { .. }
        | ClientMessage::RefreshHostMonitors { .. }
        | ClientMessage::RefreshPlatformInfo { .. }
        | ClientMessage::RefreshPlatformInfoAll { .. }
        | ClientMessage::RefreshMonitorsForCommand { .. }
        | ClientMessage::RefreshMonitorsOfCategory { .. } => {}
        _ => return false,
    }
    let now = Instant::now();
    while recent_actions
        .front()
        .is_some_and(|time| now.duration_since(*time) > MCP_RATE_LIMIT_WINDOW)
    {
        recent_actions.pop_front();
    }
    if recent_actions.len() >= MCP_RATE_LIMIT_ACTIONS {
        return true;
    }
    recent_actions.push_back(now);
    false
}

fn handle_one_client_message(
    runtime: &mut CoreRuntime,
    registered: &mut RegisteredSession,
    registry: &mut SessionRegistry,
    client_id: u64,
    message: ClientMessage,
) -> Result<bool, LkError> {
    let (writable, role) = (registered.writable, registered.role);
    let session = &mut registered.session;
    let client_label = format!("{}:{client_id}", role.as_str());
    let mut authorized = authorize(runtime, role, client_id, writable, &registry.invocation_ownership, &message);
    let rate_limited = authorized.is_ok() && role == SessionRole::Mcp && mcp_rate_limited(&mut registered.recent_actions, &message);
    if rate_limited {
        authorized = Err(AuthorizeDenial {
            code: RemoteErrorCode::InvalidRequest,
            detail: "too many execute or refresh requests, try again later".to_string(),
        });
    }
    if let Err(denial) = authorized {
        let level = if rate_limited { log::Level::Debug } else { log::Level::Warn };
        log::log!(level, "[{client_label}] Rejected: {}", denial.detail);
        if let Some(request_id) = client_message_request_id(&message) {
            session.send_request_error(request_id, denial.code, denial.detail)?;
        }
        else {
            session.send_error(denial.code, denial.detail)?;
        }
        return Ok(true);
    }

    match message {
        ClientMessage::Disconnect => return Ok(false),
        ClientMessage::Connect { .. } => {
            session.send_error(RemoteErrorCode::InvalidRequest, "Connect may only be sent once")?;
        }
        ClientMessage::ExecuteCommand {
            request_id,
            host_id,
            command_id,
            parameters,
        } => match runtime.core.command_handler.execute(&client_label, &host_id, &command_id, &parameters) {
            Ok(invocation_id) => {
                note_owned(&mut registry.invocation_ownership, client_id, [invocation_id]);
                session.send_message(&ServerMessage::ExecuteCommand { request_id, invocation_id })?;
            }
            Err(error) => {
                log::debug!("[{client_label}][{host_id}][{command_id}] Failed: {error}");
                session.send_request_error(request_id, RemoteErrorCode::Internal, error.to_string())?;
            }
        },
        ClientMessage::CommandsForHost { request_id, host_id } => {
            let mut commands = runtime.core.command_handler.get_commands_for_host(host_id.clone());
            if role == SessionRole::Mcp {
                let allowed = runtime.mcp_allowed_command_ids(&host_id);
                commands.retain(|command_id, _| allowed.contains(command_id));
            }
            session.send_message(&ServerMessage::CommandsForHost {
                request_id,
                host_id: host_id.clone(),
                commands,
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
            runtime.core.command_handler.verify_host_key(&client_label, &host_id, &connector_id, &key_id);
            session.send_message(&ServerMessage::Ack { request_id })?;
        }
        ClientMessage::InterruptInvocation { request_id, invocation_id } => {
            // Intentional: any GUI may interrupt any invocation, including another GUI or MCP session.
            // MCP may only interrupt its own (checked in authorize).
            runtime.core.command_handler.interrupt_invocation(&client_label, invocation_id);
            session.send_message(&ServerMessage::Ack { request_id })?;
        }
        ClientMessage::RefreshHostMonitors { request_id, host_id } => {
            let mut invocation_ids = Vec::new();
            if role == SessionRole::Mcp {
                let allowed = runtime
                    .mcp_effective_for_host(&host_id)
                    .map(|effective| effective.monitors.clone())
                    .unwrap_or_default();
                invocation_ids = runtime.core.monitor_manager.refresh_monitors_filtered(&client_label, &host_id, Some(&allowed));
            }
            else {
                for category in runtime.core.monitor_manager.get_all_host_categories(&host_id) {
                    invocation_ids.extend(
                        runtime.core.monitor_manager.refresh_monitors_of_category(&client_label, &host_id, &category),
                    );
                }
            }
            note_owned(&mut registry.invocation_ownership, client_id, invocation_ids.iter().copied());
            // MCP needs invocation ids to wait for InvocationEvent; GUI keeps Ack.
            if role == SessionRole::Mcp {
                session.send_message(&ServerMessage::RefreshInvocationIds { request_id, invocation_ids })?;
            }
            else {
                session.send_message(&ServerMessage::Ack { request_id })?;
            }
        }
        ClientMessage::RefreshPlatformInfo { request_id, host_id } => {
            runtime.core.monitor_manager.refresh_platform_info(&client_label, &host_id);
            session.send_message(&ServerMessage::Ack { request_id })?;
        }
        ClientMessage::RefreshPlatformInfoAll { request_id } => {
            let host_ids = if role == SessionRole::Mcp {
                let mut refreshed = Vec::new();
                for host_id in runtime.mcp_exposed_host_ids() {
                    runtime.core.monitor_manager.refresh_platform_info(&client_label, &host_id);
                    refreshed.push(host_id);
                }
                refreshed
            }
            else {
                runtime.core.monitor_manager.refresh_platform_info_all(&client_label)
            };
            session.send_message(&ServerMessage::InitializeHostsResult { request_id, host_ids })?;
        }
        ClientMessage::RefreshMonitorsForCommand { request_id, host_id, command_id } => {
            let allowed_monitors = if role == SessionRole::Mcp {
                runtime.mcp_effective_for_host(&host_id).map(|effective| effective.monitors.clone())
            }
            else {
                None
            };
            let invocation_ids = match runtime.core.command_handler.get_command_for_host(&host_id, &command_id) {
                None => Vec::new(),
                Some(command) => {
                    if command.display_options.parent_id.is_empty() {
                        runtime.core.monitor_manager.refresh_monitors_of_category_filtered(
                            &client_label,
                            &host_id,
                            &command.display_options.category,
                            allowed_monitors.as_ref(),
                        )
                    }
                    else if allowed_monitors
                        .as_ref()
                        .map(|ids| ids.contains(&command.display_options.parent_id))
                        .unwrap_or(true)
                    {
                        runtime.core.monitor_manager.refresh_monitors_by_id_filtered(
                            &client_label,
                            &host_id,
                            &command.display_options.parent_id,
                            allowed_monitors.as_ref(),
                        )
                    }
                    else {
                        Vec::new()
                    }
                }
            };
            note_owned(&mut registry.invocation_ownership, client_id, invocation_ids.iter().copied());
            session.send_message(&ServerMessage::RefreshInvocationIds { request_id, invocation_ids })?;
        }
        ClientMessage::RefreshMonitorsOfCategory { request_id, host_id, category } => {
            let allowed_monitors = if role == SessionRole::Mcp {
                runtime.mcp_effective_for_host(&host_id).map(|effective| effective.monitors.clone())
            }
            else {
                None
            };
            let invocation_ids =
                runtime
                    .core
                    .monitor_manager
                    .refresh_monitors_of_category_filtered(&client_label, &host_id, &category, allowed_monitors.as_ref());
            note_owned(&mut registry.invocation_ownership, client_id, invocation_ids.iter().copied());
            session.send_message(&ServerMessage::RefreshInvocationIds { request_id, invocation_ids })?;
        }
        ClientMessage::RefreshCertificateMonitors { request_id } => {
            let invocation_ids = runtime.core.monitor_manager.refresh_certificate_monitors(&client_label);
            note_owned(&mut registry.invocation_ownership, client_id, invocation_ids.iter().copied());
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
                .download_editable_file(&client_label, &host_id, &command_id, &remote_file_path)
            {
                Ok((invocation_id, _)) => {
                    note_owned(&mut registry.invocation_ownership, client_id, [invocation_id]);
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
                .and_then(|path| runtime.core.command_handler.upload_file(&client_label, &host_id, &command_id, &path, force))
            {
                Ok(invocation_id) => {
                    note_owned(&mut registry.invocation_ownership, client_id, [invocation_id]);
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
                    return Ok(true);
                }
            };

            // Applying is done separately with ApplyConfig, like local reload.
            if let Err(error) = Configuration::write_all_configs_transactional(&runtime.config_dir, &main, &hosts, &groups) {
                session.send_request_error(request_id, RemoteErrorCode::Internal, error.to_string())?;
                return Ok(true);
            }
            session.send_message(&ServerMessage::WriteConfigOk { request_id })?;
        }
        ClientMessage::ApplyConfig { request_id } => {
            let (main_config, hosts_config) = match Configuration::read(&runtime.config_dir) {
                Ok((main_config, hosts_config, _groups)) => (main_config, hosts_config),
                Err(error) => {
                    session.send_request_error(request_id, RemoteErrorCode::Internal, error.to_string())?;
                    return Ok(true);
                }
            };

            // Reset hosts are returned for the GUI to re-initialize, like local reload.
            let reset_hosts = apply_config_and_resend_state(runtime, session, registry, &main_config, &hosts_config, false)?;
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
                return Ok(true);
            }

            // Reset hosts are intentionally not re-initialized; user or timer refreshes them.
            if needs_reconfigure {
                let (main_config, hosts_config) = runtime.applied_config.clone();
                apply_config_and_resend_state(runtime, session, registry, &main_config, &hosts_config, true)?;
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
                note_owned(&mut registry.chart_ownership, client_id, [invocation_id]);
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
                note_owned(&mut registry.chart_ownership, client_id, [invocation_id]);
                session.send_message(&ServerMessage::MetricsQuery { request_id, invocation_id })?;
            }
            Err(error) => {
                session.send_request_error(request_id, RemoteErrorCode::Internal, error.to_string())?;
            }
        },
        ClientMessage::GetMcpCapabilities { request_id } => {
            session.send_message(&ServerMessage::McpCapabilities {
                request_id,
                capabilities: runtime.mcp_capabilities(),
            })?;
        }
        ClientMessage::GetMcpHostStatus { request_id, host_id } => {
            if let Some(status) = runtime.mcp_host_status(&host_id) {
                session.send_message(&ServerMessage::McpHostStatus { request_id, status })?;
            }
            else {
                session.send_request_error(
                    request_id,
                    RemoteErrorCode::InvalidRequest,
                    format!("host '{host_id}' is not available over MCP"),
                )?;
            }
        }
        ClientMessage::TestNotification { request_id } => {
            runtime.send_test_notification();
            session.send_message(&ServerMessage::Ack { request_id })?;
        }
    }
    Ok(true)
}

pub struct CoreListener {
    socket_paths: Vec<PathBuf>,
    client_slots: Arc<ClientSlots>,
    /// None is sent to wake up the receiver for shutdown.
    incoming: Option<mpsc::Receiver<Option<IncomingClient>>>,
    incoming_sender: mpsc::Sender<Option<IncomingClient>>,
    _accept_threads: Vec<thread::JoinHandle<()>>,
}

impl CoreListener {
    pub fn bind(socket_path: PathBuf) -> Result<Self, LkError> {
        Self::bind_sockets(vec![(socket_path, SessionRole::Full, None)])
    }

    /// Each entry is `(path, role, optional MCP socket_group)`. Group is required for `SessionRole::Mcp`.
    pub fn bind_sockets(sockets: Vec<(PathBuf, SessionRole, Option<String>)>) -> Result<Self, LkError> {
        if sockets.is_empty() {
            return Err(LkError::other("At least one core socket is required"));
        }

        let mut bound: Vec<(PathBuf, SessionRole, std::os::unix::net::UnixListener)> = Vec::new();
        for (socket_path, role, socket_group) in sockets {
            let bind_result = match (role, socket_group) {
                (SessionRole::Full, _) => socket::bind_core(&socket_path).map_err(LkError::from),
                (SessionRole::Mcp, Some(group)) => socket::bind_mcp(&socket_path, &group).map_err(LkError::from),
                (SessionRole::Mcp, None) => Err(LkError::other("MCP socket requires socket_group")),
            };

            match bind_result {
                Ok(listener) => bound.push((socket_path, role, listener)),
                Err(error) => {
                    for (path, _, _) in &bound {
                        let _ = fs::remove_file(path);
                    }
                    return Err(error);
                }
            }
        }

        let (incoming_tx, incoming_rx) = mpsc::channel();
        let incoming_sender = incoming_tx.clone();
        let client_slots = Arc::new(ClientSlots::new());
        let mut socket_paths = Vec::new();
        let mut accept_threads = Vec::new();

        for (socket_path, role, listener) in bound {
            let accept_slots = client_slots.clone();
            let incoming_tx = incoming_tx.clone();
            let path_for_log = socket_path.clone();
            accept_threads.push(thread::spawn(move || {
                accept_loop(listener, role, path_for_log, accept_slots, incoming_tx)
            }));
            socket_paths.push(socket_path);
        }

        Ok(CoreListener {
            socket_paths,
            client_slots,
            incoming: Some(incoming_rx),
            incoming_sender,
            _accept_threads: accept_threads,
        })
    }

    /// Returns None when shutdown was requested.
    pub fn recv(&self) -> Result<Option<IncomingClient>, LkError> {
        let incoming = self
            .incoming
            .as_ref()
            .ok_or_else(|| LkError::other("Incoming receiver already taken"))?;
        incoming.recv().map_err(|_| LkError::other("Accept thread stopped"))
    }

    pub fn take_incoming(&mut self) -> Result<mpsc::Receiver<Option<IncomingClient>>, LkError> {
        self.incoming
            .take()
            .ok_or_else(|| LkError::other("Incoming receiver already taken"))
    }

    pub fn client_slots(&self) -> Arc<ClientSlots> {
        self.client_slots.clone()
    }

    pub fn release_session_claim(&self) {
        self.release_session_claim_role(SessionRole::Full)
    }

    pub fn release_session_claim_role(&self, role: SessionRole) {
        self.client_slots.release(role)
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_paths[0]
    }

    pub fn socket_paths(&self) -> &[PathBuf] {
        &self.socket_paths
    }
}

fn accept_loop(
    listener: std::os::unix::net::UnixListener,
    role: SessionRole,
    socket_path: PathBuf,
    accept_slots: Arc<ClientSlots>,
    incoming_tx: mpsc::Sender<Option<IncomingClient>>,
) {
    loop {
        let stream = match listener.accept() {
            Ok((stream, _)) => stream,
            Err(error) => match error.kind() {
                io::ErrorKind::Interrupted
                | io::ErrorKind::ConnectionAborted
                | io::ErrorKind::ConnectionReset
                | io::ErrorKind::WouldBlock => {
                    log::debug!("Ignoring transient accept error on {}: {}", socket_path.display(), error);
                    continue;
                }
                _ => {
                    log::error!("Accept failed on {}: {}", socket_path.display(), error);
                    break;
                }
            },
        };

        if role == SessionRole::Full {
            if let Err(error) = socket::verify_peer_uid(&stream) {
                log::warn!("Rejecting core client: {}", error);
                let _ = stream.shutdown(Shutdown::Both);
                continue;
            }
        }

        if !accept_slots.try_acquire(role) {
            reject_busy_client(stream, role);
            continue;
        }

        if incoming_tx.send(Some(IncomingClient { stream, role })).is_err() {
            accept_slots.release(role);
            break;
        }
    }
}

impl Drop for CoreListener {
    fn drop(&mut self) {
        for socket_path in &self.socket_paths {
            if let Err(error) = fs::remove_file(socket_path) {
                if error.kind() != io::ErrorKind::NotFound {
                    log::warn!("Failed to remove socket {}: {}", socket_path.display(), error);
                }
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
struct ActiveSessions {
    streams: HashMap<u64, UnixStream>,
    shutdown_requested: bool,
}

pub struct CoreServer {
    listener: CoreListener,
    runtime: CoreRuntime,
    active_sessions: Arc<Mutex<ActiveSessions>>,
}

impl CoreServer {
    pub fn start(socket_path: PathBuf, runtime: CoreRuntime, shutdown_signals: ShutdownSignals) -> Result<(), LkError> {
        Self::start_with_mcp(socket_path, None, runtime, shutdown_signals)
    }

    /// When `mcp` is set, also listens on that path with an MCP session role (group-owned socket).
    /// A bad MCP group/path disables only the MCP listener; `core.sock` still starts.
    pub fn start_with_mcp(
        socket_path: PathBuf,
        mcp: Option<(PathBuf, String)>,
        runtime: CoreRuntime,
        shutdown_signals: ShutdownSignals,
    ) -> Result<(), LkError> {
        let listener = match mcp {
            Some((mcp_path, socket_group)) => {
                let with_mcp = vec![
                    (socket_path.clone(), SessionRole::Full, None),
                    (mcp_path, SessionRole::Mcp, Some(socket_group)),
                ];
                match CoreListener::bind_sockets(with_mcp) {
                    Ok(listener) => listener,
                    Err(error) => {
                        log::error!("MCP socket failed ({}); continuing with core.sock only", error);
                        CoreListener::bind(socket_path)?
                    }
                }
            }
            None => CoreListener::bind(socket_path)?,
        };
        let active_sessions = Arc::new(Mutex::new(ActiveSessions::default()));

        let wake_sender = listener.incoming_sender.clone();
        let signal_sessions = active_sessions.clone();
        thread::spawn(move || {
            let mut signal = 0;
            let result = unsafe { libc::sigwait(&shutdown_signals.signal_set, &mut signal) };
            if result != 0 {
                log::error!("Waiting for shutdown signals failed: {}", io::Error::from_raw_os_error(result));
                return;
            }

            log::info!("Received signal {}, shutting down", signal);
            let mut sessions = signal_sessions.lock().unwrap();
            sessions.shutdown_requested = true;
            for (_client_id, stream) in sessions.streams.drain() {
                let _ = stream.shutdown(Shutdown::Both);
            }
            let _ = wake_sender.send(None);
        });

        let mut server = CoreServer { listener, runtime, active_sessions };
        server.run()
    }

    fn run(&mut self) -> Result<(), LkError> {
        for path in self.listener.socket_paths() {
            log::info!(
                "Listening on {} (max {} GUI / {} MCP clients)",
                path.display(),
                MAX_GUI_CLIENTS,
                MAX_MCP_CLIENTS,
            );
        }

        let (event_tx, event_rx) = mpsc::channel();
        let (update_tx, update_rx) = mpsc::channel();
        self.runtime.attach_session_updates(update_tx, false);
        let update_event_tx = event_tx.clone();
        let update_bridge = thread::spawn(move || {
            while let Ok(update) = update_rx.recv() {
                if update_event_tx.send(RuntimeEvent::Update(update)).is_err() {
                    break;
                }
            }
        });

        let incoming = self.listener.take_incoming()?;
        let incoming_event_tx = event_tx.clone();
        thread::spawn(move || {
            while let Ok(message) = incoming.recv() {
                match message {
                    Some(client) => {
                        if incoming_event_tx.send(RuntimeEvent::IncomingClient(client)).is_err() {
                            break;
                        }
                    }
                    None => {
                        let _ = incoming_event_tx.send(RuntimeEvent::Shutdown);
                        break;
                    }
                }
            }
        });

        let client_slots = self.listener.client_slots();
        let mut registry = SessionRegistry::new();
        let result = self.run_multi_client_loop(&event_rx, &mut registry, &client_slots, event_tx);

        self.runtime.clear_session_update_sender();
        drop(event_rx);
        let _ = update_bridge.join();
        result
    }

    fn run_multi_client_loop(
        &mut self,
        events: &mpsc::Receiver<RuntimeEvent>,
        registry: &mut SessionRegistry,
        client_slots: &Arc<ClientSlots>,
        event_tx: mpsc::Sender<RuntimeEvent>,
    ) -> Result<(), LkError> {
        loop {
            let event = match events.recv() {
                Ok(event) => event,
                Err(_) => break,
            };

            match event {
                RuntimeEvent::Shutdown => break,
                RuntimeEvent::IncomingClient(incoming) => {
                    let role = incoming.role;
                    {
                        let sessions = self.active_sessions.lock().unwrap();
                        if sessions.shutdown_requested {
                            client_slots.release(role);
                            break;
                        }
                    }

                    match handshake_and_admit(incoming.stream, &mut self.runtime, registry, event_tx.clone(), role) {
                        Ok(client_id) => {
                            if let Some(registered) = registry.get(client_id) {
                                if let Ok(clone) = registered.shutdown_stream.try_clone() {
                                    self.active_sessions.lock().unwrap().streams.insert(client_id, clone);
                                }
                            }
                        }
                        Err(error) => {
                            client_slots.release(role);
                            log::error!("Client admit failed: {}", error);
                            if error.kind == ErrorKind::Fatal {
                                return Err(error);
                            }
                        }
                    }
                }
                RuntimeEvent::Update(update) => {
                    dispatch_update(&mut self.runtime, registry, update)?;
                }
                RuntimeEvent::ClientDisconnected { client_id } => {
                    self.active_sessions.lock().unwrap().streams.remove(&client_id);
                    // Only release when the session was still registered (Disconnect path already released).
                    if let Some(registered) = registry.remove(client_id) {
                        log_client_session("disconnected", client_id, registered.role, &registered.origin);
                        client_slots.release(registered.role);
                    }
                }
                RuntimeEvent::ClientReadError { client_id, message } => {
                    self.active_sessions.lock().unwrap().streams.remove(&client_id);
                    if let Some(registered) = registry.remove(client_id) {
                        log_client_session("disconnected", client_id, registered.role, &registered.origin);
                        client_slots.release(registered.role);
                    }
                    log::error!("Client {client_id} read failed: {message}");
                }
                RuntimeEvent::ClientMessage { client_id, message } => {
                    let Some(mut registered) = registry.remove_session_keeping_ownership(client_id)
                    else {
                        continue;
                    };
                    match handle_one_client_message(&mut self.runtime, &mut registered, registry, client_id, message) {
                        Ok(true) => {
                            registry.reinsert(client_id, registered);
                        }
                        Ok(false) => {
                            let role = registered.role;
                            log_client_session("disconnected", client_id, role, &registered.origin);
                            self.active_sessions.lock().unwrap().streams.remove(&client_id);
                            registry.clear_ownership_for(client_id);
                            client_slots.release(role);
                        }
                        Err(error) => {
                            let role = registered.role;
                            log_client_session("disconnected", client_id, role, &registered.origin);
                            self.active_sessions.lock().unwrap().streams.remove(&client_id);
                            registry.clear_ownership_for(client_id);
                            client_slots.release(role);
                            log::error!("Client {client_id} failed: {}", error);
                            if error.kind == ErrorKind::Fatal {
                                return Err(error);
                            }
                        }
                    }
                }
            }
        }

        for client_id in registry.client_ids() {
            if let Some(registered) = registry.get(client_id) {
                log_client_session("disconnected", client_id, registered.role, &registered.origin);
            }
        }
        log::info!("Core server stopped");
        Ok(())
    }
}

fn handshake_and_admit(
    mut stream: UnixStream,
    runtime: &mut CoreRuntime,
    registry: &mut SessionRegistry,
    event_tx: mpsc::Sender<RuntimeEvent>,
    role: SessionRole,
) -> Result<u64, LkError> {
    stream.set_read_timeout(Some(HANDSHAKE_READ_TIMEOUT))?;

    let protocol_version = match read_message::<ClientMessage, _>(&mut stream) {
        Ok(ClientMessage::Connect { protocol_version }) => protocol_version,
        Ok(_) => {
            let session = RemoteSession::new(stream.try_clone()?);
            session.send_error(RemoteErrorCode::InvalidRequest, "Expected connect as the first message")?;
            return Err(LkError::other("Invalid first message"));
        }
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
            return Err(LkError::other("Client disconnected during handshake"));
        }
        Err(error) if error.kind() == io::ErrorKind::TimedOut || error.kind() == io::ErrorKind::WouldBlock => {
            return Err(LkError::other("Client handshake timed out"));
        }
        Err(error) => return Err(error.into()),
    };

    if !is_compatible_client(protocol_version, PROTOCOL_VERSION) {
        let session = RemoteSession::new(stream.try_clone()?);
        session.send_error(
            RemoteErrorCode::UnsupportedVersion,
            format!(
                "Unsupported protocol version {} ({}.{}). lightkeeper-core {} uses {} ({}.{}).",
                protocol_version,
                protocol_major(protocol_version),
                protocol_minor(protocol_version),
                env!("CARGO_PKG_VERSION"),
                PROTOCOL_VERSION,
                protocol_major(PROTOCOL_VERSION),
                protocol_minor(PROTOCOL_VERSION),
            ),
        )?;
        return Err(LkError::other("Unsupported protocol version"));
    }

    stream.set_read_timeout(None)?;
    let send_config_errors = registry.is_empty();
    if send_config_errors {
        // Config errors were not attached at server start; send to the first client via host_manager.
        let (config_tx, config_rx) = mpsc::channel();
        runtime.core.host_manager.borrow().send_config_errors(&config_tx);
        drop(config_tx);
        while let Ok(update) = config_rx.try_recv() {
            let _ = event_tx.send(RuntimeEvent::Update(update));
        }
    }
    admit_connected_client(stream, runtime, registry, event_tx, protocol_version, role)
}
