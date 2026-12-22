/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::path::PathBuf;
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Condvar, MutexGuard};
use std::time::{Duration, Instant};
use std::sync::Mutex;
use std::{
    net::TcpStream,
    net::ToSocketAddrs,
    collections::HashMap,
    path::Path,
    io::{Read, Write},
};

use base64::Engine;
use hex::FromHex;
use chrono::Utc;
use ssh2;
use crate::{error::*, file_handler};
use crate::secrets_manager::Secret;
use crate::file_handler::FileMetadata;
use crate::utils::{sha256, strip_newline};
use lightkeeper_module::connection_module;
use crate::module::*;
use crate::module::connection::*;

static MODULE_NAME: &str = "ssh";
const SESSION_WAIT_WARNING_INTERVAL: Duration = Duration::from_secs(120);
const PARTIAL_READ_TIMEOUT_MS: u32 = 2000;
const DISCONNECT_READ_TIMEOUT_MS: u32 = 10000;


#[connection_module(
    name="ssh",
    version="0.0.1",
    description="Sends commands and file requests over SSH.",
    settings={
      port => "Port of the SSH server. Default: 22.",
      username => "Username for the SSH connection. Default: root.",
      private_key_path => "Path to the private key file for the SSH connection. Default: empty.",
      connection_timeout => "Timeout (in seconds) for the SSH connection. Default: 15.",
      agent_key_identifier => "Identifier for selecting key from ssh-agent. This is the comment part of the \
                               key (e.g. user@desktop). Default: empty (all keys are tried).",
      verify_host_key => "Whether to verify the host key using a known_hosts-file. Default: true.",
      custom_known_hosts_path => "Path to a custom known_hosts file. Default: (inside configuration directory).",
      parallel_sessions => "Number of parallel login sessions. Improves performance. Default: 2.",
    },
    secrets={
      password => "Password for the SSH connection. Default: empty (not used).",
      private_key_passphrase => "Passphrase for the private key file. Default: empty.",
    }
)]
/// SSH connection module. Manages parallel SSH sessions internally.
pub struct Ssh2 {
    address: Arc<Mutex<String>>,
    port: Arc<Mutex<u16>>,
    username: String,
    password: Option<Secret>,
    private_key_path: Option<String>,
    private_key_passphrase: Option<Secret>,
    agent_key_identifier: Option<String>,
    connection_timeout: u16,
    verify_host_key: bool,
    custom_known_hosts_path: Option<PathBuf>,

    available_sessions: Arc<Vec<Mutex<SessionData>>>,
    /// Notified when a session is released. Has to be locked while scanning for a free session so releases
    /// between the scan and the wait aren't missed.
    session_released: Arc<(Mutex<()>, Condvar)>,
}

/// Notifies waiters in `wait_for_session` when the session is released.
struct SessionGuard<'a> {
    session_data: Option<MutexGuard<'a, SessionData>>,
    session_released: &'a (Mutex<()>, Condvar),
}

impl Deref for SessionGuard<'_> {
    type Target = SessionData;

    fn deref(&self) -> &SessionData {
        self.session_data.as_ref().unwrap()
    }
}

impl DerefMut for SessionGuard<'_> {
    fn deref_mut(&mut self) -> &mut SessionData {
        self.session_data.as_mut().unwrap()
    }
}

impl Drop for SessionGuard<'_> {
    fn drop(&mut self) {
        // Session has to be unlocked before notifying.
        self.session_data.take();
        let (lock, condvar) = self.session_released;
        let _released = lock.lock().unwrap();
        condvar.notify_all();
    }
}

pub struct SessionData {
    is_initialized: bool,
    session: ssh2::Session,
    open_channel: Option<ssh2::Channel>,
    // For incomplete invocations, tag with the invocation ID.
    invocation_id: u64,
}

