/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

//! MCP access policy resolution (global + per-host). Enforced by core for `mcp.sock` sessions.

use std::collections::{BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::module::ModuleAccess;

const DEFAULT_SOCKET_GROUP: &str = "lightkeeper-mcp";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpAccessMode {
    Off,
    #[serde(rename = "read_only")]
    ReadOnly,
    #[serde(rename = "read_write")]
    ReadWrite,
}

impl McpAccessMode {
    pub fn as_str(self) -> &'static str {
        match self {
            McpAccessMode::Off => "off",
            McpAccessMode::ReadOnly => "read_only",
            McpAccessMode::ReadWrite => "read_write",
        }
    }

    pub fn allows_module_access(self, access: ModuleAccess) -> bool {
        match self {
            McpAccessMode::Off => false,
            McpAccessMode::ReadOnly => access.allowed_for_read_only(),
            McpAccessMode::ReadWrite => access.allowed_for_read_write(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpModulesMode {
    #[serde(rename = "follow_host")]
    FollowHost,
    None,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpAccessGlobal {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "McpAccessGlobal::default_socket_group")]
    pub socket_group: String,
    #[serde(default = "McpAccessGlobal::default_mode")]
    pub default_mode: McpAccessMode,
    #[serde(default = "McpAccessGlobal::default_modules")]
    pub default_modules: McpModulesMode,
}

impl Default for McpAccessGlobal {
    fn default() -> Self {
        Self {
            enabled: false,
            socket_group: Self::default_socket_group(),
            default_mode: Self::default_mode(),
            default_modules: Self::default_modules(),
        }
    }
}

impl McpAccessGlobal {
    fn default_socket_group() -> String {
        DEFAULT_SOCKET_GROUP.to_string()
    }

    fn default_mode() -> McpAccessMode {
        McpAccessMode::ReadOnly
    }

    fn default_modules() -> McpModulesMode {
        McpModulesMode::FollowHost
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpAccessHostOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<McpAccessMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modules: Option<McpModulesMode>,
    /// Inherited modules excluded from MCP (still listed in UI as disabled).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disabled_monitors: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disabled_commands: Vec<String>,
    /// Explicitly added modules (not from follow-host set).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_monitors: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_commands: Vec<String>,
}

/// Host's effective Lightkeeper modules with their metadata access class.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostModuleCatalog {
    pub monitors: HashMap<String, ModuleAccess>,
    pub commands: HashMap<String, ModuleAccess>,
}

/// Resolved MCP exposure for one host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectiveMcpHost {
    pub mode: McpAccessMode,
    pub modules_mode: McpModulesMode,
    pub monitors: BTreeSet<String>,
    pub commands: BTreeSet<String>,
}

/// Resolved MCP policy for the currently applied configuration.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct McpPolicy {
    pub enabled: bool,
    pub hosts: HashMap<String, EffectiveMcpHost>,
}

/// Prompt field advertised for MCP command modules (`DisplayOptions::user_parameters`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpUserParameter {
    pub field_type: String,
    pub label: String,
    pub is_secret: bool,
    pub default_value: String,
    pub units: Vec<String>,
    pub validator_regexp: String,
    pub options: Vec<String>,
}

/// Compact module entry for `GetMcpCapabilities`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpModuleCapability {
    pub id: String,
    pub access: String,
    pub description: String,
    /// Empty for monitors; command modules may list `user_parameters`.
    #[serde(default)]
    pub user_parameters: Vec<McpUserParameter>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpHostCapability {
    pub host_id: String,
    pub mode: McpAccessMode,
    pub monitors: Vec<McpModuleCapability>,
    pub commands: Vec<McpModuleCapability>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpCapabilities {
    pub enabled: bool,
    pub hosts: Vec<McpHostCapability>,
}

/// Latest value for one MCP-allowed monitor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpMonitorStatus {
    pub id: String,
    pub value: String,
    pub label: String,
    pub criticality: String,
}

/// Compact host status for MCP (`GetMcpHostStatus`). Not a full `HostDisplayData` dump.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpHostStatus {
    pub host_id: String,
    pub status: String,
    pub platform: String,
    pub groups: Vec<String>,
    pub monitors: Vec<McpMonitorStatus>,
    pub critical_count: u32,
    pub warning_count: u32,
    pub error_count: u32,
}

pub fn resolve_host_mode(global: &McpAccessGlobal, host: &McpAccessHostOverride) -> McpAccessMode {
    host.mode.unwrap_or(global.default_mode)
}

pub fn resolve_host_modules_mode(
    global: &McpAccessGlobal,
    host: &McpAccessHostOverride,
) -> McpModulesMode {
    host.modules.unwrap_or(global.default_modules)
}

/// Resolve MCP-exposed monitors/commands for a host. `catalog` is the host's effective LK modules
/// (groups + overrides) with access metadata. Extra module ids must also appear in `catalog` with access.
pub fn resolve_effective_host(
    global: &McpAccessGlobal,
    host: &McpAccessHostOverride,
    catalog: &HostModuleCatalog,
) -> EffectiveMcpHost {
    let mode = resolve_host_mode(global, host);
    let modules_mode = resolve_host_modules_mode(global, host);

    if !global.enabled || mode == McpAccessMode::Off {
        return EffectiveMcpHost {
            mode: if global.enabled { mode } else { McpAccessMode::Off },
            modules_mode,
            monitors: BTreeSet::new(),
            commands: BTreeSet::new(),
        };
    }

    let disabled_monitors: HashSet<&str> =
        host.disabled_monitors.iter().map(String::as_str).collect();
    let disabled_commands: HashSet<&str> =
        host.disabled_commands.iter().map(String::as_str).collect();

    let mut monitors = BTreeSet::new();
    let mut commands = BTreeSet::new();

    if modules_mode == McpModulesMode::FollowHost {
        for (id, access) in &catalog.monitors {
            if disabled_monitors.contains(id.as_str()) {
                continue;
            }
            if mode.allows_module_access(*access) {
                monitors.insert(id.clone());
            }
        }
        for (id, access) in &catalog.commands {
            if disabled_commands.contains(id.as_str()) {
                continue;
            }
            if mode.allows_module_access(*access) {
                commands.insert(id.clone());
            }
        }
    }

    for id in &host.extra_monitors {
        if disabled_monitors.contains(id.as_str()) {
            continue;
        }
        if let Some(access) = catalog.monitors.get(id) {
            if mode.allows_module_access(*access) {
                monitors.insert(id.clone());
            }
        }
    }
    for id in &host.extra_commands {
        if disabled_commands.contains(id.as_str()) {
            continue;
        }
        if let Some(access) = catalog.commands.get(id) {
            if mode.allows_module_access(*access) {
                commands.insert(id.clone());
            }
        }
    }

    EffectiveMcpHost {
        mode,
        modules_mode,
        monitors,
        commands,
    }
}

/// Global default safe charset for MCP custom-command argv parameters.
pub fn is_safe_mcp_custom_param(value: &str) -> bool {
    if value.is_empty() {
        return false;
    }
    value.chars().all(|ch| {
        ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | '@' | ':' | '+' | '/')
    })
}
