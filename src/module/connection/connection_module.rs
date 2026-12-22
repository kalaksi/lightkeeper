/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::HashMap;

use crate::error::LkError;
use crate::file_handler::FileMetadata;
use crate::module::connection::ResponseMessage;
use crate::module::module::Module;
use crate::module::MetadataSupport;

pub type Connector = Box<dyn ConnectionModule + Send + Sync>;

pub trait ConnectionModule: BoxCloneableConnector + MetadataSupport + Module {
    /// Stores target address. Should be called before anything else since connects/reconnects can happen at any point.
    fn set_target(&self, _address: &str) {}

    /// Sends a request / message and waits for response. Response can be complete or partial.
    fn send_message(&self, message: &str) -> Result<ResponseMessage, LkError>;

    fn send_message_partial(&self, _message: &str, _invocation_id: u64) -> Result<ResponseMessage, LkError> {
        Err(LkError::not_implemented())
    }

    /// For partial responses. Should be called until the response is complete.
    fn receive_partial_response(&self, _invocation_id: u64) -> Result<ResponseMessage, LkError> {
        Err(LkError::not_implemented())
    }

    fn download_file(&self, _source: &str) -> Result<(FileMetadata, Vec<u8>), LkError> {
        Err(LkError::not_implemented())
    }

    fn upload_file(&self, _metadata: &FileMetadata, _contents: Vec<u8>) -> Result<(), LkError> {
        Err(LkError::not_implemented())
    }

    /// Sends a command and writes data to its stdin, then reads the response.
    /// Sends a command and reads binary output (for file downloads and uploads).
    fn send_message_binary(&self, _command: &str, _stdin_data: &[u8]) -> Result<ResponseMessage, LkError> {
        Err(LkError::not_implemented())
    }

    /// Sends a command that is expected to drop the connection (e.g. reboot/shutdown).
    /// Default implementation behaves like a normal message.
    fn send_message_expect_disconnect(&self, message: &str) -> Result<ResponseMessage, LkError> {
        self.send_message(message)
    }

    fn verify_host_key(&self, _hostname: &str, _key_id: &str) -> Result<(), LkError> {
        Err(LkError::not_implemented())
    }

    /// Interrupt request.
    fn interrupt(&self, _invocation_id: u64) -> Result<(), LkError> {
        Err(LkError::not_implemented())
    }

    /// Settings used to construct this connector, if the implementation retains them (test stubs).
    fn get_settings(&self) -> Option<&HashMap<String, String>> {
        None
    }

    fn new_connection_module(settings: &HashMap<String, String>) -> Connector
    where
        Self: Sized + 'static + Send + Sync,
    {
        Box::new(Self::new(settings))
    }
}

// Implemented by the macro.
pub trait BoxCloneableConnector {
    fn box_clone(&self) -> Connector;
}
