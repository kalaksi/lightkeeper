/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::collections::HashMap;
use ureq;
use serde::Deserialize;
use serde_json;

use std::sync::{Arc, Condvar, LazyLock, Mutex};
use lightkeeper_module::connection_module;
use crate::error::LkError;
use crate::module::*;
use crate::module::connection::*;
use crate::utils::string_validation::is_alphanumeric_with;

// Practically only used by docker/podman image modules (registry API, digest header, token scope).
// Rewrite before adopting for unrelated JWT/HTTP callers.
#[connection_module(
    name="http-jwt",
    version="0.0.1",
    description="Sends a HTTP request and handles JWT authentication. Currently supports only anonymous authentication.",
)]
pub struct HttpJwt {
    agent: ureq::Agent,
}

type SharedResult = Arc<(Mutex<Option<Result<ResponseMessage, LkError>>>, Condvar)>;

// Shared across hosts so identical concurrent requests and token fetches only hit the remote once.
static IN_FLIGHT_REQUESTS: LazyLock<Mutex<HashMap<String, SharedResult>>> = LazyLock::new(Default::default);
static JWT_TOKENS: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);

impl Module for HttpJwt {
    fn new(_settings: &HashMap<String, String>) -> Self {
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .new_agent();
        HttpJwt {
            agent,
        }
    }
}

impl ConnectionModule for HttpJwt {
    fn send_message(&self, message: &str) -> Result<ResponseMessage, LkError> {
        if message.is_empty() {
            return Ok(ResponseMessage::empty());
        }

        let (method, url, headers, data) = Self::parse_message(message);
        if method == "POST" {
            return self.send_request(method, url, &headers, data);
        }

        let (shared, is_owner) = {
            let mut in_flight = IN_FLIGHT_REQUESTS.lock().map_err(|_| LkError::other("Failed to lock in-flight requests."))?;
            match in_flight.get(message) {
                Some(shared) => (shared.clone(), false),
                None => {
                    let shared = SharedResult::default();
                    in_flight.insert(message.to_string(), shared.clone());
                    (shared, true)
                }
            }
        };

        let (slot, condvar) = &*shared;
        if is_owner {
            let result = self.send_request(method, url, &headers, data);
            if let Ok(mut slot) = slot.lock() {
                *slot = Some(result.clone());
            }
            if let Ok(mut in_flight) = IN_FLIGHT_REQUESTS.lock() {
                in_flight.remove(message);
            }
            condvar.notify_all();
            return result;
        }

        let slot = slot.lock().map_err(|_| LkError::other("Failed to lock shared request."))?;
        let slot = condvar.wait_while(slot, |result| result.is_none())
            .map_err(|_| LkError::other("Failed to wait for shared request."))?;
        slot.clone().unwrap()
    }
}

impl HttpJwt {
    fn send_request(&self, method: &str, url: &str, headers: &[(&str, &str)], data: &str) -> Result<ResponseMessage, LkError> {
        // Registry tokens are repository-scoped; key by host + repo when the URL is a registry v2 path.
        let cache_key = Self::token_cache_key(url);

        for _ in 0..2 {
            let token = JWT_TOKENS.lock().map_err(|_| LkError::other("Failed to lock JWT tokens."))?
                                  .get(&cache_key).cloned();

            let response = match method {
                "HEAD" => {
                    let mut request = self.agent.head(url);
                    for (key, value) in headers.iter() {
                        request = request.header(*key, *value);
                    }
                    if let Some(token) = token {
                        request = request.header("Authorization", &format!("Bearer {}", token));
                    }
                    request.call()?
                },
                "POST" => {
                    let mut request = self.agent.post(url);
                    for (key, value) in headers.iter() {
                        request = request.header(*key, *value);
                    }
                    if let Some(token) = token {
                        request = request.header("Authorization", &format!("Bearer {}", token));
                    }
                    request.send(data)?
                },
                _ => {
                    let mut request = self.agent.get(url);
                    for (key, value) in headers.iter() {
                        request = request.header(*key, *value);
                    }
                    if let Some(token) = token {
                        request = request.header("Authorization", &format!("Bearer {}", token));
                    }
                    request.call()?
                },
            };

            let mut response = response;
            let status = response.status().as_u16();
            if (200..300).contains(&status) {
                if method == "HEAD" {
                    let digest = response.headers()
                        .get("Docker-Content-Digest")
                        .and_then(|value| value.to_str().ok())
                        .unwrap_or_default()
                        .to_string();
                    let _ = response.body_mut().read_to_string();
                    return Ok(ResponseMessage::new_success(digest));
                }

                let response_string = response.body_mut().read_to_string()?;
                return Ok(ResponseMessage::new_success(response_string));
            }

            let has_bearer_challenge = response.headers().get("WWW-Authenticate")
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| value.to_lowercase().starts_with("bearer "));
            // Some registries answer insufficient scope with 403 + challenge instead of 401.
            if status != 401 && !(status == 403 && has_bearer_challenge) {
                // Keep the response available to callers (e.g. rate limits / missing tags).
                let response_string = response.body_mut().read_to_string().unwrap_or_default();
                return Ok(ResponseMessage::new(response_string, status as i32));
            }

            let auth_url = Self::parse_challenge_header(&response)?;
            let _ = response.body_mut().read_to_string();

            let mut auth_response = self.agent.get(&auth_url).call()
                .map_err(|_| LkError::other("JWT authentication failed."))?;

            let auth_response_string = auth_response.body_mut().read_to_string()?;
            let jwt_response: JwtResponse = serde_json::from_str(&auth_response_string)
                .map_err(|_| LkError::other("JWT authentication response is invalid."))?;

            log::debug!("JWT authentication successful for {}", cache_key);

            let mut jwt_tokens = JWT_TOKENS.lock().map_err(|_| LkError::other("Failed to lock JWT tokens."))?;

            // Make sure the token cache doesn't grow indefinitely.
            if jwt_tokens.len() > 200 {
                jwt_tokens.clear();
            }

            jwt_tokens.insert(cache_key.clone(), jwt_response.token);
        }