impl Module for Ssh2 {
    fn new(settings: &HashMap<String, String>) -> Self {
        let parallel_sessions = settings.get("parallel_sessions")
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(2);

        let mut available_sessions = Vec::new();

        for _ in 0..parallel_sessions {
            available_sessions.push(Mutex::new(SessionData {
                is_initialized: false,
                session: ssh2::Session::new().expect("Unable to initialize SSH sessions."),
                open_channel: None,
                invocation_id: 0,
            }));
        }

        Ssh2 {
            address: Arc::new(Mutex::new(String::from("0.0.0.0"))),
            port: Arc::new(Mutex::new(settings.get("port").and_then(|value| value.parse::<u16>().ok()).unwrap_or(22))),
            username: settings.get("username").unwrap_or(&String::from("root")).clone(),
            password: settings.get("password").filter(|value| !value.is_empty()).cloned().map(Secret::new),
            private_key_path: settings.get("private_key_path").filter(|path| !path.is_empty()).cloned(),
            private_key_passphrase: settings.get("private_key_passphrase").filter(|value| !value.is_empty()).cloned().map(Secret::new),
            agent_key_identifier: settings.get("agent_key_identifier").filter(|value| !value.is_empty()).cloned(),
            connection_timeout: settings.get("connection_timeout").and_then(|value| value.parse::<u16>().ok()).unwrap_or(15),
            verify_host_key: settings.get("verify_host_key").and_then(|value| value.parse::<bool>().ok()).unwrap_or(true),
            custom_known_hosts_path: settings.get("custom_known_hosts_path").map(|path| PathBuf::from(path)),
            available_sessions: Arc::new(available_sessions),
            session_released: Arc::new((Mutex::new(()), Condvar::new())),
        }
    }
}

impl ConnectionModule for Ssh2 {
    fn set_target(&self, address: &str) {
        let mut mutex_address = self.address.lock().unwrap();
         *mutex_address = address.to_string();
    }

    fn send_message(&self, message: &str) -> Result<ResponseMessage, LkError> {
        let mut response = self.send_message_binary(message, &[])?;
        response.message = String::from_utf8_lossy(&response.data).to_string();
        response.data = Vec::new();

        Ok(response)
    }

    fn send_message_partial(&self, message: &str, invocation_id: u64) -> Result<ResponseMessage, LkError> {
        let mut session_data = self.wait_for_session(0, true)?;

        let mut channel = match session_data.session.channel_session() {
            Ok(channel) => channel,
            Err(error) => {
                // Error is likely duo to disconnected or timeouted session. Try to reconnect once.
                log::error!("Reconnecting channel due to error: {}", error);
                self.reconnect(&mut session_data)
                    .map_err(|error| format!("Error reconnecting: {}", error))?;

                session_data.session.channel_session()
                    .map_err(|error| format!("Error opening channel: {}", error))?
            }
        };

        // Merge stderr etc. to the same stream as stdout.
        channel.handle_extended_data(ssh2::ExtendedData::Merge)
            .map_err(|error| LkError::other(error.to_string()))?;

        // Used to enable sending CTRL-C to the command.
        channel.request_pty("dumb", None, None)?;
        
        channel.exec(message)
            .map_err(|error| format!("Error executing command '{}': {}", message, error))?;

        let prev_timeout = session_data.session.timeout();
        session_data.session.set_timeout(PARTIAL_READ_TIMEOUT_MS);

        let mut buffer = [0u8; 1024];
        let read_result = channel.read(&mut buffer);

        session_data.session.set_timeout(prev_timeout);

        let output = match read_result {
            Ok(bytes_read) => String::from_utf8_lossy(&buffer[..bytes_read]).to_string(),
            Err(ref e) if e.kind() == std::io::ErrorKind::TimedOut => {
                session_data.invocation_id = invocation_id;
                session_data.open_channel = Some(channel);
                return Ok(ResponseMessage::new_partial(String::new()));
            },
            Err(error) => {
                session_data.invocation_id = 0;
                return Err(LkError::other(format!("Invalid output received: {}", error)));
            },
        };

        if channel.eof() {
            let exit_status = channel.exit_status().unwrap_or(-1);
            channel.wait_close()
                   .map_err(|error| format!("Error while closing channel: {}", error))?;

            Ok(ResponseMessage::new(strip_newline(&output), exit_status))
        }
        else {
            session_data.invocation_id = invocation_id;
            session_data.open_channel = Some(channel);
            Ok(ResponseMessage::new_partial(output))
        }
    }

