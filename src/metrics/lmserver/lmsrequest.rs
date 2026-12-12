/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

///
/// This module contains the client-server communication protocol of the locally run LMServer metrics server.
/// Protocol version 1.5
///
/// Messages in both directions are prefixed with their length as a little-endian u32.
///
use std::collections::HashMap;
#[cfg(any(feature = "gui", feature = "core"))]
use std::fmt::Debug;

use serde::{Deserialize, Serialize};

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Metric {
    pub time: i64,
    pub label: String,
    pub value: f32,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct AlertEvent {
    /// Unix timestamp in seconds.
    pub time: i64,
    pub host_id: String,
    pub monitor_id: String,
    pub entry_id: String,
    pub label: String,
    pub value: String,
    /// `Criticality` as `u8` (`Criticality as u8` / `Criticality::try_from`).
    pub from_level: u8,
    /// `Criticality` as `u8` (`Criticality as u8` / `Criticality::try_from`).
    pub to_level: u8,
}

#[cfg(any(feature = "gui", feature = "core"))]
#[derive(Serialize, Deserialize)]
pub struct LMSRequest {
    pub request_id: u64,
    /// Requester sets this to unix time in milliseconds.
    pub time: u32,
    pub request_type: RequestType,
}

#[cfg(any(feature = "gui", feature = "core"))]
#[derive(Serialize, Deserialize)]
pub enum RequestType {
    Healthcheck,
    Exit,
    MetricsInsert {
        host_id: String,
        metric_id: String,
        metrics: Vec<Metric>,
    },
    MetricsQuery {
        host_id: String,
        metric_id: String,
        /// Unix timestamp in seconds.
        start_time: i64,
        /// Unix timestamp in seconds.
        end_time: i64,
        /// Approximate maximum number of points per label inside the range. 0 returns all points.
        max_points: u32,
        aggregation: Aggregation,
    },
    AlertInsert {
        events: Vec<AlertEvent>,
    },
    /// Empty `host_id`, `monitor_id`, or `search_text` means no filter on that field.
    /// `search_text` matches a case-insensitive substring of host_id, monitor_id, or label.
    AlertQuery {
        host_id: String,
        monitor_id: String,
        /// Unix timestamp in seconds.
        start_time: i64,
        /// Unix timestamp in seconds.
        end_time: i64,
        search_text: String,
    },
    /// Applies to the rest of the connection. Empty `license_key` removes the license.
    /// Revocation list is ignored if its signature doesn't verify or its version is older than the last accepted.
    SetLicense {
        license_key: String,
        revocation_list: Vec<u8>,
        revocation_list_signature: Vec<u8>,
    },
}

/// How points are combined when the range is split into equal time buckets.
#[cfg(any(feature = "gui", feature = "core"))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Aggregation {
    /// Keeps the lowest and highest point of each bucket so spikes stay visible.
    #[default]
    MinMax,
    Average,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LicenseStatus {
    #[default]
    None,
    Valid,
    Expired,
    Revoked,
    Invalid,
}

#[cfg(any(feature = "gui", feature = "core"))]
impl LMSRequest {
    pub fn exit() -> Self {
        LMSRequest {
            request_id: 0,
            time: 0,
            request_type: RequestType::Exit,
        }
    }
}

#[cfg(any(feature = "gui", feature = "core"))]
impl Debug for LMSRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ServiceRequest({})", self.request_id)
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct LMSResponse {
    pub request_id: u64,
    /// In milliseconds. 0 if not set.
    pub lag: u32,
    pub metrics: HashMap<String, Vec<Metric>>,
    pub alerts: Vec<AlertEvent>,
    pub errors: Vec<String>,
}

/// Response as sent by lmserver. Bincode encodes nested struct fields in order, so this matches lmserver's flat
/// response. License fields are kept out of `LMSResponse` since it's also used in the remote core protocol.
#[cfg(any(feature = "gui", feature = "core"))]
#[derive(Deserialize)]
pub struct LMSServerResponse {
    pub response: LMSResponse,
    pub license_status: LicenseStatus,
    /// Unix timestamp in seconds of the last valid day (UTC). 0 means perpetual or no license.
    pub license_expiry: i64,
}
