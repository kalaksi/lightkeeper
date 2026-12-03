/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::BTreeMap;
use std::fmt::Debug;
use std::{
    collections::HashMap,
    sync::mpsc,
    sync::Arc,
    sync::Mutex,
    thread,
};

use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

use crate::error::LkError;
use crate::module::monitoring::DataPoint;
use crate::monitor_manager::CERT_MONITOR_HOST_ID;
use crate::Host;
use crate::configuration::{HostSettings, Hosts, RuntimeSecrets};
use crate::file_handler::{self, FileMetadata};
use crate::module::{ModuleFactory, ModuleSpecification, ModuleType};
use crate::module::connection::*;
use crate::utils::{normalize_line, ShellCommand};

use self::request_response::RequestResponse;


type ConnectorStates = HashMap<ModuleSpecification, Connector>;


const MAX_WORKER_THREADS: usize = 6;


// Default needs to be implemented because of Qt QObject requirements.
#[derive(Default)]
pub struct ConnectionManager {
    /// Key is host name/id.
    stateful_connectors: Arc<Mutex<HashMap<String, ConnectorStates>>>,
    module_factory: Arc<ModuleFactory>,
    /// Only meant for tracking config changes in re-configuration.
    current_config: BTreeMap<String, HostSettings>,

    request_receiver: Option<mpsc::Receiver<ConnectorRequest>>,
    request_sender_prototype: Option<mpsc::Sender<ConnectorRequest>>,
    receiver_thread: Option<thread::JoinHandle<()>>,
    interrupt_pending: Option<Arc<Mutex<Vec<u64>>>>,
}

impl ConnectionManager {
    pub fn new(module_factory: Arc<ModuleFactory>) -> Self {
        ConnectionManager {
            stateful_connectors: Arc::new(Mutex::new(HashMap::new())),
            module_factory: module_factory,
            ..Default::default()
        }
    }

