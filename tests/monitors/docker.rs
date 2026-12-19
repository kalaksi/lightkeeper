use std::collections::{BTreeMap, BTreeSet, HashMap};

use lightkeeper::module::*;
use lightkeeper::module::connection::ResponseMessage;
use lightkeeper::module::monitoring::*;
use lightkeeper::module::monitoring::docker;
use lightkeeper::module::platform_info::*;
use lightkeeper::enums::Criticality;
use lightkeeper::configuration;
use lightkeeper::Host;

use crate::{MonitorTestHarness, StubSsh2, StubHttp, TEST_HOST_ID};


#[test]
fn test_compose() {
    let new_stub_ssh = |_settings: &HashMap<String, String>| {
        StubSsh2::new(r#"'sudo' 'curl' '-q' '-s' '--unix-socket' '/var/run/docker.sock' 'http://localhost/containers/json?all=true'"#,
r#"[{
  "Id": "abc123",
  "Names": ["/project1_service1"],
  "Image": "nginx:latest",
  "State": "running",
  "Status": "Up 2 hours",
  "Ports": [],
  "Labels": {
    "com.docker.compose.config-hash": "hash123",
    "com.docker.compose.project": "project1",
    "com.docker.compose.project.working_dir": "/opt/project1",
    "com.docker.compose.service": "service1"
  }
}]"#, 0)
    };

    let mut harness = MonitorTestHarness::new_monitor_tester(
        PlatformInfo::linux(Flavor::Debian, "12.0"),
        (StubSsh2::get_metadata(), new_stub_ssh),
        (docker::Compose::get_metadata(), docker::Compose::new_monitoring_module),
    );

    harness.refresh_monitors();

    harness.verify_next_datapoint(&docker::Compose::get_metadata().module_spec.id, |datapoint| {
        let datapoint = datapoint.expect("Should have datapoint");
        assert_eq!(datapoint.multivalue.len(), 1);
        assert_eq!(datapoint.multivalue[0].label, "project1");
        assert_eq!(datapoint.multivalue[0].value, "Up 2 hours");
        assert_eq!(datapoint.multivalue[0].multivalue.len(), 1);
        assert_eq!(datapoint.multivalue[0].multivalue[0].label, "service1");
    });
}

#[test]
fn test_containers() {
    let new_stub_ssh = |_settings: &HashMap<String, String>| {
        StubSsh2::new(r#"'sudo' 'curl' '-q' '-s' '--unix-socket' '/var/run/docker.sock' 'http://localhost/containers/json?all=true'"#,
r#"[{
  "Id": "abc123",
  "Names": ["/container1"],
  "Image": "nginx:latest",
  "State": "running",
  "Status": "Up 2 hours",
  "Ports": [],
  "Labels": {}
}, {
  "Id": "def456",
  "Names": ["/container2"],
  "Image": "redis:latest",
  "State": "exited",
  "Status": "Exited (0) 1 hour ago",
  "Ports": [],
  "Labels": {}
}]"#, 0)
    };

    let mut harness = MonitorTestHarness::new_monitor_tester(
        PlatformInfo::linux(Flavor::Debian, "12.0"),
        (StubSsh2::get_metadata(), new_stub_ssh),
        (docker::Containers::get_metadata(), docker::Containers::new_monitoring_module),
    );

    harness.refresh_monitors();

    harness.verify_next_datapoint(&docker::Containers::get_metadata().module_spec.id, |datapoint| {
        let datapoint = datapoint.expect("Should have datapoint");
        assert_eq!(datapoint.multivalue.len(), 2);
        assert_eq!(datapoint.multivalue[0].label, "container1");
        assert_eq!(datapoint.multivalue[0].value, "running");
        assert_eq!(datapoint.multivalue[0].criticality, Criticality::Normal);
        assert_eq!(datapoint.multivalue[1].label, "container2");
        assert_eq!(datapoint.multivalue[1].value, "exited");
        assert_eq!(datapoint.multivalue[1].criticality, Criticality::Normal);
    });
}

