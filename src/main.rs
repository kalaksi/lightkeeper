/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

#![allow(clippy::redundant_field_names)]
#![allow(clippy::needless_return)]
#![forbid(unsafe_code)]

use clap::Parser;
use lightkeeper::*;

#[derive(Parser, Clone)]
pub struct Args {
    #[clap(short, long, default_value = "")]
    pub config_dir: String,
    #[clap(long)]
    pub monitoring_module_info: bool,
    #[clap(long)]
    pub command_module_info: bool,
    #[clap(long)]
    pub connector_module_info: bool,
}

fn main() {
    // Only english is currently supported.
    std::env::set_var("LANGUAGE", "en_US");
    utils::restrict_file_creation_umask();

    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let args = Args::parse();
    if !args.config_dir.is_empty() {
        file_handler::set_config_dir_override(std::path::PathBuf::from(&args.config_dir));
    }

    if args.monitoring_module_info {
        let module_factory = ModuleFactory::new();
        print!("{}", module_factory.get_monitoring_module_info());
        return;
    }
    if args.command_module_info {
        let module_factory = ModuleFactory::new();
        print!("{}", module_factory.get_command_module_info());
        return;
    }
    if args.connector_module_info {
        let module_factory = ModuleFactory::new();
        print!("{}", module_factory.get_connector_module_info());
        return;
    }

    if let Err(error) = utils::disable_process_dumping() {
        log::warn!("Failed to disable process dumping: {}", error);
    }

    let mut skip_core_auto_connect = false;
    loop {
        log::info!("Lightkeeper starting...");

        let (main_config, hosts_config, group_config) = match Configuration::read(&args.config_dir) {
            Ok(configuration) => configuration,
            Err(error) => {
                log::error!("Error while reading configuration files: {}", error);
                break;
            }
        };

        let exit_reason = lightkeeper::run(
            &args.config_dir,
            &main_config,
            &hosts_config,
            &group_config,
            skip_core_auto_connect,
            false,
        );

        match exit_reason {
            Err (error) => {
                log::error!("Failed to start: {}", error);
                break;
            },
            Ok(ExitReason::Quit) => {
                break
            },
            Ok(ExitReason::Restart) => {
                continue
            },
            Ok(ExitReason::RestartLocal) => {
                skip_core_auto_connect = true;
                continue
            },
        };
    }
}