    pub fn configure(&mut self, hosts_config: &Hosts, runtime_secrets: &RuntimeSecrets) {
        self.stop();

        self.interrupt_pending = Some(Arc::new(Mutex::new(Vec::new())));

        let mut stateful_connectors = self.stateful_connectors.lock().unwrap();

        let new_host_configs = if stateful_connectors.is_empty() {
            // For certificate monitoring.
            let cert_monitor_connectors = stateful_connectors.entry(CERT_MONITOR_HOST_ID.to_string()).or_insert(HashMap::new());
            let mut settings = BTreeMap::new();
            settings.insert("verify_certificate".to_string(), "true".to_string());
            // Use module_factory instead of directly creating Tcp::new_connection_module() to allow
            // tests to inject mock connectors (e.g., StubTcp) via the module factory.
            let connector_spec = ModuleSpecification::connector("tcp", "0.0.1");
            if let Some(cert_monitor_connector) = self.module_factory.new_connector(&connector_spec, &settings) {
                cert_monitor_connectors.insert(cert_monitor_connector.get_module_spec(), cert_monitor_connector);
            }
            else {
                let settings: HashMap<String, String> = settings.into_iter().collect();
                let cert_monitor_connector = Tcp::new_connection_module(&settings);
                cert_monitor_connectors.insert(cert_monitor_connector.get_module_spec(), cert_monitor_connector);
            }

            // All hosts.
            hosts_config.hosts.clone()
        }
        else {
            // Re-add hosts that had their connection-relevant config changed.
            for (host_id, new_host_config) in hosts_config.hosts.iter() {
                if let Some(current_host_config) = self.current_config.get(host_id) {
                    let connectors_changed =
                        current_host_config.effective.connectors != new_host_config.effective.connectors;
                    let address_changed = current_host_config.address != new_host_config.address
                        || current_host_config.fqdn != new_host_config.fqdn;
                    if connectors_changed || address_changed {
                        stateful_connectors.remove(host_id);
                    }
                }
            }

            // Remove connectors for hosts that are no longer present.
            stateful_connectors.retain(|host_id, _|
                hosts_config.hosts.contains_key(host_id) || host_id == CERT_MONITOR_HOST_ID
            );

            hosts_config.hosts.clone().into_iter()
                .filter(|(host_id, _)| !stateful_connectors.contains_key(host_id))
                .collect::<BTreeMap<String, HostSettings>>()
        };

        // For regular host monitoring.
        let empty_settings = BTreeMap::new();
        for (host_id, host_config) in new_host_configs {
            let host_connectors = stateful_connectors.entry(host_id.clone()).or_insert(HashMap::new());
            let mut resolved_connector_settings = host_config.effective.connectors.iter()
                .map(|(connector_id, connector_config)| {
                    let settings = connector_config.settings.iter()
                        .map(|(key, value)| {
                            let value = runtime_secrets.get(value).map(|secret| secret.to_string()).unwrap_or_else(|| value.clone());
                            (key.clone(), value)
                        })
                        .collect::<BTreeMap<String, String>>();
                    (connector_id.clone(), settings)
                })
                .collect::<HashMap<String, BTreeMap<String, String>>>();

            for (monitor_id, monitor_config) in host_config.effective.monitors.iter() {
                let monitor_spec = ModuleSpecification::monitor(monitor_id.as_str(), monitor_config.version.as_str());
                let monitor = match self.module_factory.new_monitor(&monitor_spec, &monitor_config.settings) {
                    Some(monitor) => monitor,
                    None => continue,
                };

                if let Some(mut connector_spec) = monitor.get_connector_spec() {
                    connector_spec.module_type = ModuleType::Connector;
                    if host_config.effective.connectors.get(&connector_spec.id).is_some_and(|config| config.disabled) {
                        continue;
                    }

                    let connector_settings = resolved_connector_settings.get(&connector_spec.id).unwrap_or(&empty_settings);
                    let connector = match self.module_factory.new_connector(&connector_spec, connector_settings) {
                        Some(connector) => connector,
                        None => continue,
                    };

                    if !connector.get_metadata_self().is_stateless {
                        host_connectors.entry(connector_spec).or_insert_with(|| connector);
                    }
                }
            }

            for (command_id, command_config) in host_config.effective.commands.iter() {
                let command_spec = ModuleSpecification::command(command_id, &command_config.version);
                let command = match self.module_factory.new_command(&command_spec, &command_config.settings) {
                    Some(command) => command,
                    None => continue,
                };

                if let Some(connector_spec) = command.get_connector_spec() {
                    if host_config.effective.connectors.get(&connector_spec.id).is_some_and(|config| config.disabled) {
                        continue;
                    }
                    let connector_settings = resolved_connector_settings.get(&connector_spec.id).unwrap_or(&empty_settings);
                    let connector = match self.module_factory.new_connector(&connector_spec, connector_settings) {
                        Some(connector) => connector,
                        None => continue,
                    };

                    if !connector.get_metadata_self().is_stateless {
                        host_connectors.entry(connector_spec).or_insert_with(|| connector);
                    }
                }
            }

            resolved_connector_settings.values_mut()
                .flat_map(|settings| settings.values_mut())
                .for_each(|value| value.zeroize());
        }

        self.current_config = hosts_config.hosts.clone();

        let (sender, receiver) = mpsc::channel::<ConnectorRequest>();
        self.request_receiver = Some(receiver);
        self.request_sender_prototype = Some(sender);
    }

    pub fn new_request_sender(&mut self) -> mpsc::Sender<ConnectorRequest> {
        self.request_sender_prototype.as_ref().unwrap().clone()
    }

    pub fn start_processing_requests(&mut self) {
        let interrupt_pending = self.interrupt_pending.clone().expect("configure must be called first");
        let thread = Self::process_requests(
            self.stateful_connectors.clone(),
            self.request_receiver.take().unwrap(),
            self.module_factory.clone(),
            interrupt_pending,
        );
        self.receiver_thread = Some(thread);
    }

    pub fn stop(&mut self) {
        if let Some(thread) = self.receiver_thread.take() {
            self.new_request_sender()
                .send(ConnectorRequest::exit_token())
                .unwrap_or_else(|error| log::error!("Couldn't send exit token to connection manager: {}", error));

            if let Err(error) = thread.join() {
                log::error!("Error in thread: {:?}", error);
            }
        }
    }

    /// Test helper to inject a mock connector for a specific host.
    /// This allows integration tests to verify command execution flow.
    pub fn inject_test_connector(&self, host_name: &str, connector_spec: ModuleSpecification, connector: Connector) {
        let mut stateful_connectors = self.stateful_connectors.lock().unwrap();
        let host_connectors = stateful_connectors.entry(host_name.to_string()).or_insert_with(HashMap::new);
        host_connectors.insert(connector_spec, connector);
    }

