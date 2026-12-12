/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::HashMap;
use std::io::Write;
use std::process::{Command, Stdio};

use lightkeeper::Host;
use lightkeeper::module::*;
use lightkeeper::module::command::*;
use lightkeeper::module::command::docker::compose::SetImageTag;
use lightkeeper::module::platform_info::*;
use lightkeeper::enums::Criticality;

use crate::{CommandTestHarness, StubSsh2};


fn run_sed(arguments: &[&str], input: &str) -> String {
    let mut child = Command::new("sed").args(arguments)
        .stdin(Stdio::piped()).stdout(Stdio::piped())
        .spawn().unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap()
}

/// Returns the edited document and the number of changed lines.
fn apply(yaml: &str, service: &str, image: &str, new_image: &str) -> (String, usize) {
    let program = SetImageTag::sed_program(service, image, new_image);
    let changed_lines = run_sed(&["-E", "-n", "-e", &program], yaml).lines().filter(|line| !line.trim().is_empty()).count();
    let result = run_sed(&["-E", "-e", &program.replace("w /dev/stdout", "")], yaml);
    (result, changed_lines)
}

fn assert_changed(yaml: &str, service: &str, image: &str, new_image: &str) {
    let (result, changed_lines) = apply(yaml, service, image, new_image);
    assert_eq!(changed_lines, 1);

    let mut expected: serde_yaml::Value = serde_yaml::from_str(yaml).unwrap();
    expected["services"][service]["image"] = serde_yaml::Value::from(new_image);
    let actual: serde_yaml::Value = serde_yaml::from_str(&result).unwrap();
    assert_eq!(actual, expected);
}

fn assert_unchanged(yaml: &str, service: &str, image: &str, new_image: &str) {
    let (result, changed_lines) = apply(yaml, service, image, new_image);
    assert_eq!(changed_lines, 0);
    assert_eq!(result, yaml);
}

fn linux_root_host() -> Host {
    let mut host = Host::new("test", "127.0.0.1", "", &[]).unwrap();
    host.platform = PlatformInfo::linux(Flavor::Debian, "12.0");
    host.is_root = true;
    host
}

fn connector_message(parameters: &[&str]) -> Result<String, lightkeeper::error::LkError> {
    SetImageTag::new(&HashMap::new()).get_connector_message(
        linux_root_host(),
        parameters.iter().map(ToString::to_string).collect(),
    )
}

