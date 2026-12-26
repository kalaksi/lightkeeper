/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */


use std::collections::HashMap;
use crate::module::connection::ResponseMessage;
use crate::{ Host, frontend };
use lightkeeper_module::monitoring_module;
use crate::module::*;
use crate::module::monitoring::*;

#[monitoring_module(
    name="oping",
    version="0.0.1",
    description="Measures latency to host with ICMP echo request (uses internal oping library). Does not work with flatpak.",
    access="read",
    include_for_mcp=true,
)]
pub struct Oping;

impl Module for Oping {
    fn new(_settings: &HashMap<String, String>) -> Self {
        Oping { }
    }
}

impl MonitoringModule for Oping {
    fn get_display_options(&self) -> frontend::DisplayOptions {
        frontend::DisplayOptions {
            display_style: frontend::DisplayStyle::Text,
            display_text: String::from("Ping"),
            category: String::from("network"),
            unit: String::from("ms"),
            ..Default::default()
        }
    }

    fn process_response(&self, host: Host, _responses: ResponseMessage, _result: DataPoint) -> Result<DataPoint, String> {
        #[cfg(not(feature = "oping"))]
        {
            let _ = host;
            return Err("Oping module is not available in this build.".to_string());
        }

        #[cfg(feature = "oping")]
        {
            use oping;
            use crate::error::LkError;
            use crate::enums::Criticality;

            let mut ping = oping::Ping::new();

            ping.set_timeout(5.0)
                .map_err(|e| e.to_string())?;

            ping.add_host(host.ip_address.to_string().as_str())
                .map_err(|e| e.to_string())?;

            let mut responses = ping.send()
                                    .map_err(|e| e.to_string())?;

            let response = responses.next().ok_or(LkError::unexpected())?;

            if response.latency_ms < 0.0 {
                Ok(DataPoint::value_with_level(String::from("-"), Criticality::Critical))
            }
            else {
                Ok(DataPoint::value_with_level(response.latency_ms.to_string(), Criticality::Normal))
            }
        }
    }
}