    /// Test helper to fetch a host's stateful connector (cloned).
    pub fn get_connector(&self, host_name: &str, connector_spec: &ModuleSpecification) -> Option<Connector> {
        let stateful_connectors = self.stateful_connectors.lock().unwrap();
        Some(stateful_connectors.get(host_name)?.get(connector_spec)?.box_clone())
    }

    /// Main loop processing incoming connector requests.
    fn process_requests(
        stateful_connectors: Arc<Mutex<HashMap<String, ConnectorStates>>>,
        receiver: mpsc::Receiver<ConnectorRequest>,
        module_factory: Arc<ModuleFactory>,
        interrupt_pending: Arc<Mutex<Vec<u64>>>,
    ) -> thread::JoinHandle<()> {

        thread::spawn(move || {
            let worker_pool = rayon::ThreadPoolBuilder::new().num_threads(MAX_WORKER_THREADS).build()
                .expect("Failed to create connection worker pool");

            log::debug!("Created worker pool with {} threads", MAX_WORKER_THREADS);

            loop {
                let stateful_connectors = stateful_connectors.clone();
                let module_factory = module_factory.clone();
                let interrupt_pending = interrupt_pending.clone();

                let request = match receiver.recv() {
                    Ok(data) => data,
                    Err(error) => {
                        log::error!("Stopped receiver thread: {}", error);
                        return;
                    }
                };

                if let RequestType::Exit = request.request_type {
                    log::debug!("Gracefully stopping request processing");
                    return;
                }

                if let RequestType::Interrupt { invocation_id } = request.request_type {
                    interrupt_pending.lock().unwrap().push(invocation_id);
                    if let Err(error) = request.response_sender.send(RequestResponse::new_empty(&request)) {
                        log::error!("Failed to send response: {}", error);
                    }
                    continue;
                }

                let connector_spec = match &request.connector_spec {
                    Some(spec) => spec.clone(),
                    None => {
                        // Requests with no connector dependency.
                        if let Err(error) = request.response_sender.send(RequestResponse::new_empty(&request)) {
                            log::error!("Failed to send response: {}", error);
                        }

                        continue;
                    }
                };

                worker_pool.spawn(move || {
                    log::debug!("[{}][{}] Worker {} processing a request",
                        request.host.name, request.source_id, rayon::current_thread_index().unwrap_or_default());

                    let connector_metadata = module_factory.get_connector_module_metadata(&connector_spec);

                    let connector = {
                        let stateful_connectors = stateful_connectors.lock().unwrap();

                        // Stateless connectors.
                        if connector_metadata.is_stateless {
                            match module_factory.new_connector(&connector_spec, &BTreeMap::new()) {
                                Some(connector) => connector,
                                None => {
                                    let message = format!("Connector '{}' was not found", connector_spec.id);
                                    log::error!("[{}][{}] {}", request.host.name, request.source_id, message);
                                    let error = LkError::other(message).set_source(&connector_spec.id);
                                    if let Err(error) = request.response_sender.send(
                                        RequestResponse::new_error(&request, error),
                                    ) {
                                        log::error!("Failed to send response: {}", error);
                                    }
                                    return;
                                }
                            }
                        }
                        // Stateful connectors.
                        else {
                            match stateful_connectors.get(&request.host.name)
                                .and_then(|host_connectors| host_connectors.get(&connector_spec))
                            {
                                Some(connector) => connector.box_clone(),
                                None => {
                                    // E.g. skipped because secrets could not be resolved.
                                    let message = format!("Host connection '{}' is not configured", connector_spec.id);
                                    log::error!("[{}][{}] {}", request.host.name, request.source_id, message);
                                    let error = LkError::other(message).set_source(&connector_spec.id);
                                    if let Err(error) = request.response_sender.send(
                                        RequestResponse::new_error(&request, error),
                                    ) {
                                        log::error!("Failed to send response: {}", error);
                                    }
                                    return;
                                }
                            }
                        }
                    };

                    connector.set_target(&request.host.get_address());

                    // Key verifications have to be done before anything else.
                    match request.request_type {
                        RequestType::KeyVerification { ref key_id } => {
                            log::debug!("[{}] Verifying host key", request.host.name);

                            if let Err(error) = connector.verify_host_key(&request.host.get_address(), &key_id) {
                                let response = RequestResponse::new(
                                    &request,
                                    vec![Err(error.set_source(connector.get_module_spec().id))],
                                );

                                if let Err(error) = request.response_sender.send(response) {
                                    log::error!("Failed to send response: {}", error);
                                    return;
                                }
                            }

                            return;
                        },
                        _ => {}
                    }

                    let responses = match &request.request_type {
                        RequestType::MonitorCommand { extension_monitors: _, parent_datapoint: _, commands } => {
                            Self::process_commands(&request, &connector, &commands)
                        },
                        RequestType::Command { commands } => {
                            Self::process_commands(&request, &connector, &commands)
                        },
                        RequestType::CommandFollowOutput { commands } => {
                            if let [command] = &commands[..] {
                                let pending = interrupt_pending.clone();
                                vec![Self::process_command_follow_output(
                                    &request,
                                    &connector,
                                    command,
                                    request.response_sender.clone(),
                                    &pending,
                                )]
                            }
                            else {
                                vec![Err(LkError::other("Follow output is only supported for a single command"))]
                            }
                        },
                        RequestType::Download { remote_file_path: file_path } =>
                            vec![Self::process_download(&request.host, &connector, &file_path)],
                        RequestType::Upload { metadata: _, local_file_path, remote_hash, force } => {
                            vec![Self::process_upload(
                                &request.host, &connector, &local_file_path, &remote_hash, *force,
                            )]
                        },
                        _ => {
                            log::error!("[{}][{}] Unsupported request type", request.host.name, request.source_id);
                            vec![Err(LkError::other("Unsupported request type"))]
                        }
                    };

                    let response = RequestResponse::new(&request, responses);
                    if let Err(error) = request.response_sender.send(response) {
                        log::error!("Failed to send response: {}", error);
                    }
                });
            }
        })
    }