#[test]
fn test_images() {
    let new_stub_ssh = |_settings: &HashMap<String, String>| {
        // Using a timestamp from about 100 days ago
        StubSsh2::new(r#"'sudo' 'curl' '-q' '-s' '--unix-socket' '/var/run/docker.sock' 'http://localhost/images/json'"#,
r#"[{
  "Id": "sha256:abc123",
  "Created": 1700000000,
  "RepoTags": ["nginx:latest"],
  "Size": 100000000
}, {
  "Id": "sha256:def456",
  "Created": 1600000000,
  "RepoTags": ["redis:latest"],
  "Size": 50000000
}]"#, 0)
    };

    let mut harness = MonitorTestHarness::new_monitor_tester(
        PlatformInfo::linux(Flavor::Debian, "12.0"),
        (StubSsh2::get_metadata(), new_stub_ssh),
        (docker::Images::get_metadata(), docker::Images::new_monitoring_module),
    );

    harness.refresh_monitors();

    harness.verify_next_datapoint(&docker::Images::get_metadata().module_spec.id, |datapoint| {
        let datapoint = datapoint.expect("Should have datapoint");
        assert_eq!(datapoint.multivalue.len(), 2);
        assert_eq!(datapoint.multivalue[0].label, "nginx:latest");
        assert!(datapoint.multivalue[0].value.contains("days old"));
        assert_eq!(datapoint.multivalue[1].label, "redis:latest");
    });
}

#[test]
/// Test handling of invalid responses of all docker-category monitors.
fn test_invalid_responses() {
    let new_stub_ssh = |_settings: &HashMap<String, String>| {
        StubSsh2::new_any("invalid-json-response", 1)
    };

    let mut harness = MonitorTestHarness::new_monitor_testers(
        PlatformInfo::linux(Flavor::Debian, "12.0"),
        (StubSsh2::get_metadata(), new_stub_ssh),
        vec![
            (docker::Compose::get_metadata(), docker::Compose::new_monitoring_module),
            (docker::Containers::get_metadata(), docker::Containers::new_monitoring_module),
            (docker::Images::get_metadata(), docker::Images::new_monitoring_module),
        ],
    );

    harness.refresh_monitors();

    harness.verify_next_datapoint(&docker::Compose::get_metadata().module_spec.id, |datapoint| {
        assert_eq!(datapoint.is_none(), true);
    });

    harness.verify_next_datapoint(&docker::Containers::get_metadata().module_spec.id, |datapoint| {
        assert_eq!(datapoint.is_none(), true);
    });

    harness.verify_next_datapoint(&docker::Images::get_metadata().module_spec.id, |datapoint| {
        assert_eq!(datapoint.is_none(), true);
    });
}

