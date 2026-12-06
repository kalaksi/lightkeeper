/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

/// Accept header for Registry API v2 / OCI manifest requests.
pub const MANIFEST_ACCEPT: &str = concat!(
    "application/vnd.oci.image.index.v1+json,",
    "application/vnd.docker.distribution.manifest.list.v2+json,",
    "application/vnd.oci.image.manifest.v1+json,",
    "application/vnd.docker.distribution.manifest.v2+json"
);

/// Parsed container image reference for registry API lookups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageReference {
    DockerHub { namespace: String, image: String, tag: String },
    RegistryV2 { host: String, repository: String, tag: String },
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

    pub fn tag(&self) -> &str {
        match self {
            Self::DockerHub { tag, .. } | Self::RegistryV2 { tag, .. } => tag,
        }
    }

    pub fn remote_tag_urls(&self, page_size: u64, page_count: u64) -> Vec<String> {
        match self {
            Self::DockerHub { namespace, image, .. } => (1..=page_count)
                .map(|page| {
                    format!(
                        "https://registry.hub.docker.com/v2/namespaces/{}/repositories/{}/tags?page_size={}&page={}",
                        namespace, image, page_size, page
                    )
                })
                .collect(),
            Self::RegistryV2 { host, repository, .. } => {
                vec![format!("https://{}/v2/{}/tags/list?n={}", host, repository, page_size)]
            }
        }
    }

    /// Connector message for HEAD of the current tag manifest (method + URL + Accept).
    /// http-jwt returns the `Docker-Content-Digest` header value as the response body.
    pub fn manifest_request(&self) -> Option<String> {
        if self.tag().is_empty() {
            return None;
        }

        let url = match self {
            Self::DockerHub { namespace, image, tag } => {
                format!("https://registry-1.docker.io/v2/{}/{}/manifests/{}", namespace, image, tag)
            }
            Self::RegistryV2 { host, repository, tag } => {
                format!("https://{}/v2/{}/manifests/{}", host, repository, tag)
            }
        };

        Some(format!("HEAD {}\nAccept: {}", url, MANIFEST_ACCEPT))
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