    fn process_commands(request: &ConnectorRequest,
                        connector: &Connector,
                        request_messages: &Vec<String>) -> Vec<Result<ResponseMessage, LkError>> {

        let mut results = Vec::new();
        for request_message in request_messages {
            // Some commands are supposed to not actually execute.
            if request_message.is_empty() {
                log::debug!("[{}][{}] Ignoring empty command", request.host.name, request.source_id);
                results.push(Ok(ResponseMessage::empty()));
            }
            else {
                log::debug!("[{}][{}] Command: {}", request.host.name, request.source_id, request_message);
            }

            let response_result = connector.send_message(request_message);

            if let Ok(response) = response_result {
                if response.return_code != 0 {
                    // 127 = command not found; monitors often treat that as NotAvailable.
                    if response.return_code == 127 {
                        log::debug!("[{}][{}] Command not found (exit 127)",
                            request.host.name, request.source_id);
                    }
                    else {
                        log::warn!("[{}][{}] Command returned non-zero exit code: {}",
                            request.host.name, request.source_id, response.return_code);
                    }
                }
                results.push(Ok(response))
            }
            else {
                // Add module name to error details.
                results.push(response_result.map_err(|error| error.set_source(connector.get_module_spec().id)));

                // Abort on any errors.
                break;
            }
        }

        results
    }