#[test]
fn test_image_updates_up_to_date() {
    StubHttp::clear_responses();
    let _connector = StubHttp::new(
        "https://registry-1.docker.io/v2/library/test-service/manifests/latest",
        "sha256:localdigest",
    );

    let mut host_settings = configuration::HostSettings::default();
    host_settings.address = "127.0.0.1".to_string();
    host_settings.effective.host_settings = vec![lightkeeper::HostSetting::UseSudo];

    host_settings.effective.monitors.insert(
        docker::Images::get_metadata().module_spec.id.clone(),
        configuration::MonitorConfig {
            version: "0.0.1".to_string(),
            ..Default::default()
        }
    );

    host_settings.effective.monitors.insert(
        docker::ImageUpdates::get_metadata().module_spec.id.clone(),
        configuration::MonitorConfig {
            version: "0.0.1".to_string(),
            settings: BTreeMap::from([(String::from("refresh_interval"), String::from("0"))]),
            ..Default::default()
        }
    );

    host_settings.effective.connectors.insert(
        StubSsh2::get_metadata().module_spec.id.clone(),
        configuration::ConnectorConfig::default()
    );

    let mut http_jwt_metadata = StubHttp::get_metadata();
    http_jwt_metadata.module_spec = ModuleSpecification::connector("http-jwt", "0.0.1");
    host_settings.effective.connectors.insert(
        http_jwt_metadata.module_spec.id.clone(),
        configuration::ConnectorConfig::default()
    );

    let hosts_config = configuration::Hosts {
        hosts: BTreeMap::from([(TEST_HOST_ID.to_string(), host_settings)]),
        predefined_platforms: BTreeMap::from([(TEST_HOST_ID.to_string(), PlatformInfo::linux(Flavor::Debian, "12.0"))]),
        ..Default::default()
    };

    let module_factory = ModuleFactory::new_with(
        vec![
            (StubSsh2::get_metadata(), |_settings: &HashMap<String, String>| {
                let mut ssh = StubSsh2::default();
                ssh.add_response(r#"'sudo' 'curl' '-q' '-s' '--unix-socket' '/var/run/docker.sock' 'http://localhost/images/json'"#,
r#"[{
  "Id": "sha256:abc123",
  "Created": 1700000000,
  "RepoTags": ["test-service:latest"],
  "RepoDigests": ["test-service@sha256:localdigest"],
  "Size": 100000000
}]"#, 0);
                Box::new(ssh) as connection::Connector
            }),
            (http_jwt_metadata.clone(), |_settings: &HashMap<String, String>| {
                StubHttp::new(
                    "https://registry-1.docker.io/v2/library/test-service/manifests/latest",
                    "sha256:localdigest",
                )
            }),
        ],
        vec![
            (docker::Images::get_metadata(), docker::Images::new_monitoring_module),
            (docker::ImageUpdates::get_metadata(), docker::ImageUpdates::new_monitoring_module),
        ],
        vec![]
    );

    let mut harness = MonitorTestHarness::new(hosts_config, module_factory);
    harness.refresh_monitors();
    harness.wait_for_completion();
    std::thread::sleep(std::time::Duration::from_millis(1000));

    let display_data = harness.host_manager.borrow().get_display_data();
    let host_display = display_data.hosts.get(TEST_HOST_ID).unwrap();

    let extension_data = host_display.host_state.monitor_data
        .get(&docker::ImageUpdates::get_metadata().module_spec.id)
        .expect("Extension monitor data should exist");
    let latest_datapoint = extension_data.values.back().unwrap();
    assert_eq!(latest_datapoint.multivalue.len(), 1);
    assert_eq!(latest_datapoint.multivalue[0].label, "test-service:latest");
    assert_eq!(latest_datapoint.multivalue[0].value, "Up-to-date");
    assert_eq!(latest_datapoint.multivalue[0].criticality, Criticality::Normal);
}

