/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

/// Limits memory used by output from monitored hosts.
pub const MAX_RESPONSE_SIZE: usize = 64 * 1024 * 1024;

pub mod connection_module;
pub use connection_module::ConnectionModule;
pub use connection_module::Connector;
pub use connection_module::BoxCloneableConnector;

pub mod request_response;
pub use request_response::ConnectorRequest;
pub use request_response::RequestResponse;
pub use request_response::RequestType;
pub use request_response::ResponseMessage;

#[cfg(any(feature = "gui", feature = "core"))]
pub mod ssh;
#[cfg(any(feature = "gui", feature = "core"))]
pub use ssh::Ssh2;

pub mod http;
pub use http::Http;

pub mod http_jwt;
pub use http_jwt::HttpJwt;

#[cfg(any(feature = "gui", feature = "core"))]
pub mod local_command;
#[cfg(any(feature = "gui", feature = "core"))]
pub use local_command::LocalCommand;

pub mod tcp;
pub use tcp::Tcp;