    fn process_command_follow_output(
        request: &ConnectorRequest,
        connector: &Connector,
        request_message: &String,
        response_sender: mpsc::Sender<RequestResponse>,
        interrupt_pending: &Arc<Mutex<Vec<u64>>>,
    ) -> Result<ResponseMessage, LkError> {

        log::debug!("[{}][{}] Command: {}", request.host.name, request.source_id, request_message);
        let mut response_message_result = connector.send_message_partial(request_message, request.invocation_id);

        // Full message without last incomplete line.
        // Is sent in response to command handler so it can be processed as a whole.
        let mut whole_message = String::new();
        // Store last line in case it's incomplete. Empty means there was no incomplete line.
        let mut last_incomplete_line = String::new();

        loop {
            {
                let mut pending = interrupt_pending.lock().unwrap();
                if let Some(pos) = pending.iter().position(|&id| id == request.invocation_id) {
                    pending.remove(pos);
                    let _ = connector.interrupt(request.invocation_id);
                }
            }

            // Wait for some time. No sense in processing too fast.
            thread::sleep(std::time::Duration::from_millis(100));

            match response_message_result {
                Ok(mut response_message) => {
                    let mut new_rows = response_message.message_increment
                        .split('\n')
                        .map(|line| line.to_string())
                        .collect::<Vec<_>>();

                    if new_rows.len() > 0 {
                        let completer_first_line = format!("{}{}", last_incomplete_line, new_rows[0]);
                        new_rows[0] = completer_first_line;
                        last_incomplete_line = new_rows.pop().unwrap();
                    }

                    // Add rows again but normalized.
                    response_message.message = String::new();
                    response_message.message_increment = String::new();

                    if new_rows.len() > 0 {
                        let normalized_text = new_rows.iter()
                            .map(|line| normalize_line(line))
                            .collect::<Vec<String>>()
                            .join("\n");

                        whole_message.push_str(&normalized_text);
                        response_message.message = format!("{}\n", whole_message);
                        response_message.message_increment.push_str(&format!("{}\n", normalized_text));
                    }

                    let normalized_last_row = normalize_line(&last_incomplete_line);
                    response_message.message.push_str(&normalized_last_row);
                    response_message.message_increment.push_str(&normalized_last_row);

                    if response_message.is_partial {
                        // Sometimes there's nothing to update, maybe returned because of read timeout.
                        if !response_message.message_increment.is_empty() {
                            let response = RequestResponse::new(request, vec![Ok(response_message)]);
                            if let Err(error) = response_sender.send(response) {
                                log::error!("Failed to send response: {}", error);
                                break Err(LkError::unexpected());
                            }
                        }

                        response_message_result = connector.receive_partial_response(request.invocation_id);
                    }
                    else {
                        if response_message.return_code != 0 {
                            if response_message.return_code == 127 {
                                log::debug!("[{}][{}] Command not found (exit 127)",
                                    request.host.name, request.source_id);
                            }
                            else {
                                log::warn!("[{}][{}] Command returned non-zero exit code: {}",
                                    request.host.name, request.source_id, response_message.return_code);
                            }
                        }

                        break Ok(response_message);
                    }
                },
                Err(ref error) => {
                    log::error!("[{}][{}] Error while receiving partial response: {}",
                        request.host.name, request.source_id, error);

                    break response_message_result;
                }
            }
        }
    }

    fn process_download(host: &Host, connector: &Connector, file_path: &str) -> Result<ResponseMessage, LkError> {
        log::debug!("[{}] Downloading file: {}", host.name, file_path);
        if host.should_use_sudo() {
            Self::download_file_with_sudo(host, connector, file_path)
        } else {
            match connector.download_file(file_path) {
                Ok((metadata, contents)) => {
                    match file_handler::create_file(host, file_path, metadata, contents) {
                        Ok(file_path) => Ok(ResponseMessage::new_success(file_path)),
                        Err(error) => Err(error.into()),
                    }
                },
                Err(error) => Err(error),
            }
        }
    }

    fn process_upload(host: &Host, connector: &Connector, local_file_path: &str, remote_hash: &str, force: bool)
        -> Result<ResponseMessage, LkError>
    {
        log::debug!("[{}] Uploading file: {}", host.name, local_file_path);
        match file_handler::read_file(local_file_path) {
            Ok((metadata, contents)) => {
                if !force {
                    let use_sudo = host.should_use_sudo();
                    Self::check_remote_unchanged(connector, &metadata.remote_path, remote_hash, use_sudo)?;
                }

                if host.should_use_sudo() {
                    Self::upload_file_with_sudo(connector, &metadata.remote_path, contents, local_file_path)
                } else {
                    match connector.upload_file(&metadata, contents) {
                        Ok(()) => Ok(ResponseMessage::empty()),
                        Err(error) => Err(error),
                    }
                }
            },
            Err(error) => Err(error.into()),
        }
    }

    /// Ok if remote still matches download-time hash, or hash cannot be read. Err on mismatch.
    fn check_remote_unchanged(connector: &Connector, remote_path: &str, remote_hash: &str, use_sudo: bool)
        -> Result<(), LkError>
    {
        let sha256_cmd = if use_sudo {
            ShellCommand::new_from(vec!["sha256sum", remote_path]).use_sudo()
        }
        else {
            ShellCommand::new_from(vec!["sha256sum", remote_path])
        };
        let response = connector.send_message(&sha256_cmd.to_string())?;
        if response.return_code != 0 {
            return Ok(());
        }
        let Some(actual_hash) = response.message.split_whitespace().next() else {
            return Ok(());
        };
        if actual_hash.eq_ignore_ascii_case(remote_hash) {
            Ok(())
        }
        else {
            Err(LkError::new(
                crate::error::ErrorKind::RemoteFileChanged,
                "Remote file has changed since it was opened. Overwrite with your edits?",
            ))
        }
    }

