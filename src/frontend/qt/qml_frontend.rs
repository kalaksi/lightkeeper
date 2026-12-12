/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use std::env;
use std::rc::Rc;
use std::sync::Arc;
use std::{cell::Cell, cell::RefCell, sync::mpsc};
extern crate qmetaobject;
use qmetaobject::*;

use super::models::*;
use super::resources;
#[allow(unused_imports)]
use super::resources_qml;
use crate::frontend::hot_reload;
use crate::metrics::MetricsManager;
use crate::news::NewsManager;
use crate::{
    backend::{CommandBackend, ConfigBackend},
    configuration,
    frontend,
    module::Metadata,
    secrets_manager::SecretStore,
    CoreComponents,
    ExitReason,
};

pub struct QmlFrontend {
    config_dir: String,
    main_config: configuration::Configuration,
    hosts_config: configuration::Hosts,
    group_config: configuration::Groups,
    module_metadatas: Vec<Metadata>,
    update_receiver: Option<mpsc::Receiver<frontend::UIUpdate>>,
    update_sender_prototype: mpsc::Sender<frontend::UIUpdate>,
}

impl QmlFrontend {
    /// Parameters provide the initial data and configuration for the frontend.
    pub fn new(
        config_dir: &String,
        main_config: &configuration::Configuration,
        hosts_config: &configuration::Hosts,
        group_config: &configuration::Groups,
        module_metadatas: Vec<Metadata>,
    ) -> QmlFrontend {
        qmetaobject::log::init_qt_to_rust();
        resources::init_resources();

        let style = main_config.display_options.qtquick_style.as_str();
        if style.is_empty() {
            std::env::set_var("QT_STYLE_OVERRIDE", "Fusion");
        }
        else if std::env::var("QT_QUICK_CONTROLS_STYLE").is_err() && std::env::var("QT_STYLE_OVERRIDE").is_err() {
            std::env::set_var("QT_STYLE_OVERRIDE", style);
        }

        let (sender, receiver) = mpsc::channel::<frontend::UIUpdate>();

        QmlFrontend {
            main_config: main_config.clone(),
            config_dir: config_dir.clone(),
            hosts_config: hosts_config.clone(),
            group_config: group_config.clone(),
            module_metadatas: module_metadatas,
            update_receiver: Some(receiver),
            update_sender_prototype: sender,
        }
    }

    /// Takes ownership of most components (excl. HostDataManager).
    pub fn start(
        &mut self,
        command_backend: Box<dyn CommandBackend>,
        config_backend: Box<dyn ConfigBackend>,
        core: Rc<RefCell<CoreComponents>>,
        secret_store: Arc<dyn SecretStore>,
        metrics_manager: MetricsManager,
        news_manager: Option<NewsManager>,
        skip_connection_processing: bool,
        skip_core_auto_connect: bool,
    ) -> ExitReason {
        qml_register_type::<PropertyTableModel>(cstr::cstr!("Lightkeeper"), 1, 0, cstr::cstr!("PropertyTableModel"));
        qml_register_type::<HostTableModel>(cstr::cstr!("Lightkeeper"), 1, 0, cstr::cstr!("HostTableModel"));

        let display_data = core.borrow().host_manager.borrow().get_display_data();
        let file_chooser = FileChooserModel::new();
        let restart_local = Rc::new(Cell::new(false));
        let lk_backend = LkBackend::new(
            self.update_sender_prototype.clone(),
            self.update_receiver.take().unwrap(),
            core,
            secret_store,
            HostDataManagerModel::new(display_data, self.main_config.clone(), self.hosts_config.clone()),
            CommandHandlerModel::new(command_backend, self.main_config.clone()),
            MetricsManagerModel::new(
                Box::new(metrics_manager),
                self.hosts_config.clone(),
                self.main_config.display_options.clone(),
            ),
            NewsManagerModel::new(news_manager),
            ConfigManagerModel::new(
                self.config_dir.clone(),
                self.main_config.clone(),
                self.hosts_config.clone(),
                self.group_config.clone(),
                self.module_metadatas.clone(),
                config_backend,
            ),
            skip_connection_processing,
            skip_core_auto_connect,
            restart_local.clone(),
        );

        let is_flatpak = env::var("FLATPAK_ID").is_ok();
        let sandboxed_updated = lk_backend.config.borrow_mut().setSandboxed(is_flatpak);
        let mut engine = QmlEngine::new();

        if sandboxed_updated {
            // Currently needs a restart so configuration is updated everywhere. Should happen only on first start.
            return ExitReason::Restart;
        }
        else {
            add_qml_import_paths(&mut engine, is_flatpak);

            qml_register_singleton_instance(cstr::cstr!("Lightkeeper"), 1, 0, cstr::cstr!("LK"), lk_backend);
            qml_register_singleton_instance(cstr::cstr!("Lightkeeper"), 1, 0, cstr::cstr!("DesktopPortal"), file_chooser);

            let qt_theme = ThemeModel::new(self.main_config.display_options.clone());
            qml_register_singleton_instance(cstr::cstr!("Lightkeeper"), 1, 0, cstr::cstr!("Theme"), qt_theme);

            self.load_qml(&mut engine);

            let arc_engine = std::sync::Arc::new(engine);
            hot_reload::watch(std::path::PathBuf::from("./src/frontend/qt/qml"), arc_engine.clone());
            arc_engine.exec();
        }

        if restart_local.get() {
            ExitReason::RestartLocal
        }
        else {
            ExitReason::Quit
        }
    }

    pub fn new_update_sender(&self) -> mpsc::Sender<frontend::UIUpdate> {
        self.update_sender_prototype.clone()
    }

    // In development, using file paths helps avoid recompilation when only QML changes.
    #[cfg(debug_assertions)]
    fn load_qml(&self, engine: &mut QmlEngine) {
        engine.load_file(QString::from("src/frontend/qt/qml/Main.qml"));
    }

    #[cfg(not(debug_assertions))]
    fn load_qml(&self, engine: &mut QmlEngine) {
        resources_qml::init_resources();
        engine.load_url(QUrl::from(QString::from("qrc:/qml/Main.qml")));
    }
}

fn add_qml_import_paths(engine: &mut QmlEngine, is_flatpak: bool) {
    if is_flatpak {
        engine.add_import_path(QString::from("/app/qmltermwidget/usr/lib/qml"));
        engine.add_import_path(QString::from("/app/ChartJs2QML"));
        engine.add_import_path(QString::from("/app/qml-lighthouse-components"));
    }
    else {
        // System-installed paths (set at compile time for packaged builds).
        if let Some(path) = option_env!("LIGHTKEEPER_QML_LIB_DIR") {
            engine.add_import_path(QString::from(path));
        }
        if let Some(path) = option_env!("LIGHTKEEPER_QML_DATA_DIR") {
            engine.add_import_path(QString::from(path));
        }

        engine.add_import_path(QString::from("./third_party/qmltermwidget"));
        engine.add_import_path(QString::from("./third_party/ChartJs2QML"));
        engine.add_import_path(QString::from("./third_party/qml-lighthouse-components"));
        engine.add_import_path(QString::from("./src/frontend/qt/qml_types"));
    }
}