    fn send_message_binary(&self, command: &str, stdin_data: &[u8]) -> Result<ResponseMessage, LkError> {
        if command.is_empty() {
            return Ok(ResponseMessage::empty());
        }

        let mut session_data = self.wait_for_session(0, true)?;

        let mut channel = match session_data.session.channel_session() {
            Ok(channel) => channel,
            Err(error) => {
                log::error!("Reconnecting channel due to error: {}", error);
                self.reconnect(&mut session_data)
                    .map_err(|error| format!("Error reconnecting: {}", error))?;

                session_data.session.channel_session()
                    .map_err(|error| format!("Error opening channel: {}", error))?
            }
        };

        channel.handle_extended_data(ssh2::ExtendedData::Merge)?;

        channel.exec(command)
               .map_err(|error| format!("Error executing command '{}': {}", command, error))?;

        if stdin_data.len() > 0 {
            channel.write_all(stdin_data)
                .map_err(|error| format!("Error writing to stdin: {}", error))?;

            channel.send_eof()
                .map_err(|error| format!("Error while closing stdin: {}", error))?;
        }

        // Read binary data instead of string
        let mut output = Vec::new();
        (&mut channel).take(MAX_RESPONSE_SIZE as u64 + 1).read_to_end(&mut output)
               .map_err(|error| format!("Invalid output received: {}", error))?;

        if output.len() > MAX_RESPONSE_SIZE {
            return Err(LkError::other(format!("Output is larger than {} bytes", MAX_RESPONSE_SIZE)));
        }

        if !channel.eof() {
            return Err(LkError::new(ErrorKind::Other, "Channel is not at EOF even though full response was requested"));
        }

        let exit_status = channel.exit_status().unwrap_or(-1);

        channel.wait_close()
               .map_err(|error| format!("Error while closing channel: {}", error))?;

        Ok(ResponseMessage::new_binary(output, exit_status))
    }

    fn send_message_expect_disconnect(&self, message: &str) -> Result<ResponseMessage, LkError> {
        if message.is_empty() {
            return Ok(ResponseMessage::empty());
        }

        let mut session_data = self.wait_for_session(0, true)?;

        let mut channel = match session_data.session.channel_session() {
            Ok(channel) => channel,
            Err(error) => {
                log::error!("Reconnecting channel due to error: {}", error);
                self.reconnect(&mut session_data)
                    .map_err(|error| format!("Error reconnecting: {}", error))?;

                session_data.session.channel_session()
                    .map_err(|error| format!("Error opening channel: {}", error))?
            }
        };

        let prev_timeout = session_data.session.timeout();
        session_data.session.set_timeout(DISCONNECT_READ_TIMEOUT_MS);

        if let Err(error) = channel.handle_extended_data(ssh2::ExtendedData::Merge) {
            drop(channel);
            session_data.session.set_timeout(prev_timeout);
            return Err(error.into());
        }

        if let Err(error) = channel.exec(message) {
            let disconnected_during_exec = matches!(
                error.code(),
                ssh2::ErrorCode::Session(-7) | ssh2::ErrorCode::Session(-9) | ssh2::ErrorCode::Session(-13)
            );
            drop(channel);
            session_data.session.set_timeout(prev_timeout);
            if disconnected_during_exec {
                let _ = session_data.session.disconnect(None, "", None);
                session_data.is_initialized = false;
                session_data.open_channel = None;
                session_data.invocation_id = 0;
                return Err(LkError::new(
                    ErrorKind::CommandDisconnected,
                    format!("Connection closed while waiting for command: {}", error),
                ));
            }
            return Err(LkError::other(format!("Error executing command '{}': {}", message, error)));
        }

        let mut output = Vec::new();
        let mut buffer = [0u8; 1024];
        let mut disconnected = false;
        let read_result = loop {
            match channel.read(&mut buffer) {
                Ok(0) => {
                    if output.len() > MAX_RESPONSE_SIZE {
                        break Err(LkError::other(format!("Output is larger than {} bytes", MAX_RESPONSE_SIZE)));
                    }

                    let exit_status = channel.exit_status().unwrap_or(-1);
                    let _ = channel.wait_close();
                    let message = String::from_utf8_lossy(&output).to_string();
                    break Ok(ResponseMessage::new(strip_newline(&message), exit_status));
                },
                Ok(bytes_read) => {
                    output.extend_from_slice(&buffer[..bytes_read]);
                    if output.len() > MAX_RESPONSE_SIZE {
                        break Err(LkError::other(format!("Output is larger than {} bytes", MAX_RESPONSE_SIZE)));
                    }
                },
                Err(error) => {
                    disconnected = true;
                    break Err(LkError::new(
                        ErrorKind::CommandDisconnected,
                        format!("Connection closed while waiting for command: {}", error),
                    ));
                },
            }
        };

        drop(channel);
        session_data.session.set_timeout(prev_timeout);

        if disconnected {
            let _ = session_data.session.disconnect(None, "", None);
            session_data.is_initialized = false;
            session_data.open_channel = None;
            session_data.invocation_id = 0;
        }

        read_result
    }

