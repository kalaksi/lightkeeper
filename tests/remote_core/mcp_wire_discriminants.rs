/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

//! Keeps lightkeeper-mcp's hand-rolled wire client aligned with core protocol enums.

use bincode::Options;
use lightkeeper::mcp_access::McpCapabilities;
use lightkeeper::remote_core::protocol::{ClientMessage, ServerMessage, PROTOCOL_VERSION};
use lightkeeper::secrets_manager::SecretStoreStatus;

fn options() -> impl Options {
    bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .allow_trailing_bytes()
}

fn client_discriminant(message: &ClientMessage) -> u32 {
    let bytes = options().serialize(message).unwrap();
    options().deserialize(&bytes[..4]).unwrap()
}

fn server_discriminant(message: &ServerMessage) -> u32 {
    let bytes = options().serialize(message).unwrap();
    options().deserialize(&bytes[..4]).unwrap()
}

#[test]
fn protocol_version_matches_mcp_client() {
    assert_eq!(PROTOCOL_VERSION, 23);
    assert_eq!(lightkeeper::remote_core::protocol::PROTOCOL_MAJOR, 0);
    assert_eq!(lightkeeper::remote_core::protocol::PROTOCOL_MINOR, 23);
    assert_eq!(lightkeeper::remote_core::protocol::PROTOCOL_MINOR_MIN, 19);
}

#[test]
fn client_message_discriminants_for_mcp_client() {
    assert_eq!(
        client_discriminant(&ClientMessage::Connect {
            protocol_version: PROTOCOL_VERSION,
        }),
        0
    );
    assert_eq!(
        client_discriminant(&ClientMessage::ExecuteCommand {
            request_id: 1,
            host_id: String::new(),
            command_id: String::new(),
            parameters: Vec::new(),
        }),
        1
    );
    assert_eq!(client_discriminant(&ClientMessage::Disconnect), 7);
    assert_eq!(
        client_discriminant(&ClientMessage::GetMcpCapabilities { request_id: 1 }),
        32
    );
    assert_eq!(
        client_discriminant(&ClientMessage::GetMcpHostStatus {
            request_id: 1,
            host_id: String::new(),
        }),
        33
    );
}

#[test]
fn server_message_discriminants_for_mcp_client() {
    assert_eq!(
        server_discriminant(&ServerMessage::Connect {
            protocol_version: PROTOCOL_VERSION,
            secret_store_status: SecretStoreStatus::Unlocked,
        }),
        0
    );
    assert_eq!(
        server_discriminant(&ServerMessage::ExecuteCommand {
            request_id: 1,
            invocation_id: 1,
        }),
        1
    );
    assert_eq!(
        server_discriminant(&ServerMessage::Error {
            request_id: None,
            code: lightkeeper::remote_core::protocol::RemoteErrorCode::Internal,
            message: String::new(),
        }),
        11
    );
    assert_eq!(
        server_discriminant(&ServerMessage::McpCapabilities {
            request_id: 1,
            capabilities: McpCapabilities {
                enabled: false,
                hosts: Vec::new(),
            },
        }),
        // After SessionAccess (29) on the multi-client base; MCP appends at 30.
        30
    );
    assert_eq!(
        server_discriminant(&ServerMessage::McpHostStatus {
            request_id: 1,
            status: lightkeeper::mcp_access::McpHostStatus {
                host_id: String::new(),
                status: String::new(),
                platform: String::new(),
                groups: Vec::new(),
                monitors: Vec::new(),
                critical_count: 0,
                warning_count: 0,
                error_count: 0,
            },
        }),
        31
    );
    assert_eq!(
        server_discriminant(&ServerMessage::InvocationEvent(
            lightkeeper::frontend::InvocationEvent::Finished {
                invocation_id: 1,
                host_id: String::new(),
                errors: Vec::new(),
            }
        )),
        32
    );
}