#[test]
fn test_image_updates_outdated() {
    StubHttp::clear_responses();
    let _connector = StubHttp::new(
        "https://registry-1.docker.io/v2/library/outdated-service/manifests/latest",
        "sha256:remotedigest",
    );

    let mut host_settings = configuration::HostSettings::default();
    host_settings.address = "127.0.0.1".to_string();
    host_settings.effective.host_settings = vec![lightkeeper::HostSetting::UseSudo];

    host_settings.effective.monitors.insert(
        docker::Images::get_metadata().module_spec.id.clone(),
        configuration::MonitorConfig {
            version: "0.0.1".to_string(),
            ..Default::default()
        }
    );

    host_settings.effective.monitors.insert(
        docker::ImageUpdates::get_metadata().module_spec.id.clone(),
        configuration::MonitorConfig {
            version: "0.0.1".to_string(),
            settings: BTreeMap::from([(String::from("refresh_interval"), String::from("0"))]),
            ..Default::default()
        }
    );

    host_settings.effective.connectors.insert(
        StubSsh2::get_metadata().module_spec.id.clone(),
        configuration::ConnectorConfig::default()
    );

    let mut http_jwt_metadata = StubHttp::get_metadata();
    http_jwt_metadata.module_spec = ModuleSpecification::connector("http-jwt", "0.0.1");
    host_settings.effective.connectors.insert(
        http_jwt_metadata.module_spec.id.clone(),
        configuration::ConnectorConfig::default()
    );

    let hosts_config = configuration::Hosts {
        hosts: BTreeMap::from([(TEST_HOST_ID.to_string(), host_settings)]),
        predefined_platforms: BTreeMap::from([(TEST_HOST_ID.to_string(), PlatformInfo::linux(Flavor::Debian, "12.0"))]),
        ..Default::default()
    };

    let module_factory = ModuleFactory::new_with(
        vec![
            (StubSsh2::get_metadata(), |_settings: &HashMap<String, String>| {
                let mut ssh = StubSsh2::default();
                ssh.add_response(r#"'sudo' 'curl' '-q' '-s' '--unix-socket' '/var/run/docker.sock' 'http://localhost/images/json'"#,
r#"[{
  "Id": "sha256:abc123",
  "Created": 1730000000,
  "RepoTags": ["outdated-service:latest"],
  "RepoDigests": ["outdated-service@sha256:localdigest"],
  "Size": 100000000
}]"#, 0);
                Box::new(ssh) as connection::Connector
            }),
            (http_jwt_metadata.clone(), |_settings: &HashMap<String, String>| {
                StubHttp::new(
                    "https://registry-1.docker.io/v2/library/outdated-service/manifests/latest",
                    "sha256:remotedigest",
                )
            }),
        ],
        vec![
            (docker::Images::get_metadata(), docker::Images::new_monitoring_module),
            (docker::ImageUpdates::get_metadata(), docker::ImageUpdates::new_monitoring_module),
        ],
        vec![]
    );

    let mut harness = MonitorTestHarness::new(hosts_config, module_factory);
    harness.refresh_monitors();
    harness.wait_for_completion();
    std::thread::sleep(std::time::Duration::from_millis(1000));

    let display_data = harness.host_manager.borrow().get_display_data();
    let host_display = display_data.hosts.get(TEST_HOST_ID).unwrap();

    let extension_data = host_display.host_state.monitor_data
        .get(&docker::ImageUpdates::get_metadata().module_spec.id)
        .expect("Extension monitor data should exist");
    let latest_datapoint = extension_data.values.back().unwrap();
    assert_eq!(latest_datapoint.multivalue[0].label, "outdated-service:latest");
    assert_eq!(latest_datapoint.multivalue[0].value, "Outdated");
    assert!(latest_datapoint.multivalue[0].criticality >= Criticality::Warning);
}

