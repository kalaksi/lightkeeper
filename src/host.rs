/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::HashMap;
use std::{net::IpAddr, net::Ipv4Addr, net::ToSocketAddrs};

use serde::{Deserialize, Serialize};

#[cfg(any(feature = "gui", feature = "core"))]
use crate::enums::Criticality;
use crate::enums::HostStatus;
use crate::module::monitoring::MonitoringData;
use crate::module::PlatformInfo;
use crate::{error::*, utils};

/// Certificate monitor is implemented as a special internal host.
pub const CERT_MONITOR_HOST_ID: &str = "_cert-monitor";

#[derive(Clone, Serialize, Deserialize)]
pub struct Host {
    pub name: String,
    pub fqdn: String,
    pub ip_address: IpAddr,
    pub platform: PlatformInfo,
    pub settings: Vec<HostSetting>,
    /// True when the SSH connector username is root (default).
    #[serde(default)]
    pub is_root: bool,
}

impl Host {
    pub fn new(name: &str, ip_address: &str, fqdn: &str, settings: &[HostSetting]) -> Result<Self, LkError> {
        if !utils::string_validation::is_alphanumeric_with(name, "-") {
            log::error!("Host name {} contains invalid characters and is ignored", name);
            return Err(LkError::new(ErrorKind::InvalidConfig, "Invalid host name"));
        }

        // Normalize unset/unspecified to IPv4 0.0.0.0 (config sentinel).
        let parsed_ip = match utils::host_address::parse_ip_literal(ip_address) {
            Some(address) if !address.is_unspecified() => address,
            Some(_) => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            None if ip_address.is_empty() => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            None => {
                log::error!("Failed to parse IP address {}", ip_address);
                IpAddr::V4(Ipv4Addr::UNSPECIFIED)
            }
        };

        let new = Host {
            name: name.to_string(),
            fqdn: fqdn.to_string(),
            ip_address: parsed_ip,
            platform: PlatformInfo::new(),
            settings: settings.to_vec(),
            is_root: false,
        };

        Ok(new)
    }

    pub fn empty(name: &str, settings: &[HostSetting]) -> Self {
        Host {
            name: name.to_string(),
            fqdn: String::default(),
            ip_address: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            platform: PlatformInfo::default(),
            settings: settings.to_vec(),
            is_root: false,
        }
    }

    // Make sure IP address is defined by resolving FQDN if IP address is missing.
    pub fn resolve_ip(&mut self) -> Result<(), String> {
        if self.ip_address.is_unspecified() {
            if self.fqdn.is_empty() {
                return Err(format!("Host {} does not have FQDN or IP address defined.", self.name));
            }
            else {
                // Prefer AAAA when present so dual-stack FQDNs get usable IPv6.
                let addresses = match format!("{}:0", self.fqdn).to_socket_addrs() {
                    Ok(addresses) => addresses.collect::<Vec<_>>(),
                    Err(error) => return Err(format!("Failed to resolve {}: {}", self.fqdn, error)),
                };

                let address = addresses.iter().find(|address| address.is_ipv6()).or_else(|| addresses.first());
                if let Some(address) = address {
                    self.ip_address = address.ip();
                }
                else {
                    return Err(format!("Failed to resolve {}: No addresses found.", self.fqdn));
                }
                return Ok(());
            }
        }
        Ok(())
    }

    /// Returns address for host preferring FQDN if configured.
    pub fn get_address(&self) -> String {
        if !self.fqdn.is_empty() {
            self.fqdn.clone()
        }
        else {
            self.ip_address.to_string()
        }
    }

    /// Whether commands should prefix sudo (host allows sudo and session is not already root).
    pub fn should_use_sudo(&self) -> bool {
        self.settings.contains(&HostSetting::UseSudo) && !self.is_root
    }
}

impl Default for Host {
    fn default() -> Self {
        Host {
            name: String::default(),
            fqdn: String::default(),
            ip_address: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            platform: PlatformInfo::default(),
            settings: Vec::default(),
            is_root: false,
        }
    }
}

/// Host settings should be controlled only through configuration files.
#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HostSetting {
    None,
    #[default]
    /// Use sudo for commands that require higher privileges.
    UseSudo,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct HostState {
    pub host: Host,
    pub status: HostStatus,
    /// Host has received a real-time update for platform info.
    pub just_initialized: bool,
    pub is_initialized: bool,
    /// Monitor ID as key.
    pub monitor_data: HashMap<String, MonitoringData>,
    /// Invocations in progress. Keeps track of monitor progress. Empty when all is done.
    pub monitor_invocations: HashMap<u64, InvocationDetails>,
    /// Invocations in progress. Keeps track of command progress. Empty when all is done.
    pub command_invocations: HashMap<u64, InvocationDetails>,
}

#[cfg(any(feature = "gui", feature = "core"))]
impl HostState {
    pub(crate) fn from_host(host: Host, status: HostStatus) -> Self {
        HostState {
            host: host,
            status: status,
            just_initialized: false,
            is_initialized: false,
            monitor_data: HashMap::new(),
            monitor_invocations: HashMap::new(),
            command_invocations: HashMap::new(),
        }
    }

    pub(crate) fn update_status(&mut self) {
        // There should always be some monitoring data available at this point.
        let critical_monitor = self
            .monitor_data
            .iter()
            .find(|(_, data)| data.is_critical && data.values.back().unwrap().criticality == Criticality::Critical);

        if let Some((name, _)) = critical_monitor {
            log::debug!("Host is now down since monitor \"{}\" is at critical level", name);
        }

        self.status = if critical_monitor.is_some() {
            HostStatus::Down
        }
        else if self.is_initialized {
            HostStatus::Up
        }
        else if !self.monitor_invocations.is_empty() {
            HostStatus::Pending
        }
        else {
            HostStatus::Unknown
        };
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct InvocationDetails {
    pub invocation_id: u64,
    pub time: chrono::DateTime<chrono::Utc>,
    pub category: String,
    pub progress: u8,
}

impl InvocationDetails {
    pub fn new(invocation_id: u64, category: String) -> Self {
        InvocationDetails {
            invocation_id: invocation_id,
            time: chrono::Utc::now(),
            category: category,
            progress: 0,
        }
    }
}
