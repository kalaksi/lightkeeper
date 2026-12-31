/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::fmt::Debug;
use std::sync::mpsc;

use serde::{Deserialize, Serialize};

use crate::error::LkError;
use crate::file_handler::FileMetadata;
use crate::host::Host;
use crate::module::ModuleSpecification;
use crate::module::monitoring::DataPoint;

pub struct ConnectorRequest {
    pub connector_spec: Option<ModuleSpecification>,
    pub source_id: String,
    /// Who initiated the request, e.g. "mcp:3", "local" or "timer". Used for logging.
    pub client_label: String,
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
            client_label: String::new(),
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
        #[serde(default)]
        expect_disconnect: bool,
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

#[derive(Clone, Default)]
pub struct RequestResponse {
    pub source_id: String,
    pub client_label: String,
    pub host: Host,
    pub invocation_id: u64,
    pub request_type: RequestType,
    pub responses: Vec<Result<ResponseMessage, LkError>>,
    pub stop: bool,
}

impl RequestResponse {
    pub fn new(request: &ConnectorRequest, responses: Vec<Result<ResponseMessage, LkError>>) -> RequestResponse {
        RequestResponse {
            source_id: request.source_id.clone(),
            client_label: request.client_label.clone(),
            host: request.host.clone(),
            invocation_id: request.invocation_id.clone(),
            responses: responses,
            request_type: request.request_type.clone(),
            ..Default::default()
        }
    }

    pub fn new_empty(request: &ConnectorRequest) -> RequestResponse {
        RequestResponse {
            source_id: request.source_id.clone(),
            client_label: request.client_label.clone(),
            host: request.host.clone(),
            invocation_id: request.invocation_id.clone(),
            request_type: request.request_type.clone(),
            ..Default::default()
        }
    }

    pub fn new_error(request: &ConnectorRequest, error: LkError) -> RequestResponse {
        RequestResponse {
            source_id: request.source_id.clone(),
            client_label: request.client_label.clone(),
            host: request.host.clone(),
            invocation_id: request.invocation_id.clone(),
            request_type: request.request_type.clone(),
            responses: vec![Err(error)],
            ..Default::default()
        }
    }

    pub fn stop() -> RequestResponse {
        RequestResponse {
            stop: true,
            ..Default::default()
        }
    }
}


#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ResponseMessage {
    pub message: String,
    /// For partial responses. Only newly received increment is stored here.
    /// The full message is stored in the message-field.
    // TODO: use enums for full and partial responses?
    pub message_increment: String,
    pub data: Vec<u8>,
    pub return_code: i32,
    pub is_partial: bool,
}

impl ResponseMessage {
    pub fn new(message: String, return_code: i32) -> ResponseMessage {
        ResponseMessage {
            message: message,
            return_code: return_code,
            ..Default::default()
        }
    }

    pub fn new_binary(data: Vec<u8>, return_code: i32) -> ResponseMessage {
        ResponseMessage {
            data: data,
            return_code: return_code,
            ..Default::default()
        }
    }

    pub fn new_partial(partial_message: String) -> ResponseMessage {
        ResponseMessage {
            message_increment: partial_message,
            return_code: 0,
            is_partial: true,
            ..Default::default()
        }
    }

    pub fn new_partial_complete(message: String, return_code: i32) -> ResponseMessage {
        ResponseMessage {
            message_increment: message,
            return_code: return_code,
            is_partial: false,
            ..Default::default()
        }
    }

    pub fn new_success<Stringable: ToString>(message: Stringable) -> ResponseMessage {
        ResponseMessage {
            message: message.to_string(),
            ..Default::default()
        }
    }

    /// Generic error with return code 1.
    pub fn new_error<Stringable: ToString>(message: Stringable) -> ResponseMessage {
        ResponseMessage {
            message: message.to_string(),
            return_code: 1,
            ..Default::default()
        }
    }

    pub fn empty() -> ResponseMessage {
        ResponseMessage {
            ..Default::default()
        }
    }

    pub fn is_success(&self) -> bool {
        self.return_code == 0
    }

    pub fn is_error(&self) -> bool {
        self.return_code != 0
    }

    pub fn is_empty(&self) -> bool {
        self.message.is_empty() && self.return_code == 0
    }

    pub fn is_command_not_found(&self) -> bool {
        // Exit 127 is the shell convention for missing command. Stderr is often merged into
        // the message (e.g. "sh: who: not found"), so do not require an empty message.
        self.return_code == 127
    }
}