        Err(LkError::other("JWT authentication failed."))
    }

    /// `host/repo` for registry API URLs, otherwise just the host.
    fn token_cache_key(url: &str) -> String {
        let host = url.split('/').nth(2).unwrap_or_default();
        let Some((_, after_v2)) = url.split_once("/v2/")
        else {
            return host.to_string();
        };
        let repo = after_v2
            .split_once("/manifests/")
            .or_else(|| after_v2.split_once("/blobs/"))
            .or_else(|| after_v2.split_once("/tags/"))
            .map(|(repository, _)| repository);
        match repo {
            Some(repository) if !repository.is_empty() => format!("{}/{}", host, repository),
            _ => host.to_string(),
        }
    }

    fn parse_message(message: &str) -> (&str, &str, Vec<(&str, &str)>, &str) {
        let Some((first_line, mut remaining)) = message.split_once('\n') else {
            let (method, url) = parse_method_and_url(message);
            return (method, url, Vec::new(), "");
        };

        let (method, url) = parse_method_and_url(first_line);
        let mut headers = Vec::new();
        while !remaining.is_empty() {
            let (line, after) = match remaining.split_once('\n') {
                Some((line, after)) => (line, after),
                None => (remaining, ""),
            };

            if line.is_empty() {
                return (method, url, headers, after);
            }

            if let Some((key, value)) = parse_request_header(line) {
                headers.push((key, value));
                remaining = after;
                continue;
            }

            // Backward compatible: first non-header line is POST body.
            return (method, url, headers, remaining);
        }

        (method, url, headers, "")
    }

    fn parse_challenge_header(response: &ureq::http::Response<ureq::Body>) -> Result<String, LkError> {
        let mut realm = None;
        let mut params = Vec::new();

        let challenge_header = response.headers().get("WWW-Authenticate")
            .and_then(|value| value.to_str().ok());

        if let Some(challenge_header) = challenge_header {
            let (bearer, challenge_parts) = challenge_header.split_once(" ").unwrap_or_default();

            if bearer.to_lowercase() != "bearer" {
                return Err(LkError::other("JWT authentication challenge header is missing."));
            }

            for part in challenge_parts.split(",") {
                if let Some((key, value)) = part.split_once("=") {
                    let key = key.trim();
                    let value = value.trim_matches('"');

                    match key {
                        "realm" | "service" | "scope" => {
                            if !is_alphanumeric_with(value, ".:/_-") {
                                return Err(LkError::other(
                                    "JWT authentication challenge header contains invalid key or value.",
                                ));
                            }
                            if key == "realm" {
                                realm = Some(value);
                            }
                            else {
                                params.push((key, value));
                            }
                        },
                        // RFC 6750 optional attributes; not used when building the token URL.
                        "error" => log::debug!("JWT authentication challenge error: {}", value),
                        "error_description" | "error_uri" => (),
                        _ => log::warn!("Unknown JWT authentication challenge key: {}", key),
                    }
                }
            }
        }

        if realm.is_none() {
            return Err(LkError::other("JWT authentication challenge header is missing."));
        }

        let mut url = realm.unwrap().to_string();
        if !url.starts_with("https://") {
            return Err(LkError::other("JWT authentication realm must use HTTPS."));
        }
    
        if !params.is_empty() {
            url.push_str("?");
            url.push_str(&params.iter().map(|(key, value)| format!("{}={}", key, value)).collect::<Vec<_>>().join("&"));
        }

        Ok(url)
    }
}


fn parse_method_and_url(first_line: &str) -> (&str, &str) {
    if let Some(url) = first_line.strip_prefix("HEAD ") {
        ("HEAD", url)
    }
    else if let Some(url) = first_line.strip_prefix("POST ") {
        ("POST", url)
    }
    else if let Some(url) = first_line.strip_prefix("GET ") {
        ("GET", url)
    }
    else {
        ("GET", first_line)
    }
}

fn parse_request_header(line: &str) -> Option<(&str, &str)> {
    let (key, value) = line.split_once(':')?;
    let key = key.trim();
    let value = value.trim();
    if key.is_empty() || value.is_empty() {
        return None;
    }
    if !key.chars().all(|character| character.is_ascii_alphanumeric() || character == '-') {
        return None;
    }
    Some((key, value))
}

#[derive(Deserialize)]
struct JwtResponse {
    token: String,
}
