/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::HashMap;

use lightkeeper::mcp_access::{
    is_safe_mcp_custom_param, resolve_effective_host, HostModuleCatalog, McpAccessGlobal,
    McpAccessHostOverride, McpAccessMode, McpModulesMode,
};
use lightkeeper::module::ModuleAccess;

fn sample_catalog() -> HostModuleCatalog {
    let mut monitors = HashMap::new();
    monitors.insert("os".into(), ModuleAccess::Read);
    monitors.insert("docker-containers".into(), ModuleAccess::Read);

    let mut commands = HashMap::new();
    commands.insert("logs".into(), ModuleAccess::Read);
    commands.insert("docker-restart".into(), ModuleAccess::Write);
    commands.insert("reboot".into(), ModuleAccess::Delete);

    HostModuleCatalog { monitors, commands }
}

#[test]
fn disabled_global_exposes_nothing() {
    let global = McpAccessGlobal {
        enabled: false,
        ..McpAccessGlobal::default()
    };
    let host = McpAccessHostOverride::default();
    let effective = resolve_effective_host(&global, &host, &sample_catalog());
    assert_eq!(effective.mode, McpAccessMode::Off);
    assert!(effective.monitors.is_empty());
    assert!(effective.commands.is_empty());
}

#[test]
fn read_only_follow_excludes_write_and_delete() {
    let global = McpAccessGlobal {
        enabled: true,
        default_mode: McpAccessMode::ReadOnly,
        default_modules: McpModulesMode::FollowHost,
        ..McpAccessGlobal::default()
    };
    let effective = resolve_effective_host(&global, &McpAccessHostOverride::default(), &sample_catalog());
    assert_eq!(effective.mode, McpAccessMode::ReadOnly);
    assert!(effective.monitors.contains("os"));
    assert!(effective.commands.contains("logs"));
    assert!(!effective.commands.contains("docker-restart"));
    assert!(!effective.commands.contains("reboot"));
}

#[test]
fn read_write_follow_includes_write_and_delete() {
    let global = McpAccessGlobal {
        enabled: true,
        default_mode: McpAccessMode::ReadWrite,
        default_modules: McpModulesMode::FollowHost,
        ..McpAccessGlobal::default()
    };
    let effective = resolve_effective_host(&global, &McpAccessHostOverride::default(), &sample_catalog());
    assert!(effective.commands.contains("logs"));
    assert!(effective.commands.contains("docker-restart"));
    assert!(effective.commands.contains("reboot"));
}

#[test]
fn host_override_disables_inherited_and_adds_extra() {
    let global = McpAccessGlobal {
        enabled: true,
        default_mode: McpAccessMode::ReadWrite,
        default_modules: McpModulesMode::FollowHost,
        ..McpAccessGlobal::default()
    };
    let host = McpAccessHostOverride {
        disabled_commands: vec!["reboot".into()],
        extra_commands: vec![],
        ..McpAccessHostOverride::default()
    };
    let effective = resolve_effective_host(&global, &host, &sample_catalog());
    assert!(!effective.commands.contains("reboot"));
    assert!(effective.commands.contains("docker-restart"));
}

#[test]
fn modules_none_only_extras() {
    let global = McpAccessGlobal {
        enabled: true,
        default_mode: McpAccessMode::ReadWrite,
        default_modules: McpModulesMode::None,
        ..McpAccessGlobal::default()
    };
    let host = McpAccessHostOverride {
        extra_commands: vec!["logs".into()],
        ..McpAccessHostOverride::default()
    };
    let effective = resolve_effective_host(&global, &host, &sample_catalog());
    assert!(effective.monitors.is_empty());
    assert_eq!(effective.commands.len(), 1);
    assert!(effective.commands.contains("logs"));
}

#[test]
fn host_mode_overrides_global() {
    let global = McpAccessGlobal {
        enabled: true,
        default_mode: McpAccessMode::ReadWrite,
        ..McpAccessGlobal::default()
    };
    let host = McpAccessHostOverride {
        mode: Some(McpAccessMode::Off),
        ..McpAccessHostOverride::default()
    };
    let effective = resolve_effective_host(&global, &host, &sample_catalog());
    assert_eq!(effective.mode, McpAccessMode::Off);
    assert!(effective.commands.is_empty());
}

#[test]
fn mcp_custom_param_charset() {
    assert!(is_safe_mcp_custom_param("nginx.service"));
    assert!(is_safe_mcp_custom_param("/var/log/app"));
    assert!(!is_safe_mcp_custom_param(""));
    assert!(!is_safe_mcp_custom_param("a b"));
    assert!(!is_safe_mcp_custom_param("a;b"));
    assert!(!is_safe_mcp_custom_param("$HOME"));
}