    fn receive_partial_response(&self, invocation_id: u64) -> Result<ResponseMessage, LkError> {
        let mut partial_session = self.wait_for_session(invocation_id, true)?;
        let mut channel = match partial_session.open_channel.take() {
            Some(channel) => channel,
            None => return Err(LkError::other("Can't do partial receive. No open channel available.")),
        };

        let prev_timeout = partial_session.session.timeout();
        partial_session.session.set_timeout(PARTIAL_READ_TIMEOUT_MS);

        let mut buffer = [0u8; 1024];
        let read_result = channel.read(&mut buffer);

        partial_session.session.set_timeout(prev_timeout);

        let output = match read_result {
            Ok(bytes_read) => String::from_utf8_lossy(&buffer[..bytes_read]).to_string(),
            Err(ref e) if e.kind() == std::io::ErrorKind::TimedOut => {
                partial_session.open_channel = Some(channel);
                return Ok(ResponseMessage::new_partial(String::new()));
            },
            Err(error) => {
                partial_session.invocation_id = 0;
                return Err(LkError::other(format!("Invalid output received: {}", error)));
            },
        };

        if channel.eof() {
            partial_session.invocation_id = 0;
            let exit_status = channel.exit_status().unwrap_or(-1);

            channel.wait_close()
                .map_err(|error| format!("Error while closing channel: {}", error))?;

            Ok(ResponseMessage::new_partial_complete(output, exit_status))
        }
        else {
            partial_session.open_channel = Some(channel);
            Ok(ResponseMessage::new_partial(output))
        }
    }

    fn interrupt(&self, invocation_id: u64) -> Result<(), LkError> {
        let mut session_data = self.wait_for_session(invocation_id, true)?;
        if let Some(ref mut channel) = session_data.open_channel {
            // Sends Ctrl-C.
            channel.write_all(&[3])?;
            channel.flush()?;
        }
        Ok(())
    }

    fn download_file(&self, source: &str) -> Result<(FileMetadata, Vec<u8>), LkError> {
        let session_data = self.wait_for_session(0, true)?;
        let sftp = session_data.session.sftp()?;

        let mut file = sftp.open(Path::new(&source))?;
        let mut contents = Vec::new();
        let _bytes_written = (&mut file).take(MAX_RESPONSE_SIZE as u64 + 1).read_to_end(&mut contents)?;

        if contents.len() > MAX_RESPONSE_SIZE {
            return Err(LkError::other(format!("File is larger than {} bytes", MAX_RESPONSE_SIZE)));
        }
        let stat = file.stat()?;

        match (stat.uid, stat.gid, stat.perm) {
            (Some(uid), Some(gid), Some(perm)) => {
                let metadata = FileMetadata {
                    download_time: Utc::now(),
                    local_path: None,
                    remote_path: source.to_string(),
                    remote_file_hash: sha256::hash(&contents),
                    owner_uid: uid,
                    owner_gid: gid,
                    permissions: perm,
                    temporary: true,
                };

                Ok((metadata, contents))

            },
            _ => {
                Err(LkError::unexpected())
            }
        }
    }