    fn download_file_with_sudo(host: &Host, connector: &Connector, file_path: &str) -> Result<ResponseMessage, LkError> {
        use crate::file_handler::FileMetadata;
        use chrono::Utc;
        use crate::utils::sha256;

        let cat_cmd = ShellCommand::new_from(vec!["cat", file_path]).use_sudo();
        let response = connector.send_message_binary(&cat_cmd.to_string(), &[])?;

        if response.return_code != 0 {
            return Err(LkError::other(format!("Failed to read file: exit code {}", response.return_code)));
        }

        let metadata = FileMetadata {
            download_time: Utc::now(),
            local_path: None,
            remote_path: file_path.to_string(),
            remote_file_hash: sha256::hash(&response.data),
            owner_uid: 0,
            owner_gid: 0,
            permissions: 0o644,
            temporary: true,
        };

        match file_handler::create_file(host, file_path, metadata, response.data) {
            Ok(file_path) => Ok(ResponseMessage::new_success(file_path)),
            Err(error) => Err(error.into()),
        }
    }

    fn upload_file_with_sudo(connector: &Connector, remote_path: &str, contents: Vec<u8>, local_file_path: &str) -> Result<ResponseMessage, LkError> {
        use crate::utils::sha256;
        
        let expected_hash = sha256::hash(&contents);
        
        // Write directly to target file. Doesn't alter owner or permissions.
        let tee_cmd = ShellCommand::new_from(vec!["tee", remote_path]).use_sudo();
        let response = connector.send_message_binary(&tee_cmd.to_string(), &contents)?;

        if response.return_code != 0 {
            return Err(LkError::other(format!(
                "Failed to write file: {}\n\nCached file location: {}",
                response.message, local_file_path
            )));
        }

        // Verify file was written correctly, try sha256sum first.
        let sha256_cmd = ShellCommand::new_from(vec!["sha256sum", remote_path]).use_sudo();
        let sha256_response = connector.send_message(&sha256_cmd.to_string())?;
        
        if sha256_response.return_code == 0 {
            // Parse the checksum from output (format: "hash  filename").
            if let Some(actual_hash) = sha256_response.message.split_whitespace().next() {
                if actual_hash == expected_hash {
                    return Ok(ResponseMessage::empty());
                }
            }
        }
        
        // Fall back to cat and compare contents.
        let cat_cmd = ShellCommand::new_from(vec!["cat", remote_path]).use_sudo();
        let response = connector.send_message_binary(&cat_cmd.to_string(), &contents)?;
        
        if response.return_code != 0 {
            return Err(LkError::other(format!(
                "Failed to verify file: exit code {}.\n\n\
                Cached file location: {}.\n\n\
                You can manually verify that files match.",
                response.return_code, local_file_path
            )));
        }
        
        if response.data != contents {
            return Err(LkError::other(format!(
                "File transfer was incomplete, hash mismatch.\n\n\
                Cached file location: {}\n\n\
                You can manually copy this file to the remote location.",
                local_file_path
            )));
        }

        Ok(ResponseMessage::empty())
    }
}

pub struct ConnectorRequest {
    pub connector_spec: Option<ModuleSpecification>,
    pub source_id: String,
    pub host: Host,
    pub invocation_id: u64,
    pub request_type: RequestType,
    pub response_sender: mpsc::Sender<RequestResponse>,
}

impl ConnectorRequest {
    pub fn exit_token() -> Self {
        let dummy_sender = mpsc::channel::<RequestResponse>().0;
        ConnectorRequest {
            connector_spec: None,
            source_id: String::new(),
            host: Host::default(),
            invocation_id: 0,
            request_type: RequestType::Exit,
            response_sender: dummy_sender,
        }
    }
}

impl Debug for ConnectorRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[ConnectorRequest {:?}]", self.connector_spec)
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub enum RequestType {
    MonitorCommand {
        extension_monitors: Vec<String>,
        parent_datapoint: Option<DataPoint>,
        commands: Vec<String>,
    },
    Command {
        commands: Vec<String>,
    },
    CommandFollowOutput {
        commands: Vec<String>,
    },
    Interrupt {
        invocation_id: u64,
    },
    Download {
        remote_file_path: String,
    },
    Upload {
        local_file_path: String,
        metadata: FileMetadata,
        /// Hash of remote contents at download time (before local edits).
        remote_hash: String,
        /// Skip remote conflict check when true (user confirmed overwrite).
        force: bool,
    },
    KeyVerification {
        key_id: String,
    },
    /// Causes the receiver thread to exit.
    #[default]
    Exit,
}