#[test]
fn test_set_image_tag_two_space_indentation() {
    assert_changed(
"services:
  web:
    image: postgres:17.2
  db:
    image: postgres:17.2
", "db", "postgres:17.2", "postgres:17.3");
}

#[test]
fn test_set_image_tag_four_space_indentation() {
    assert_changed(
"services:
    web:
        restart: always
        image: nginx:1.27
", "web", "nginx:1.27", "nginx:1.28");
}

#[test]
fn test_set_image_tag_quotes_and_comments() {
    assert_changed(
"services:
  web: # frontend
    # pinned on purpose
    image: \"nginx:1.27\"   # keep quotes
  db:
    image: 'postgres:17.2'
", "web", "nginx:1.27", "nginx:1.28");

    assert_changed(
"services:
  db:
    image: 'postgres:17.2'
", "db", "postgres:17.2", "postgres:17.3");
}

#[test]
fn test_set_image_tag_registry_and_untagged_images() {
    assert_changed(
"services:
  app:
    image: registry.example.com:5000/team/app:1.0
", "app", "registry.example.com:5000/team/app:1.0", "registry.example.com:5000/team/app:1.1");

    assert_changed(
"services:
  web:
    image: nginx
", "web", "nginx", "nginx:1.28");
}

#[test]
fn test_set_image_tag_named_tags() {
    assert_changed("services:\n  web:\n    image: nginx:stable\n", "web", "nginx:stable", "nginx:1.28");
    assert_changed("services:\n  web:\n    image: nginx:1.28\n", "web", "nginx:1.28", "nginx:stable-alpine");
    assert_unchanged("services:\n  web:\n    image: nginx:stable-alpine\n", "web", "nginx:stable", "nginx:mainline");
    assert!(connector_message(&["/srv/app/compose.yml", "app", "web", "nginx:stable", "mainline"]).is_ok());
    assert!(connector_message(&["/srv/app/compose.yml", "app", "web", "nginx:stable", "stable"]).is_err());
}

#[test]
fn test_set_image_tag_crlf_and_tab_after_colon() {
    assert_changed("services:\r\n  web:\r\n    image: nginx:1.27\r\n", "web", "nginx:1.27", "nginx:1.28");
    assert_changed("services:\n  web:\n    image:\tnginx:1.27\n", "web", "nginx:1.27", "nginx:1.28");
}

#[test]
fn test_set_image_tag_ignores_nested_keys_and_other_sections() {
    assert_changed(
"x-defaults:
  web:
    image: nginx:1.27
services:
  web:
    build:
      image: nginx:1.27
    environment:
      IMAGE: nginx:1.27

    image: nginx:1.27
    labels:
      - image=nginx:1.27
  web-api:
    image: nginx:1.27
networks:
  web:
    image: nginx:1.27
", "web", "nginx:1.27", "nginx:1.28");
}

#[test]
fn test_set_image_tag_unsupported_formats_are_unchanged() {
    // Flow style
    assert_unchanged("services:\n  web: {image: nginx:1.27}\n", "web", "nginx:1.27", "nginx:1.28");
    // Quoted service key
    assert_unchanged("services:\n  \"web\":\n    image: nginx:1.27\n", "web", "nginx:1.27", "nginx:1.28");
    // Folded scalar
    assert_unchanged("services:\n  web:\n    image: >-\n      nginx:1.27\n", "web", "nginx:1.27", "nginx:1.28");
    // Variable
    assert_unchanged("services:\n  web:\n    image: nginx:${TAG}\n", "web", "nginx:1.27", "nginx:1.28");
    // Image from merge key
    assert_unchanged(
"x-base: &base
  image: nginx:1.27
services:
  web:
    <<: *base
", "web", "nginx:1.27", "nginx:1.28");
    // Fields not at twice the service indentation
    assert_unchanged("services:\n  web:\n      image: nginx:1.27\n", "web", "nginx:1.27", "nginx:1.28");
}

#[test]
fn test_set_image_tag_mismatching_current_image_is_unchanged() {
    assert_unchanged("services:\n  web:\n    image: nginx:1.27\n", "web", "nginx:1.26", "nginx:1.28");
    assert_unchanged("services:\n  web:\n    image: nginx:1.27-alpine\n", "web", "nginx:1.27", "nginx:1.28");
    assert_unchanged("services:\n  web:\n    image: nginx:1x27\n", "web", "nginx:1.27", "nginx:1.28");
}

#[test]
fn test_set_image_tag_multiple_matches_are_counted() {
    // A nested key with the service's name matches too. The dry run makes the command reject this.
    let (_, changed_lines) = apply(
"services:
  web:
    image: nginx:1.27
  proxy:
    web:
        image: nginx:1.27
", "web", "nginx:1.27", "nginx:1.28");
    assert_eq!(changed_lines, 2);
}

#[test]
fn test_set_image_tag_parameter_validation() {
    let file = "/srv/app/compose.yml";
    let message = connector_message(&[file, "app", "web", "nginx:1.27", "1.28"]).unwrap();
    assert!(message.starts_with("'sh' '-c' "));
    assert!(message.ends_with(&format!("'{file}'")));

    assert!(connector_message(&[file, "app", "web", "nginx:1.27"]).is_err());
    assert!(connector_message(&["compose.yml", "app", "web", "nginx:1.27", "1.28"]).is_err());
    assert!(connector_message(&[file, "app", "-web", "nginx:1.27", "1.28"]).is_err());
    assert!(connector_message(&[file, "app", "web", "sha256:abc", "1.28"]).is_err());
    assert!(connector_message(&[file, "app", "web", "nginx@sha256:abc", "1.28"]).is_err());
    assert!(connector_message(&[file, "app", "web", "nginx:1.27", "1.27"]).is_err());
    assert!(connector_message(&[file, "app", "web", "nginx:1.27", "1.28;reboot"]).is_err());
    assert!(connector_message(&[file, "app", "web", "nginx:1.27", "-1.28"]).is_err());
}

#[test]
fn test_set_image_tag_success() {
    let new_stub_ssh = |_settings: &HashMap<String, String>| StubSsh2::new_any("    image: nginx:1.28", 0);
    let mut harness = CommandTestHarness::new_command_tester(
        PlatformInfo::linux(Flavor::Debian, "12.0"),
        (StubSsh2::get_metadata(), new_stub_ssh),
        (SetImageTag::get_metadata(), SetImageTag::new_command_module),
    );
    let module_id = SetImageTag::get_metadata().module_spec.id.clone();

    harness.execute_command(&module_id, vec![
        "/mnt/containers/project1/docker-compose.yml".to_string(),
        "project1".to_string(),
        "service1".to_string(),
        "nginx:1.27".to_string(),
        "1.28".to_string(),
    ]);

    harness.verify_next_command_result(&module_id, |result| {
        assert_eq!(result.criticality, Criticality::Info);
        assert!(result.message.contains("Image tag changed"));
    });
}

#[test]
fn test_set_image_tag_not_found() {
    let new_stub_ssh = |_settings: &HashMap<String, String>| StubSsh2::new_any("", 1);
    let mut harness = CommandTestHarness::new_command_tester(
        PlatformInfo::linux(Flavor::Debian, "12.0"),
        (StubSsh2::get_metadata(), new_stub_ssh),
        (SetImageTag::get_metadata(), SetImageTag::new_command_module),
    );
    let module_id = SetImageTag::get_metadata().module_spec.id.clone();

    harness.execute_command(&module_id, vec![
        "/mnt/containers/project1/docker-compose.yml".to_string(),
        "project1".to_string(),
        "service1".to_string(),
        "nginx:1.27".to_string(),
        "1.28".to_string(),
    ]);

    harness.verify_next_error(&module_id, |error| {
        assert_eq!(error.criticality, Criticality::Error);
        assert!(error.message.contains("not found exactly once") || error.message.contains(&module_id));
    });
}
