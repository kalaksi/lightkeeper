/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

/// Parsed container image reference for registry API lookups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageReference {
    DockerHub {
        namespace: String,
        image: String,
        tag: String,
    },
    RegistryV2 {
        host: String,
        repository: String,
        tag: String,
    },
}

impl ImageReference {
    /// Parses a Docker-style `name[:tag]` or `name@digest` reference.
    /// Follows Docker's rules for registry hosts (`localhost`, `.`, or `:`) and Hub `library/` defaults.
    pub fn parse(repo_tag: &str) -> Option<Self> {
        if repo_tag.is_empty() {
            return None;
        }

        let name = repo_tag.split_once('@').map(|(name, _)| name).unwrap_or(repo_tag);
        let (name, tag) = match name.rsplit_once(':') {
            Some((name, tag)) if !tag.is_empty() && !tag.contains('/') => (name, tag),
            _ => (name, ""),
        };

        if name.is_empty() {
            return None;
        }

        let (first, rest) = match name.split_once('/') {
            Some((first, rest)) => (first, Some(rest)),
            None => (name, None),
        };

        if is_registry_host(first) {
            if is_docker_hub_host(first) {
                return docker_hub_reference(rest.unwrap_or(""), tag);
            }

            let repository = rest.filter(|value| !value.is_empty())?;
            Some(Self::RegistryV2 {
                host: first.to_string(),
                repository: repository.to_string(),
                tag: tag.to_string(),
            })
        }
        else {
            docker_hub_reference(name, tag)
        }
    }

    pub fn remote_tag_urls(&self, page_size: u64, page_count: u64) -> Vec<String> {
        match self {
            Self::DockerHub { namespace, image, .. } => {
                (1..=page_count).map(|page| {
                    format!(
                        "https://registry.hub.docker.com/v2/namespaces/{}/repositories/{}/tags?page_size={}&page={}",
                        namespace, image, page_size, page
                    )
                }).collect()
            },
            Self::RegistryV2 { host, repository, .. } => {
                vec![format!("https://{}/v2/{}/tags/list?n={}", host, repository, page_size)]
            },
        }
    }
}

fn docker_hub_reference(path: &str, tag: &str) -> Option<ImageReference> {
    let path = path.trim_start_matches('/');
    if path.is_empty() {
        return None;
    }

    let (namespace, image) = match path.split_once('/') {
        Some((namespace, image)) if !namespace.is_empty() && !image.is_empty() => (namespace, image),
        _ => ("library", path),
    };

    Some(ImageReference::DockerHub {
        namespace: namespace.to_string(),
        image: image.to_string(),
        tag: tag.to_string(),
    })
}

fn is_registry_host(host: &str) -> bool {
    host == "localhost" || host.contains('.') || host.contains(':')
}

fn is_docker_hub_host(host: &str) -> bool {
    matches!(
        host,
        "docker.io" | "index.docker.io" | "registry-1.docker.io" | "registry.hub.docker.com"
    )
}