#[test]
fn test_image_updates_refresh_by_id_runs_extension() {
    StubHttp::clear_responses();
    let _connector = StubHttp::new(
        "https://registry-1.docker.io/v2/library/refresh-service/manifests/latest",
        "sha256:localdigest",
    );

    let mut host_settings = configuration::HostSettings::default();
    host_settings.address = "127.0.0.1".to_string();
    host_settings.effective.host_settings = vec![lightkeeper::HostSetting::UseSudo];

    host_settings.effective.monitors.insert(
        docker::Images::get_metadata().module_spec.id.clone(),
        configuration::MonitorConfig {
            version: "0.0.1".to_string(),
            ..Default::default()
        }
    );

    host_settings.effective.monitors.insert(
        docker::ImageUpdates::get_metadata().module_spec.id.clone(),
        configuration::MonitorConfig {
            version: "0.0.1".to_string(),
            settings: BTreeMap::from([(String::from("refresh_interval"), String::from("0"))]),
            ..Default::default()
        }
    );

    host_settings.effective.connectors.insert(
        StubSsh2::get_metadata().module_spec.id.clone(),
        configuration::ConnectorConfig::default()
    );

    let mut http_jwt_metadata = StubHttp::get_metadata();
    http_jwt_metadata.module_spec = ModuleSpecification::connector("http-jwt", "0.0.1");
    host_settings.effective.connectors.insert(
        http_jwt_metadata.module_spec.id.clone(),
        configuration::ConnectorConfig::default()
    );

    let hosts_config = configuration::Hosts {
        hosts: BTreeMap::from([(TEST_HOST_ID.to_string(), host_settings)]),
        predefined_platforms: BTreeMap::from([(TEST_HOST_ID.to_string(), PlatformInfo::linux(Flavor::Debian, "12.0"))]),
        ..Default::default()
    };

    let module_factory = ModuleFactory::new_with(
        vec![
            (StubSsh2::get_metadata(), |_settings: &HashMap<String, String>| {
                let mut ssh = StubSsh2::default();
                ssh.add_response(r#"'sudo' 'curl' '-q' '-s' '--unix-socket' '/var/run/docker.sock' 'http://localhost/images/json'"#,
r#"[{
  "Id": "sha256:abc123",
  "Created": 1700000000,
  "RepoTags": ["refresh-service:latest"],
  "RepoDigests": ["refresh-service@sha256:localdigest"],
  "Size": 100000000
}]"#, 0);
                Box::new(ssh) as connection::Connector
            }),
            (http_jwt_metadata.clone(), |_settings: &HashMap<String, String>| {
                StubHttp::new(
                    "https://registry-1.docker.io/v2/library/refresh-service/manifests/latest",
                    "sha256:localdigest",
                )
            }),
        ],
        vec![
            (docker::Images::get_metadata(), docker::Images::new_monitoring_module),
            (docker::ImageUpdates::get_metadata(), docker::ImageUpdates::new_monitoring_module),
        ],
        vec![]
    );

    let mut harness = MonitorTestHarness::new(hosts_config, module_factory);
    let parent_id = docker::Images::get_metadata().module_spec.id.clone();
    let extension_id = docker::ImageUpdates::get_metadata().module_spec.id.clone();
    let host_id = TEST_HOST_ID.to_string();

    let invocation_ids = harness.monitor_manager.refresh_monitors_by_id(&host_id, &parent_id);
    assert_eq!(invocation_ids.len(), 1);
    harness.wait_for_completion();
    std::thread::sleep(std::time::Duration::from_millis(1000));

    let display_data = harness.host_manager.borrow().get_display_data();
    let host_display = display_data.hosts.get(TEST_HOST_ID).unwrap();
    let parent_data = host_display.host_state.monitor_data.get(&parent_id).unwrap();
    let extension_data = host_display.host_state.monitor_data.get(&extension_id).unwrap();
    assert!(host_display.host_state.monitor_invocations.is_empty());
    assert_eq!(parent_data.values.back().unwrap().multivalue[0].label, "refresh-service:latest");
    assert_eq!(extension_data.values.back().unwrap().multivalue[0].value, "Up-to-date");

    let mut http = StubHttp::default();
    http.add_response(
        "https://registry-1.docker.io/v2/library/refresh-service/manifests/latest",
        "sha256:remotedigest",
        0,
    );
    let invocation_ids = harness.monitor_manager.refresh_monitors_by_id(&host_id, &extension_id);
    assert_eq!(invocation_ids.len(), 1);
    harness.wait_for_completion();
    std::thread::sleep(std::time::Duration::from_millis(1000));
    let display_data = harness.host_manager.borrow().get_display_data();
    let host_display = display_data.hosts.get(TEST_HOST_ID).unwrap();
    assert!(host_display.host_state.monitor_invocations.is_empty());
    assert_eq!(
        host_display.host_state.monitor_data.get(&extension_id).unwrap().values.back().unwrap().multivalue[0].value,
        "Outdated"
    );

    http.add_response(
        "https://registry-1.docker.io/v2/library/refresh-service/manifests/latest",
        "sha256:localdigest",
        0,
    );
    let allowed = BTreeSet::from([parent_id.clone(), extension_id.clone()]);
    let invocation_ids = harness.monitor_manager.refresh_monitors_filtered(TEST_HOST_ID, Some(&allowed));
    assert_eq!(invocation_ids.len(), 1);
    harness.wait_for_completion();
    std::thread::sleep(std::time::Duration::from_millis(1000));
    let display_data = harness.host_manager.borrow().get_display_data();
    let host_display = display_data.hosts.get(TEST_HOST_ID).unwrap();
    assert!(host_display.host_state.monitor_invocations.is_empty());
    assert_eq!(
        host_display.host_state.monitor_data.get(&parent_id).unwrap().values.back().unwrap().multivalue[0].label,
        "refresh-service:latest"
    );
    assert_eq!(
        host_display.host_state.monitor_data.get(&extension_id).unwrap().values.back().unwrap().multivalue[0].value,
        "Up-to-date"
    );

    http.add_response(
        "https://registry-1.docker.io/v2/library/refresh-service/manifests/latest",
        "sha256:remotedigest",
        0,
    );
    let allowed = BTreeSet::from([extension_id.clone()]);
    let invocation_ids = harness.monitor_manager.refresh_monitors_filtered(TEST_HOST_ID, Some(&allowed));
    assert_eq!(invocation_ids.len(), 1);
    harness.wait_for_completion();
    std::thread::sleep(std::time::Duration::from_millis(1000));
    let display_data = harness.host_manager.borrow().get_display_data();
    let host_display = display_data.hosts.get(TEST_HOST_ID).unwrap();
    assert!(host_display.host_state.monitor_invocations.is_empty());
    assert_eq!(
        host_display.host_state.monitor_data.get(&extension_id).unwrap().values.back().unwrap().multivalue[0].value,
        "Outdated"
    );
}

