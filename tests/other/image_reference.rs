/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use lightkeeper::utils::ImageReference;


#[test]
fn parses_docker_hub_short_and_user_names() {
    assert_eq!(
        ImageReference::parse("nginx:latest"),
        Some(ImageReference::DockerHub {
            namespace: String::from("library"),
            image: String::from("nginx"),
            tag: String::from("latest"),
        })
    );
    assert_eq!(
        ImageReference::parse("user/my.app:1.2"),
        Some(ImageReference::DockerHub {
            namespace: String::from("user"),
            image: String::from("my.app"),
            tag: String::from("1.2"),
        })
    );
}

#[test]
fn parses_docker_hub_aliases() {
    assert_eq!(
        ImageReference::parse("docker.io/library/nginx:latest"),
        Some(ImageReference::DockerHub {
            namespace: String::from("library"),
            image: String::from("nginx"),
            tag: String::from("latest"),
        })
    );
    assert_eq!(
        ImageReference::parse("docker.io/nginx"),
        Some(ImageReference::DockerHub {
            namespace: String::from("library"),
            image: String::from("nginx"),
            tag: String::from(""),
        })
    );
}

#[test]
fn parses_registry_with_port() {
    assert_eq!(
        ImageReference::parse("registry:5000/org/app:tag"),
        Some(ImageReference::RegistryV2 {
            host: String::from("registry:5000"),
            repository: String::from("org/app"),
            tag: String::from("tag"),
        })
    );
}

#[test]
fn parses_generic_registry_hosts() {
    assert_eq!(
        ImageReference::parse("ghcr.io/org/app:latest"),
        Some(ImageReference::RegistryV2 {
            host: String::from("ghcr.io"),
            repository: String::from("org/app"),
            tag: String::from("latest"),
        })
    );
    assert_eq!(
        ImageReference::parse("quay.io/org/app"),
        Some(ImageReference::RegistryV2 {
            host: String::from("quay.io"),
            repository: String::from("org/app"),
            tag: String::from(""),
        })
    );
}

#[test]
fn builds_remote_tag_urls() {
    let hub = ImageReference::parse("nginx:latest").unwrap();
    assert_eq!(
        hub.remote_tag_urls(100, 1),
        vec![String::from(
            "https://registry.hub.docker.com/v2/namespaces/library/repositories/nginx/tags?page_size=100&page=1"
        )]
    );

    let registry = ImageReference::parse("registry:5000/org/app:tag").unwrap();
    assert_eq!(
        registry.remote_tag_urls(100, 1),
        vec![String::from("https://registry:5000/v2/org/app/tags/list?n=100")]
    );

    let ghcr = ImageReference::parse("ghcr.io/org/app:latest").unwrap();
    assert_eq!(
        ghcr.remote_tag_urls(100, 1),
        vec![String::from("https://ghcr.io/v2/org/app/tags/list?n=100")]
    );
}

#[test]
fn builds_manifest_requests() {
    let hub = ImageReference::parse("nginx:latest").unwrap();
    let request = hub.manifest_request().unwrap();
    assert!(request.starts_with(
        "HEAD https://registry-1.docker.io/v2/library/nginx/manifests/latest\nAccept: "
    ));

    let ghcr = ImageReference::parse("ghcr.io/org/app:latest").unwrap();
    let request = ghcr.manifest_request().unwrap();
    assert!(request.starts_with("HEAD https://ghcr.io/v2/org/app/manifests/latest\nAccept: "));

    let untagged = ImageReference::parse("nginx").unwrap();
    assert_eq!(untagged.manifest_request(), None);
}