    fn upload_file(&self, metadata: &FileMetadata, contents: Vec<u8>) -> Result<(), LkError> {
        let session_data = self.wait_for_session(0, true)?;
        let sftp = session_data.session.sftp()?;

        let file = sftp.open_mode(
            Path::new(&metadata.remote_path),
            ssh2::OpenFlags::WRITE | ssh2::OpenFlags::TRUNCATE,
            metadata.permissions.try_into().unwrap(),
            ssh2::OpenType::File,
        );

        file?.write(&contents)
             .map(|_| Ok(()))?
    }

    fn verify_host_key(&self, hostname: &str, key_id: &str) -> Result<(), LkError> {
        let mut session_data = self.wait_for_session(0, false)?;
        let self_address = self.address.lock().unwrap().to_string();
        let self_port = *self.port.lock().unwrap();

        // One last check to avoid writing duplicates. Can otherwise happen with parallel SSH sessions.
        if self.check_known_hosts(&session_data, hostname, self_port).is_ok() {
            return Ok(());
        }

        let known_hosts_path = self.get_known_hosts_path()?;

        let mut known_hosts = session_data.session.known_hosts()
            .map_err(|error| LkError::other(format!("Failed to initialize known hosts file: {}", error)))?;

        known_hosts.read_file(&known_hosts_path, ssh2::KnownHostFileKind::OpenSSH)
            .map_err(|error| LkError::other_p("Failed to read known hosts file", error))?;

        // The session probably gets disconnected since receiving host key fails if not reconnecting.
        let connection_timeout = std::time::Duration::from_secs(self.connection_timeout as u64);
        let stream = Self::connect_tcp(&self_address, self_port, connection_timeout)?;

        log::info!("Connected to {}", crate::utils::host_address::format_host_port(&self_address, self_port));
        session_data.session = ssh2::Session::new().expect("Unable to initialize SSH sessions.");
        session_data.session.set_tcp_stream(stream);
        session_data.session.handshake()?;

        if let Some((key, key_type)) = session_data.session.host_key() {
            let key_string = Self::get_host_key_id(key_type, key)?;
            // OpenSSH uses bare host for port 22 and `[host]:port` otherwise (including IPv6).
            let host = hostname.strip_prefix('[').and_then(|host| host.strip_suffix(']')).unwrap_or(hostname);
            let known_hosts_name = if self_port == 22 {
                host.to_string()
            }
            else {
                format!("[{}]:{}", host, self_port)
            };

            if key_string == key_id {
                known_hosts.add(&known_hosts_name, key, hostname, key_type.into())
                           .map_err(|error| LkError::other_p("Failed to add host key to known hosts", error))?;
                known_hosts.write_file(&known_hosts_path, ssh2::KnownHostFileKind::OpenSSH)
                           .map_err(|error| LkError::other_p("Failed to write known hosts file", error))?;
                Ok(())
            }
            else {
                Err(LkError::other("Host key changed again?!"))
            }
        }
        else {
            Err(LkError::other("Failed to get host key"))
        }
    }
}

impl Ssh2 {
    fn wait_for_session(&self, invocation_id: u64, connect_automatically: bool) -> Result<SessionGuard<'_>, LkError> {
        let (lock, condvar) = &*self.session_released;
        let wait_start = Instant::now();
        let mut next_warning = SESSION_WAIT_WARNING_INTERVAL;
        let mut released = lock.lock().unwrap();

        let (index, session) = loop {
            let found = self.available_sessions.iter().enumerate().find_map(|(index, session)| {
                let session_data = session.try_lock().ok()?;
                // New commands need a free session. Partial responses and interrupts must
                // resume the session that owns their invocation.
                let is_matching_session = if invocation_id == 0 {
                    session_data.invocation_id == 0
                }
                else {
                    session_data.invocation_id == invocation_id
                };
                is_matching_session.then_some((index, session_data))
            });

            if let Some(found) = found {
                break found;
            }

            let timeout = next_warning.saturating_sub(wait_start.elapsed());
            released = condvar.wait_timeout(released, timeout).unwrap().0;

            // Print a warning every 2 minutes.
            if wait_start.elapsed() >= next_warning {
                log::warn!("No free SSH session available after {} seconds. Still waiting.", next_warning.as_secs());
                next_warning += SESSION_WAIT_WARNING_INTERVAL;
            }
        };
        drop(released);