#[test]
fn test_image_updates_shared_digest_cache() {
    let settings = HashMap::from([(String::from("refresh_interval"), String::from("1800"))]);
    let host_a = docker::ImageUpdates::new(&settings);
    let host_b = docker::ImageUpdates::new(&settings);
    let host = Host::empty("testhost", &[]);
    let parent = image_points(&[
        ("shared-outdated-service:latest", "sha256:localdigest"),
        ("shared-current-service:latest", "sha256:samedigest"),
    ]);

    let messages = host_a.get_connector_messages(host.clone(), parent.clone()).unwrap();
    assert_eq!(messages.len(), 2);
    assert!(messages.iter().all(|message| !message.is_empty()));

    let first = host_a.process_responses(
        host.clone(),
        vec![
            ResponseMessage::new_success("sha256:remotedigest"),
            ResponseMessage::new_success("sha256:samedigest"),
        ],
        parent.clone(),
    ).unwrap();
    assert_eq!(first.multivalue[0].value, "Outdated");
    assert_eq!(first.multivalue[1].value, "Up-to-date");

    let messages = host_a.get_connector_messages(host.clone(), parent.clone()).unwrap();
    assert!(messages.iter().all(|message| message.is_empty()));

    let still_cached = host_a.process_responses(
        host.clone(),
        vec![ResponseMessage::empty(), ResponseMessage::empty()],
        parent.clone(),
    ).unwrap();
    assert_eq!(still_cached.multivalue[0].value, "Outdated");
    assert_eq!(still_cached.multivalue[1].value, "Up-to-date");

    let messages = host_b.get_connector_messages(host.clone(), parent.clone()).unwrap();
    assert!(messages.iter().all(|message| message.is_empty()));

    let shared = host_b.process_responses(
        host.clone(),
        vec![ResponseMessage::empty(), ResponseMessage::empty()],
        parent,
    ).unwrap();
    assert_eq!(shared.multivalue[0].value, "Outdated");
    assert_eq!(shared.multivalue[1].value, "Up-to-date");

    let pulled = image_points(&[
        ("shared-outdated-service:latest", "sha256:remotedigest"),
        ("shared-current-service:latest", "sha256:samedigest"),
    ]);
    let messages = host_a.get_connector_messages(host.clone(), pulled.clone()).unwrap();
    assert!(messages.iter().all(|message| message.is_empty()));

    let recomputed = host_a.process_responses(
        host,
        vec![ResponseMessage::empty(), ResponseMessage::empty()],
        pulled,
    ).unwrap();
    assert_eq!(recomputed.multivalue[0].value, "Up-to-date");
    assert_eq!(recomputed.multivalue[0].criticality, Criticality::Normal);
    assert_eq!(recomputed.multivalue[1].value, "Up-to-date");
}

fn image_points(images: &[(&str, &str)]) -> DataPoint {
    let mut root = DataPoint::new("images");
    for (repo_tag, digest) in images {
        let mut point = DataPoint::labeled_value(*repo_tag, "1 days old");
        point.description = String::from("Size: 1 MB");
        point.command_params = vec![
            String::from("sha256:id"),
            (*repo_tag).to_string(),
            (*digest).to_string(),
        ];
        root.multivalue.push(point);
    }
    root
}