        log::debug!("Attached to session {}", index);
        let mut session_data = SessionGuard {
            session_data: Some(session),
            session_released: &self.session_released,
        };

        if connect_automatically && !session_data.is_initialized {
            let address = self.address.lock().unwrap().clone();
            let port = *self.port.lock().unwrap();
            if let Err(error) = self.connect(&mut session_data, &address, port) {
                log::error!("Error while connecting {}: {}", address, error);
                return Err(error);
            }
        }

        Ok(session_data)
    }

    fn connect(&self, session_data: &mut SessionData, address: &str, port: u16) -> Result<(), LkError> {
        if session_data.is_initialized {
            return Ok(())
        }

        let connection_timeout = std::time::Duration::from_secs(self.connection_timeout as u64);
        let stream = Self::connect_tcp(address, port, connection_timeout)?;
        log::info!("Connected to {}", crate::utils::host_address::format_host_port(address, port));

        session_data.session = ssh2::Session::new().expect("Unable to initialize SSH sessions.");
        session_data.session.set_tcp_stream(stream);
        if let Err(error) = session_data.session.handshake() {
            log::debug!("Supported Kex algs: {:?}", session_data.session.supported_algs(ssh2::MethodType::Kex));
            log::debug!("Supported MacCs algs: {:?}", session_data.session.supported_algs(ssh2::MethodType::MacCs));
            log::debug!("Supported HostKey algs: {:?}", session_data.session.supported_algs(ssh2::MethodType::HostKey));
            log::debug!("Supported CryptCs algs: {:?}", session_data.session.supported_algs(ssh2::MethodType::CryptCs));
            return Err(LkError::from(error))
        }

        if self.verify_host_key {
            self.check_known_hosts(&session_data, &address, port)?;
        }

        if let Some(password) = &self.password {
            session_data.session.userauth_password(self.username.as_str(), password.as_str())
                .map_err(|error| LkError::other(format!("Failed to authenticate with password: {}", error)))?;
        }
        else if let Some(private_key_path) = &self.private_key_path {
            let path = Path::new(private_key_path);
            if !path.is_file() {
                return Err(LkError::other(format!(
                    "Private key file not found: '{}'",
                    path.display()
                )));
            }
            let passphrase_option = self.private_key_passphrase.as_ref().map(|pass| pass.as_str());

            session_data.session.userauth_pubkey_file(self.username.as_str(), None, path, passphrase_option)
                .map_err(|error| LkError::other(format!("Failed to authenticate with private key: {}", error)))?;
        }
        else {
            log::debug!("Password or key is not set, using SSH agent for authentication.");
            let mut agent = session_data.session.agent()
                .map_err(|error| LkError::other(format!("Failed to connect to SSH agent: {}", error)))?;

            agent.connect()
                 .map_err(|error| LkError::other(format!("Failed to connect to SSH agent: {}", error)))?;

            agent.list_identities()?;
            let mut valid_identities = agent.identities()?;

            if let Some(selected_id) = self.agent_key_identifier.as_ref() {
                valid_identities.retain(|identity| identity.comment() == selected_id.as_str());
            }

            for identity in valid_identities.iter() {
                log::debug!("Trying to authenticate with key \"{}\".", identity.comment());
                if agent.userauth(self.username.as_str(), identity).is_ok() {
                    break;
                }
            }

            if !session_data.session.authenticated() {
                return Err(LkError::other("Failed to authenticate with SSH agent."));
            }
        }

        session_data.is_initialized = true;
        Ok(())
    }

    fn connect_tcp(address: &str, port: u16, timeout: Duration) -> Result<TcpStream, LkError> {
        let socket_addresses = crate::utils::host_address::format_host_port(address, port).to_socket_addrs()?;
        let mut last_error = None;

        for socket_address in socket_addresses {
            match TcpStream::connect_timeout(&socket_address, timeout) {
                Ok(stream) => return Ok(stream),
                Err(error) => last_error = Some(error),
            }
        }

        match last_error {
            Some(error) => Err(LkError::from(error)),
            None => Err(LkError::other("Failed to resolve address")),
        }
    }

    fn reconnect(&self, session_data: &mut SessionData) -> Result<(), LkError> {
        let address = self.address.lock().unwrap().clone();
        let port = *self.port.lock().unwrap();

        session_data.session.disconnect(None, "", None)?;
        session_data.is_initialized = false;
        log::debug!("Disconnected");
        self.connect(session_data, &address, port)
    }

    fn check_known_hosts(&self, session_data: &SessionData, hostname: &str, port: u16) -> Result<(), LkError> {
        let known_hosts_path = self.get_known_hosts_path()?;

        let mut known_hosts = session_data.session.known_hosts()
            .map_err(|error| LkError::other(format!("Failed to initialize known hosts file: {}", error)))?;

        known_hosts.read_file(&known_hosts_path, ssh2::KnownHostFileKind::OpenSSH)
            .map_err(|error| LkError::other(format!("Failed to read known hosts file: {}", error)))?;

        if let Some((key, key_type)) = session_data.session.host_key() {
            let key_string = Self::get_host_key_id(key_type, key)?;

            match known_hosts.check_port(hostname, port, key) {
                ssh2::CheckResult::Match => Ok(()),
                ssh2::CheckResult::NotFound => {
                    let message = format!("Host key for '{}' was not found in known hosts.\nDo you want to trust this key:", hostname);
                    Err(LkError::host_key_unverified(MODULE_NAME, &message, &key_string))
                },
                ssh2::CheckResult::Mismatch => {
                    let message = format!("Host key for '{}' HAS CHANGED! Do you trust this NEW key:", hostname);
                    Err(LkError::host_key_unverified(MODULE_NAME, &message, &key_string))
                },
                ssh2::CheckResult::Failure => {
                    let message = format!("Failed to get host key for '{}'", hostname);
                    Err(LkError::other(message))
                }
            }
        }
        else {
            Err(LkError::other("Failed to get host key"))
        }
    }

    fn get_known_hosts_path(&self) -> Result<PathBuf, LkError> {
        if let Some(custom_path) = &self.custom_known_hosts_path {
            if !custom_path.exists() {
                Err(LkError::other_p("No such file for custom_known_hosts_path", custom_path.to_string_lossy()))
            }
            else {
                Ok(custom_path.clone())
            }
        }
        else {
            let config_dir = file_handler::get_config_dir();
            let known_hosts_path = config_dir.join("known_hosts");

            // Create known_hosts if it's missing.
            if !known_hosts_path.exists() {
                log::info!("Creating file '{}'", known_hosts_path.display());
                std::fs::create_dir_all(&config_dir).map_err(|error| {
                    LkError::other(format!("Failed to create config directory '{}': {}", config_dir.display(), error))
                })?;
                std::fs::File::create(&known_hosts_path).map_err(|error| {
                    LkError::other(format!("Failed to create known_hosts '{}': {}", known_hosts_path.display(), error))
                })?;
            }

            Ok(known_hosts_path)
        }
    }

    fn get_host_key_id(key_type: ssh2::HostKeyType, key: &[u8]) -> Result<String, LkError> {
        let fp_hex = sha256::hash(key);
        let fp_bytes = Vec::<u8>::from_hex(fp_hex.clone()).map_err(|error| LkError::other(error))?;
        let fp_base64 = base64::engine::general_purpose::STANDARD_NO_PAD.encode(fp_bytes);

        Ok(format!("{:?} {}\n\nFingerprints:\nSHA256 (hex): {}\nSHA256 (base64): {}",
            key_type,
            base64::engine::general_purpose::STANDARD_NO_PAD.encode(key),
            fp_hex,
            fp_base64
        ))
    }
}


/// Simplify conversion from SSH2 errors to internal error type.
/// See: https://github.com/alexcrichton/ssh2-rs/blob/master/libssh2-sys/lib.rs
impl From<ssh2::Error> for LkError {
    fn from(error: ssh2::Error) -> Self {
        match error.code() {
            ssh2::ErrorCode::Session(-5) => LkError::new(ErrorKind::ConnectionFailed, error),
            _ => LkError::new(ErrorKind::Other, error),
        }
    }
}