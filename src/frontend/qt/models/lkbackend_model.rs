/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

extern crate qmetaobject;
use std::{cell::Cell, cell::RefCell, path::PathBuf, rc::Rc, sync::mpsc, sync::Arc, sync::Mutex, thread};

use qmetaobject::*;

use crate::{
    backend::{
        accept_remote_core_host_key, install_remote_core, probe_remote_core_host, ConfigBackend, CoreConnectionState,
        HostKeyChallenge, RemoteCommandBackend, RemoteConfigBackend, RemoteCoreClient, RemoteCoreHostProbe,
        RemoteSecretStore, SshAuthError,
    },
    configuration::{self, Configuration},
    file_handler,
    frontend::{DisplayData, HostDisplayData, UIUpdate},
    module::command::CommandResult,
    metrics,
    notification_service::NotificationService,
    remote_core::protocol::PROTOCOL_VERSION,
    secrets_manager::{self, SecretStore},
    CoreComponents,
};

use super::{
    CommandHandlerModel,
    ConfigManagerModel,
    HostDataManagerModel,
    MetricsManagerModel,
    NewsManagerModel,
};


// This should probably be renamed to something like RequestHandlerModel.
#[allow(non_snake_case)]
#[derive(QObject, Default)]
pub struct LkBackend {
    base: qt_base_class!(trait QObject),

    pub command: qt_property!(RefCell<CommandHandlerModel>; CONST),
    pub hosts: qt_property!(RefCell<HostDataManagerModel>; CONST),
    pub config: qt_property!(RefCell<ConfigManagerModel>; CONST),
    pub metrics: qt_property!(RefCell<MetricsManagerModel>; CONST),
    pub news: qt_property!(RefCell<NewsManagerModel>; CONST),
    /// Current outbound delivery failures, one "destination: message" line per destination.
    notificationDeliveryFailures: qt_property!(QString; NOTIFY notificationDeliveryFailuresChanged),
    /// False when this desktop cannot change core config (another GUI holds write access).
    coreWritable: qt_property!(bool; READ coreWritable NOTIFY coreConnectionChanged),

    //
    // Slots
    //

    receiveUpdates: qt_method!(fn(&self)),
    reload: qt_method!(fn(&mut self)),
    applyNewsConfig: qt_method!(fn(&mut self)),
    acknowledgeMonitorEntry: qt_method!(fn(&mut self, host_id: QString, monitor_id: QString, entry_id: QString, acknowledged: bool) -> bool),
    stop: qt_method!(fn(&mut self)),

    probeCore: qt_method!(fn(&mut self) -> QString),
    probeCoreHost: qt_method!(fn(&mut self) -> QString),
    getCoreHostProbe: qt_method!(fn(&self) -> QVariantMap),
    clearCoreHostProbe: qt_method!(fn(&mut self)),
    installCore: qt_method!(fn(&mut self) -> QString),
    connectCore: qt_method!(fn(&mut self) -> QString),
    cancelConnectCore: qt_method!(fn(&mut self)),
    dismissCoreConnection: qt_method!(fn(&mut self)),
    clearFailedCoreConnection: qt_method!(fn(&mut self)),
    disconnectCore: qt_method!(fn(&mut self)),
    getCoreConnectionState: qt_method!(fn(&self) -> QString),
    getCoreConnectionError: qt_method!(fn(&self) -> QString),
    isCoreOutdated: qt_method!(fn(&self) -> bool),
    isGuiOutdated: qt_method!(fn(&self) -> bool),
    isUsingRemoteCore: qt_method!(fn(&self) -> bool),
    isCoreAutoConnectSkipped: qt_method!(fn(&self) -> bool),
    getCoreHostKeyChallenge: qt_method!(fn(&self) -> QVariantMap),
    clearCoreHostKeyChallenge: qt_method!(fn(&mut self)),
    verifyCoreHostKey: qt_method!(fn(&mut self, key_id: QString) -> QString),
    getSecretStoreStatus: qt_method!(fn(&self) -> QString),
    unlockSecretStore: qt_method!(fn(&mut self, passphrase: QString)),
    setSecretStorePassphrase: qt_method!(fn(&mut self, current_passphrase: QString, new_passphrase: QString)),
    /// Missing default modules for a group, or empty when the config session is not writable yet.
    getConfigHelperModules: qt_method!(fn(&self, group_name: QString) -> QStringList),
    testNotification: qt_method!(fn(&mut self)),

    //
    // Signals
    //

    reloaded: qt_signal!(error: QString, reset_hosts: QStringList),
    // Somewhere, a panic has occurred and app needs to be reloaded.
    crashed: qt_signal!(),
    coreConnectionChanged: qt_signal!(),
    /// Dialog Check / Install / host-key trust finished. `operation` is probeHost, probe, install, or verifyHostKey.
    coreDialogOpFinished: qt_signal!(operation: QString, error: QString),
    /// Result of unlocking or setting the remote core's secret store passphrase.
    secretStoreActionFinished: qt_signal!(error: QString, message: QString),
    // App should quit so it can be restarted in local mode.
    restartRequested: qt_signal!(),
    /// Seconds left on core-owned refresh timers. 0 means the trigger is due (or inactive).
    /// Whether a timer is configured off comes from the refresh-interval preference, not this signal.
    timersChanged: qt_signal!(hosts_secs_left: u64, certs_secs_left: u64),
    /// Config helper should re-pull `getConfigHelperModules` (session ready or groups changed).
    configHelperChanged: qt_signal!(),
    /// Tray notification from NotificationService (local or remote core).
    notificationReceived: qt_signal!(title: QString, body: QString),
    notificationDeliveryFailuresChanged: qt_signal!(),

    //
    // Private properties
    //

    update_sender_prototype: Option<mpsc::Sender<UIUpdate>>,
    update_receiver: Option<mpsc::Receiver<UIUpdate>>,
    update_receiver_thread: Option<thread::JoinHandle<()>>,

    /// Local-mode managers. Shared with LocalCommandBackend; unused while using remote core.
    core: Option<Rc<RefCell<CoreComponents>>>,
    secret_store: Option<Arc<dyn SecretStore>>,
    /// Local-mode notification delivery. Stopped while using remote core (core owns its own service).
    notifications: Option<Arc<Mutex<NotificationService>>>,
    /// Last config applied to local managers (for soft reload), like CoreRuntime::applied_config.
    applied_config: (Configuration, configuration::Hosts),
    skip_connection_processing: bool,
    skip_core_auto_connect: bool,
    /// After auto-connect was started or skipped, local ConfigHelper may run once back on local config.
    auto_connect_handled: bool,
    /// Shared with QmlFrontend, which restarts the app in local mode when set.
    restart_local: Rc<Cell<bool>>,
    remote_client: Option<Arc<RemoteCoreClient>>,
    using_remote: bool,
    last_remote_core_host_probe: Option<RemoteCoreHostProbe>,
    last_host_key_challenge: Option<HostKeyChallenge>,
    /// Core is behind this desktop (hard mismatch or soft older negotiated protocol).
    core_outdated: bool,
    /// Remote core protocol major is newer than this desktop.
    gui_outdated: bool,
}

#[allow(non_snake_case)]
impl LkBackend {
    pub fn new(
        update_sender_prototype: mpsc::Sender<UIUpdate>,
        update_receiver: mpsc::Receiver<UIUpdate>,
        core: Rc<RefCell<CoreComponents>>,
        secret_store: Arc<dyn SecretStore>,
        host_data_model: HostDataManagerModel,
        command_model: CommandHandlerModel,
        metrics_model: MetricsManagerModel,
        news_model: NewsManagerModel,
        config_model: ConfigManagerModel,
        skip_connection_processing: bool,
        skip_core_auto_connect: bool,
        restart_local: Rc<Cell<bool>>,
    ) -> LkBackend {
        let applied_config = (config_model.main_config_ref().clone(), config_model.hosts_config().clone());
        let notifications = Arc::new(Mutex::new(NotificationService::new(update_sender_prototype.clone())));
        LkBackend {
            hosts: RefCell::new(host_data_model),
            command: RefCell::new(command_model),
            config: RefCell::new(config_model),
            metrics: RefCell::new(metrics_model),
            news: RefCell::new(news_model),
            update_sender_prototype: Some(update_sender_prototype),
            update_receiver: Some(update_receiver),
            update_receiver_thread: None,
            core: Some(core),
            secret_store: Some(secret_store),
            notifications: Some(notifications),
            applied_config,
            skip_connection_processing,
            skip_core_auto_connect,
            auto_connect_handled: skip_core_auto_connect,
            restart_local,
            ..Default::default()
        }
    }

    fn receiveUpdates(&mut self) {
        // Shouldn't (and can't) be run more than once.
        let update_receiver = if let Some(receiver) = self.update_receiver.take() {
            receiver
        } else {
            return;
        };

        let self_ptr = QPointer::from(&*self);
        let process_host_update = qmetaobject::queued_callback(move |new_data: HostDisplayData| {
            if let Some(self_pinned) = self_ptr.as_pinned() {
                self_pinned.borrow().metrics.borrow_mut().ingest_host_update(&new_data);
                let command_refresh = if !self_pinned.borrow().using_remote {
                    new_data.new_command_result.clone().and_then(|(invocation_id, result)| {
                        (invocation_id != 0 && result.progress >= 100)
                            .then_some((invocation_id, new_data.host_state.host.name.clone(), result))
                    })
                }
                else {
                    None
                };
                if !self_pinned.borrow().using_remote {
                    if let Some(notifications) = &self_pinned.borrow().notifications {
                        notifications.lock().unwrap().ingest_host_update(&new_data);
                    }
                }
                self_pinned.borrow().hosts.borrow_mut().process_update(new_data);
                if let Some((invocation_id, host_id, result)) = command_refresh {
                    if let Some(core) = &self_pinned.borrow().core {
                        core.borrow_mut().refresh_monitors_after_command(invocation_id, &host_id, &result);
                    }
                }
            }
        });

        let self_ptr = QPointer::from(&*self);
        let process_notification = qmetaobject::queued_callback(move |(title, body): (String, String)| {
            if let Some(self_pinned) = self_ptr.as_pinned() {
                self_pinned.borrow().notificationReceived(QString::from(title), QString::from(body));
            }
        });

        let self_ptr = QPointer::from(&*self);
        let process_notification_failures = qmetaobject::queued_callback(move |failures: String| {
            if let Some(self_pinned) = self_ptr.as_pinned() {
                self_pinned.borrow_mut().notificationDeliveryFailures = QString::from(failures);
                self_pinned.borrow().notificationDeliveryFailuresChanged();
            }
        });

        let self_ptr = QPointer::from(&*self);
        let process_hosts_replace = qmetaobject::queued_callback(move |display_data: DisplayData| {
            if let Some(self_pinned) = self_ptr.as_pinned() {
                self_pinned.borrow().hosts.borrow_mut().replace_hosts(display_data);
            }
        });

        let self_ptr = QPointer::from(&*self);
        let process_command_result =
            qmetaobject::queued_callback(move |(invocation_id, command_result): (u64, CommandResult)| {
                if let Some(self_pinned) = self_ptr.as_pinned() {
                    self_pinned.borrow().hosts.borrow_mut().process_command_result(invocation_id, command_result);
                }
            });

        let self_ptr = QPointer::from(&*self);
        let process_chart_update = qmetaobject::queued_callback(move |response: metrics::lmserver::LMSResponse| {
            if let Some(self_pinned) = self_ptr.as_pinned() {
                self_pinned.borrow().metrics.borrow_mut().process_update(response);
            }
        });

        let self_ptr = QPointer::from(&*self);
        let process_license_status =
            qmetaobject::queued_callback(move |(status, expiry): (metrics::lmserver::LicenseStatus, i64)| {
                if let Some(self_pinned) = self_ptr.as_pinned() {
                    self_pinned.borrow().metrics.borrow_mut().set_license_status(status, expiry);
                }
            });

        let self_ptr = QPointer::from(&*self);
        let handle_crash = qmetaobject::queued_callback(move |_| {
            if let Some(self_pinned) = self_ptr.as_pinned() {
                self_pinned.borrow().crashed();
            }
        });

        let self_ptr = QPointer::from(&*self);
        let handle_core_connection_change = qmetaobject::queued_callback(move |_| {
            if let Some(self_pinned) = self_ptr.as_pinned() {
                // Failures belong to the previous core or local service. A new core session sends its own snapshot.
                self_pinned.borrow_mut().notificationDeliveryFailures = QString::default();
                self_pinned.borrow().notificationDeliveryFailuresChanged();
                self_pinned.borrow().coreConnectionChanged();
                self_pinned.borrow().configHelperChanged();
            }
        });

        let self_ptr = QPointer::from(&*self);
        let process_timers = qmetaobject::queued_callback(move |(hosts_secs_left, certs_secs_left): (u64, u64)| {
            if let Some(self_pinned) = self_ptr.as_pinned() {
                self_pinned.borrow().timersChanged(hosts_secs_left, certs_secs_left);
            }
        });

        let self_ptr = QPointer::from(&*self);
        let process_news_update = qmetaobject::queued_callback(move |(): ()| {
            if let Some(self_pinned) = self_ptr.as_pinned() {
                self_pinned.borrow().news.borrow_mut().notify_updated();
            }
        });

        let thread = std::thread::spawn(move || {
            loop {
                match update_receiver.recv() {
                    Ok(received_data) => {
                        match received_data {
                            UIUpdate::Host(display_data) => process_host_update(display_data),
                            UIUpdate::ReplaceHosts(display_data) => process_hosts_replace(display_data),
                            UIUpdate::Timers { hosts_secs_left, certs_secs_left } => {
                                process_timers((hosts_secs_left, certs_secs_left))
                            }
                            UIUpdate::Chart(metrics) => process_chart_update(metrics),
                            UIUpdate::LicenseStatus(status, expiry) => process_license_status((status, expiry)),
                            UIUpdate::NewsUpdated => process_news_update(()),
                            UIUpdate::Notification { title, body } => process_notification((title, body)),
                            UIUpdate::NotificationDeliveryFailures { failures } => {
                                process_notification_failures(
                                    failures
                                        .into_iter()
                                        .map(|failure| {
                                            let destination = match failure.destination.as_str() {
                                                "webhook" => "Webhook URL",
                                                "slack_mattermost" => "Slack / Mattermost URL",
                                                "discord" => "Discord URL",
                                                "matrix" => "Matrix",
                                                other => other,
                                            };
                                            format!("{}: {}", destination, failure.message)
                                        })
                                        .collect::<Vec<_>>()
                                        .join("\n"),
                                )
                            }
                            UIUpdate::CommandResult(invocation_id, command_result) => {
                                process_command_result((invocation_id, command_result))
                            }
                            // MCP completion events; Full remote sessions do not forward these yet.
                            UIUpdate::InvocationEvent(_) => {}
                            UIUpdate::CoreConnectionChanged() => handle_core_connection_change(()),
                            UIUpdate::FatalError() => {
                                handle_crash(());
                                handle_core_connection_change(());
                            },
                            UIUpdate::Stop() => {
                                ::log::debug!("Gracefully exiting UI state receiver thread");
                                return;
                            }
                        };
                    },
                    Err(error) => {
                        ::log::error!("Stopped UI state receiver thread: {}", error);
                        return;
                    }
                }
            }
        });

        self.update_receiver_thread = Some(thread);
        self.metrics.borrow_mut().apply_preferences(&self.applied_config.0.preferences);
        if let Some(notifications) = &self.notifications {
            notifications.lock().unwrap().apply_preferences(&self.applied_config.0.preferences);
        }
        self.configHelperChanged();
    }

    pub fn new_update_sender(&self) -> mpsc::Sender<UIUpdate> {
        self.update_sender_prototype.clone().unwrap()
    }

    fn local_core_socket_path() -> PathBuf {
        file_handler::get_data_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join("core.sock")
    }

    fn detach_local_producers(&mut self) {
        self.command.borrow_mut().stop();
        if let Some(core) = &self.core {
            let mut core = core.borrow_mut();
            core.host_manager.borrow_mut().stop();
            core.connection_manager.stop();
        }
    }

    fn applyNewsConfig(&mut self) {
        let news = self.config.borrow().main_config_ref().news.clone();
        self.news.borrow().replace_config_from_main(news);
    }

    fn sync_models_from_config(&mut self) {
        let main_config = self.config.borrow().main_config_ref().clone();
        let hosts_config = self.config.borrow().hosts_config().clone();
        self.command.borrow_mut().set_configuration(main_config.clone());
        self.hosts.borrow_mut().set_hosts_config(hosts_config.clone());
        self.hosts.borrow_mut().set_configuration_preferences(main_config.preferences.clone());
        self.metrics.borrow_mut().set_hosts_config(hosts_config);
        self.metrics.borrow_mut().set_display_options(main_config.display_options);
        self.news.borrow().replace_config_from_main(main_config.news);
    }

    fn install_remote_backends(
        &mut self,
        client: Arc<RemoteCoreClient>,
        config_backend: RemoteConfigBackend,
        config: (Configuration, configuration::Hosts, configuration::Groups),
    ) {
        // Same handle the UI uses in local mode; disconnect restarts the app so the local store returns.
        self.secret_store = Some(Arc::new(RemoteSecretStore::new(client.clone())));
        self.config.borrow_mut().set_config_backend(Box::new(config_backend), config);
        let mut command_backend = RemoteCommandBackend::new(client.clone());
        command_backend.set_preferences(self.config.borrow().main_config_ref().preferences.clone());
        self.command.borrow_mut().set_backend(Box::new(command_backend));
        let local_metrics = self.metrics.borrow_mut().set_backend(Box::new(client));
        if let Some(mut local_metrics) = local_metrics {
            thread::spawn(move || {
                if let Err(error) = local_metrics.stop() {
                    ::log::error!("Error stopping metrics server: {}", error);
                }
            });
        }
        if let Some(notifications) = &self.notifications {
            notifications.lock().unwrap().stop();
        }
        self.sync_models_from_config();
    }

    /// Starts a core handshake probe on a background thread; result via `coreDialogOpFinished("probe", ...)`.
    fn probeCore(&mut self) -> QString {
        let profile = self.config.borrow().core_connection_profile();
        if !profile.is_configured() {
            return QString::from("SSH host is required");
        }

        self.core_outdated = false;
        self.gui_outdated = false;
        let socket_path = Self::local_core_socket_path();
        let self_ptr = QPointer::from(&*self);
        let finish = qmetaobject::queued_callback(move |(core_outdated, gui_outdated, challenge, error): (
            bool,
            bool,
            Option<HostKeyChallenge>,
            String,
        )| {
            if let Some(self_pinned) = self_ptr.as_pinned() {
                {
                    let mut backend = self_pinned.borrow_mut();
                    backend.core_outdated = core_outdated;
                    backend.gui_outdated = gui_outdated;
                    backend.last_host_key_challenge = challenge;
                }
                self_pinned
                    .borrow()
                    .coreDialogOpFinished(QString::from("probe"), QString::from(error));
            }
        });

        thread::spawn(move || {
            let client = RemoteCoreClient::new(socket_path);
            client.set_profile(profile);
            let result = client.probe();
            let status = client.status();
            match result {
                Ok(negotiated_version) => {
                    finish((negotiated_version < PROTOCOL_VERSION, false, None, String::new()))
                }
                Err(error) => finish((
                    status.core_outdated,
                    status.gui_outdated,
                    client.host_key_challenge(),
                    error,
                )),
            }
        });

        QString::from("")
    }

    /// Starts an SSH host probe on a background thread; result via `coreDialogOpFinished("probeHost", ...)`.
    fn probeCoreHost(&mut self) -> QString {
        let profile = self.config.borrow().core_connection_profile();
        if !profile.is_configured() {
            self.last_remote_core_host_probe = None;
            return QString::from("SSH host is required");
        }

        self.core_outdated = false;
        self.gui_outdated = false;
        let self_ptr = QPointer::from(&*self);
        let finish = qmetaobject::queued_callback(move |result: Result<RemoteCoreHostProbe, SshAuthError>| {
            if let Some(self_pinned) = self_ptr.as_pinned() {
                let error = {
                    let mut backend = self_pinned.borrow_mut();
                    match result {
                        Ok(probe) => {
                            backend.last_remote_core_host_probe = Some(probe);
                            backend.last_host_key_challenge = None;
                            String::new()
                        }
                        Err(SshAuthError::HostKeyUnverified(challenge)) => {
                            backend.last_remote_core_host_probe = None;
                            let message = challenge.message.clone();
                            backend.last_host_key_challenge = Some(challenge);
                            message
                        }
                        Err(error) => {
                            backend.last_remote_core_host_probe = None;
                            backend.last_host_key_challenge = None;
                            error.to_ui_message()
                        }
                    }
                };
                self_pinned
                    .borrow()
                    .coreDialogOpFinished(QString::from("probeHost"), QString::from(error));
            }
        });

        thread::spawn(move || {
            let cancel = std::sync::atomic::AtomicBool::new(false);
            finish(probe_remote_core_host(&profile, &cancel));
        });

        QString::from("")
    }

    fn getCoreHostProbe(&self) -> QVariantMap {
        let mut map = QVariantMap::default();
        let Some(probe) = &self.last_remote_core_host_probe else {
            return map;
        };

        map.insert("os".into(), QString::from(probe.platform.os.to_string()).into());
        map.insert(
            "osFlavor".into(),
            QString::from(probe.platform.os_flavor.to_string()).into(),
        );
        map.insert(
            "osVersion".into(),
            QString::from(probe.platform.os_version.to_string()).into(),
        );
        map.insert(
            "osVariantId".into(),
            QString::from(probe.platform.os_variant_id.clone()).into(),
        );
        map.insert(
            "architecture".into(),
            QString::from(probe.platform.architecture.to_string()).into(),
        );
        if let Some(socket_path) = &probe.socket_path {
            map.insert("socketPath".into(), QString::from(socket_path.clone()).into());
        }
        if let Some(binary_path) = &probe.binary_path {
            map.insert("binaryPath".into(), QString::from(binary_path.clone()).into());
        }
        map.insert("lingerEnabled".into(), probe.linger_enabled.into());
        map.insert(
            "installBinaryPath".into(),
            QString::from(probe.install_plan.binary_path.clone()).into(),
        );
        map.insert(
            "installUnitPath".into(),
            QString::from(probe.install_plan.unit_path.clone()).into(),
        );
        map.insert(
            "installSocketPath".into(),
            QString::from(probe.install_plan.socket_path.clone()).into(),
        );
        map
    }

    fn clearCoreHostProbe(&mut self) {
        self.last_remote_core_host_probe = None;
    }

    /// Starts remote core install on a background thread; result via `coreDialogOpFinished("install", ...)`.
    fn installCore(&mut self) -> QString {
        let Some(probe) = self.last_remote_core_host_probe.clone() else {
            return QString::from("Check the connection before installing");
        };
        let profile = self.config.borrow().core_connection_profile();

        let self_ptr = QPointer::from(&*self);
        let finish = qmetaobject::queued_callback(move |error: String| {
            if let Some(self_pinned) = self_ptr.as_pinned() {
                self_pinned
                    .borrow()
                    .coreDialogOpFinished(QString::from("install"), QString::from(error));
            }
        });

        thread::spawn(move || {
            let cancel = std::sync::atomic::AtomicBool::new(false);
            match install_remote_core(&profile, &probe, &cancel) {
                Ok(()) => finish(String::new()),
                Err(error) => finish(error.to_ui_message()),
            }
        });

        QString::from("")
    }

    fn getCoreHostKeyChallenge(&self) -> QVariantMap {
        let mut map = QVariantMap::default();
        let Some(challenge) = &self.last_host_key_challenge else {
            return map;
        };
        map.insert("message".into(), QString::from(challenge.message.clone()).into());
        map.insert("keyId".into(), QString::from(challenge.key_id.clone()).into());
        map
    }

    fn clearCoreHostKeyChallenge(&mut self) {
        self.last_host_key_challenge = None;
    }

    /// Accepts a host key on a background thread; result via `coreDialogOpFinished("verifyHostKey", ...)`.
    fn verifyCoreHostKey(&mut self, key_id: QString) -> QString {
        let profile = self.config.borrow().core_connection_profile();
        if !profile.is_configured() {
            return QString::from("SSH host is required");
        }
        let key_id = key_id.to_string();

        let self_ptr = QPointer::from(&*self);
        let finish = qmetaobject::queued_callback(move |error: String| {
            if let Some(self_pinned) = self_ptr.as_pinned() {
                if error.is_empty() {
                    self_pinned.borrow_mut().last_host_key_challenge = None;
                }
                self_pinned
                    .borrow()
                    .coreDialogOpFinished(QString::from("verifyHostKey"), QString::from(error));
            }
        });

        thread::spawn(move || {
            let cancel = std::sync::atomic::AtomicBool::new(false);
            match accept_remote_core_host_key(&profile, &key_id, &cancel) {
                Ok(()) => finish(String::new()),
                Err(error) => finish(error.to_ui_message()),
            }
        });

        QString::from("")
    }

    /// Starts remote core connection on a background thread. Progress and completion are signaled via
    /// `coreConnectionChanged`. A failed attempt leaves `failed` on the model until dismissed or cleared.
    fn connectCore(&mut self) -> QString {
        self.last_remote_core_host_probe = None;
        self.last_host_key_challenge = None;
        self.auto_connect_handled = true;

        let profile = self.config.borrow().core_connection_profile();
        if !profile.is_configured() {
            return self.fail_connect_attempt("SSH host is required");
        }
        if let Some(client) = &self.remote_client {
            match client.connection_state() {
                CoreConnectionState::ConnectingSsh | CoreConnectionState::Handshaking => {
                    return QString::from("Already connecting");
                }
                _ => {}
            }
        }

        if self.using_remote {
            if let Some(client) = self.remote_client.take() {
                Self::stop_client_in_background(client);
            }
        }

        let (remote_update_sender, remote_update_receiver) = mpsc::channel();
        let client = Arc::new(RemoteCoreClient::new(Self::local_core_socket_path()));
        client.set_profile(profile);
        client.set_frontend_update_sender(remote_update_sender);
        client.set_connection_state(CoreConnectionState::ConnectingSsh);

        self.remote_client = Some(client.clone());
        self.emit_core_connection_changed();

        let self_ptr = QPointer::from(&*self);
        let finish = qmetaobject::queued_callback(move |(expected_client, result): (
            Arc<RemoteCoreClient>,
            Result<
                (mpsc::Receiver<UIUpdate>, (Configuration, configuration::Hosts, configuration::Groups)),
                String,
            >,
        )| {
            if let Some(self_pinned) = self_ptr.as_pinned() {
                let reload_hosts = {
                    let mut backend = self_pinned.borrow_mut();
                    backend.finish_connect_core(expected_client, result)
                };
                self_pinned.borrow().coreConnectionChanged();
                if reload_hosts {
                    self_pinned.borrow().reloaded(QString::from(""), QStringList::default());
                }
                self_pinned.borrow().configHelperChanged();
            }
        });

        thread::spawn(move || {
            let result = match client.connect() {
                Ok(()) => {
                    let config_backend = RemoteConfigBackend::new(client.clone());
                    match config_backend.get_config() {
                        Ok(config) => Ok((remote_update_receiver, config)),
                        Err(error) => {
                            client.stop_connection();
                            Err(error.to_string())
                        }
                    }
                }
                Err(error) => Err(error),
            };
            finish((client, result));
        });

        QString::from("")
    }

    fn fail_connect_attempt(&mut self, message: &str) -> QString {
        let client = Arc::new(RemoteCoreClient::new(Self::local_core_socket_path()));
        client.set_profile(self.config.borrow().core_connection_profile());
        client.set_connection_failed(message);
        self.remote_client = Some(client);
        self.emit_core_connection_changed();
        QString::from(message)
    }

    /// Returns whether the host table should be reloaded after the attempt.
    fn finish_connect_core(
        &mut self,
        expected_client: Arc<RemoteCoreClient>,
        result: Result<
            (mpsc::Receiver<UIUpdate>, (Configuration, configuration::Hosts, configuration::Groups)),
            String,
        >,
    ) -> bool {
        let Some(client) = self.remote_client.clone() else {
            Self::stop_client_in_background(expected_client);
            return false;
        };
        if !Arc::ptr_eq(&client, &expected_client) {
            Self::stop_client_in_background(expected_client);
            return false;
        }
        self.core_outdated = client.status().core_outdated;
        self.gui_outdated = client.status().gui_outdated;

        match result {
            Ok((remote_update_receiver, remote_config)) => {
                if client.is_cancel_requested() {
                    Self::stop_cancelled_client_in_background(client, self.new_update_sender());
                    return false;
                }
                self.last_host_key_challenge = None;
                if !self.using_remote {
                    self.detach_local_producers();
                }

                let config_backend = RemoteConfigBackend::new(client.clone());
                self.install_remote_backends(client.clone(), config_backend, remote_config);
                self.hosts.borrow_mut().clear_hosts();
                self.using_remote = true;
                let frontend_update_sender = self.new_update_sender();
                thread::spawn(move || {
                    while let Ok(update) = remote_update_receiver.recv() {
                        if frontend_update_sender.send(update).is_err() {
                            return;
                        }
                    }
                });
                true
            }
            Err(_) => {
                self.last_host_key_challenge = client.host_key_challenge();
                if self.using_remote {
                    self.hosts.borrow_mut().clear_hosts();
                    true
                }
                else {
                    false
                }
            }
        }
    }

    fn cancelConnectCore(&mut self) {
        let Some(client) = self.remote_client.clone() else {
            return;
        };
        match client.connection_state() {
            CoreConnectionState::ConnectingSsh | CoreConnectionState::Handshaking => {}
            _ => return,
        }
        client.cancel_connect();
        // Immediate UI feedback; SSH teardown runs in the background (stop can block on wait_close).
        client.set_connection_failed("SSH core connection cancelled");
        self.emit_core_connection_changed();
        Self::stop_cancelled_client_in_background(client, self.new_update_sender());
    }

    /// Leave a failed/cancelled connect overlay, or restart locally if remote backends are active.
    fn dismissCoreConnection(&mut self) {
        if self.using_remote {
            self.disconnectCore();
            return;
        }
        if let Some(client) = self.remote_client.take() {
            client.cancel_connect();
            Self::stop_client_in_background(client);
        }
        self.last_host_key_challenge = None;
        self.emit_core_connection_changed();
    }

    /// Drop a sticky failed connect attempt so the main overlay hides, without clearing host-key /
    /// version-mismatch info the connection dialog may still need.
    fn clearFailedCoreConnection(&mut self) {
        if self.using_remote {
            return;
        }
        let Some(client) = self.remote_client.take() else {
            return;
        };
        if client.connection_state() != CoreConnectionState::Failed {
            self.remote_client = Some(client);
            return;
        }
        Self::stop_client_in_background(client);
        self.emit_core_connection_changed();
    }

    fn stop_client_in_background(client: Arc<RemoteCoreClient>) {
        thread::spawn(move || {
            client.stop_connection();
        });
    }

    /// stop_connection() sets Disconnected; restore Failed so the blocking overlay stays visible.
    fn stop_cancelled_client_in_background(client: Arc<RemoteCoreClient>, update_sender: mpsc::Sender<UIUpdate>) {
        thread::spawn(move || {
            client.stop_connection();
            client.set_connection_failed("SSH core connection cancelled");
            let _ = update_sender.send(UIUpdate::CoreConnectionChanged());
        });
    }

    fn emit_core_connection_changed(&self) {
        // Route through the UI update thread so the signal is always delivered asynchronously.
        let _ = self.new_update_sender().send(UIUpdate::CoreConnectionChanged());
    }

    /// Local backends were detached when switching to remote, so the app is restarted to use them again.
    fn disconnectCore(&mut self) {
        if let Some(client) = &self.remote_client {
            client.stop_connection();
        }
        self.restart_local.set(true);
        self.restartRequested();
    }

    fn getCoreConnectionState(&self) -> QString {
        let state = match &self.remote_client {
            Some(client) => client.connection_state(),
            None if self.using_remote => CoreConnectionState::Disconnected,
            None => CoreConnectionState::Disconnected,
        };
        QString::from(state.to_string())
    }

    fn getCoreConnectionError(&self) -> QString {
        match &self.remote_client {
            Some(client) => QString::from(client.last_error().unwrap_or_default()),
            None => QString::from(""),
        }
    }

    fn getSecretStoreStatus(&self) -> QString {
        match self.secret_store.as_ref().and_then(|store| store.status().ok()) {
            Some(status) => QString::from(status.to_string()),
            None => QString::from(""),
        }
    }

    fn unlockSecretStore(&mut self, passphrase: QString) {
        let passphrase = passphrase.to_string();
        let store = self.secret_store.as_ref().expect("secret store missing").clone();
        let self_ptr = QPointer::from(&*self);
        let finish = qmetaobject::queued_callback(move |(error, message): (String, String)| {
            if let Some(self_pinned) = self_ptr.as_pinned() {
                self_pinned
                    .borrow()
                    .secretStoreActionFinished(QString::from(error), QString::from(message));
            }
        });
        thread::spawn(move || {
            match store.unlock_store(&passphrase) {
                Ok(()) => finish((String::new(), String::from("Secret store unlocked"))),
                Err(error) => finish((error.to_string(), String::new())),
            }
        });
    }

    /// Empty `new_passphrase` removes protection. Runs on a background thread; result via `secretStoreActionFinished`.
    fn setSecretStorePassphrase(&mut self, current_passphrase: QString, new_passphrase: QString) {
        let (current_passphrase, new_passphrase) = (current_passphrase.to_string(), new_passphrase.to_string());
        let store = self.secret_store.as_ref().expect("secret store missing").clone();
        let message = match store.status() {
            Ok(secrets_manager::SecretStoreStatus::Uninitialized | secrets_manager::SecretStoreStatus::NoKey) => {
                "Secret store set up"
            }
            _ => "Secret store password updated",
        }
        .to_string();
        let self_ptr = QPointer::from(&*self);
        let finish = qmetaobject::queued_callback(move |(error, message): (String, String)| {
            if let Some(self_pinned) = self_ptr.as_pinned() {
                self_pinned
                    .borrow()
                    .secretStoreActionFinished(QString::from(error), QString::from(message));
            }
        });
        thread::spawn(move || {
            match secrets_manager::set_store_passphrase(store.as_ref(), &current_passphrase, &new_passphrase) {
                Ok(()) => finish((String::new(), message)),
                Err(error) => finish((error.to_string(), String::new())),
            }
        });
    }
    fn testNotification(&mut self) {
        if self.using_remote {
            if let Some(client) = &self.remote_client {
                if let Err(error) = client.test_notification() {
                    ::log::warn!("Failed to send test notification: {}", error);
                }
            }
        }
        else if let Some(notifications) = &self.notifications {
            notifications.lock().unwrap().send_test();
        }
    }

    fn isCoreOutdated(&self) -> bool {
        self.core_outdated
    }

    fn isGuiOutdated(&self) -> bool {
        self.gui_outdated
    }

    fn isUsingRemoteCore(&self) -> bool {
        self.using_remote
    }

    fn coreWritable(&self) -> bool {
        match &self.remote_client {
            Some(client) => client.is_writable(),
            None => true,
        }
    }

    fn isCoreAutoConnectSkipped(&self) -> bool {
        self.skip_core_auto_connect
    }

    fn getConfigHelperModules(&self, group_name: QString) -> QStringList {
        if !self.is_config_helper_ready() {
            return QStringList::default();
        }
        self.config.borrow().missing_default_modules(&group_name.to_string())
    }

    /// Whether ConfigHelper may prompt: writable local session, or connected writable remote session.
    fn is_config_helper_ready(&self) -> bool {
        let state = match &self.remote_client {
            Some(client) => client.connection_state(),
            None => CoreConnectionState::Disconnected,
        };

        // Same blocking cases as Main.qml `remoteCoreBlocked`.
        if state == CoreConnectionState::ConnectingSsh
            || state == CoreConnectionState::Handshaking
            || state == CoreConnectionState::Failed
        {
            return false;
        }
        if self.using_remote && state != CoreConnectionState::Connected {
            return false;
        }
        if self.using_remote {
            return self.remote_client.as_ref().is_some_and(|client| client.is_writable());
        }

        // Local: wait until auto-connect has started or been skipped.
        if self.auto_connect_handled || self.skip_core_auto_connect {
            return true;
        }
        let profile = self.config.borrow().core_connection_profile();
        !profile.auto_connect || !profile.is_configured()
    }

    fn acknowledgeMonitorEntry(&mut self, host_id: QString, monitor_id: QString, entry_id: QString, acknowledged: bool) -> bool {
        let host = host_id.to_string();
        let monitor = monitor_id.to_string();
        let entry = entry_id.to_string();

        let Some(host_settings) = self.config.borrow_mut().set_monitor_entry_acknowledged(
            &host,
            &monitor,
            &entry,
            acknowledged,
        ) else {
            return false;
        };

        if !self.using_remote {
            if let Some(core) = &self.core {
                core.borrow()
                    .host_manager
                    .borrow()
                    .apply_monitor_acknowledged(&host, &monitor, host_settings);
            }
        }
        true
    }

    fn reload(&mut self) {
        let reload_result = self.config.borrow_mut().reload_configuration();
        match reload_result {
            Ok((main_config, hosts_config, remote_reset_hosts)) => {
                let reset_hosts = if self.using_remote {
                    self.command.borrow_mut().set_configuration(main_config.clone());
                    self.hosts.borrow_mut().set_hosts_config(hosts_config.clone());
                    self.hosts.borrow_mut().set_configuration_preferences(main_config.preferences.clone());
                    self.metrics.borrow_mut().set_hosts_config(hosts_config);
                    self.metrics.borrow_mut().set_display_options(main_config.display_options);
                    self.news.borrow().replace_config_from_main(main_config.news);
                    remote_reset_hosts
                }
                else {
                    self.reload_local(main_config, hosts_config)
                };

                let reset_hosts = reset_hosts.into_iter().map(QString::from).collect::<QStringList>();
                self.reloaded(QString::from(""), reset_hosts);
                self.configHelperChanged();
            },
            Err(error) => {
                let error = format!("Failed to reload configuration: {}", error);
                ::log::error!("{}", error);
                self.reloaded(QString::from(error), QStringList::default());
            }
        }
    }

    /// Applies config in place when possible, otherwise reconfigures (see CoreComponents::apply_config()), like remote ApplyConfig.
    fn reload_local(&mut self, main_config: Configuration, hosts_config: configuration::Hosts) -> Vec<String> {
        let core = self.core.as_ref().expect("local core missing").clone();
        let secret_store = self.secret_store.as_ref().expect("local secret store missing").clone();
        let (previous_main, previous_hosts) = &self.applied_config;
        let reset_hosts = core.borrow_mut().apply_config(
            previous_main,
            previous_hosts,
            &main_config,
            &hosts_config,
            secret_store,
            !self.skip_connection_processing,
        );

        self.command.borrow_mut().set_configuration(main_config.clone());
        if reset_hosts.is_none() {
            self.hosts.borrow_mut().set_hosts_config(hosts_config.clone());
            self.hosts.borrow_mut().set_configuration_preferences(main_config.preferences.clone());
        }
        else {
            let display_data = core.borrow().host_manager.borrow().get_display_data();
            self.hosts.borrow_mut().sync_after_reload(
                display_data,
                hosts_config.clone(),
                main_config.preferences.clone(),
            );
        }
        self.metrics.borrow_mut().set_hosts_config(hosts_config.clone());
        self.metrics.borrow_mut().set_display_options(main_config.display_options.clone());
        // Local counterpart of the metrics preference apply in CoreRuntime::apply_config().
        self.metrics.borrow_mut().apply_preferences(&main_config.preferences);
        if let Some(notifications) = &self.notifications {
            notifications.lock().unwrap().apply_preferences(&main_config.preferences);
        }
        self.news.borrow().replace_config_from_main(main_config.news.clone());
        self.applied_config = (main_config, hosts_config);
        reset_hosts.unwrap_or_default()
    }

    pub fn stop(&mut self) {
        if let Some(client) = &self.remote_client {
            client.stop_connection();
        }

        if let Some(thread) = self.update_receiver_thread.take() {
            if let Err(error) = self.new_update_sender().send(UIUpdate::Stop()) {
                ::log::error!("Failed to send stop signal to UI state receiver: {}", error);
            }

            if let Err(error) = thread.join() {
                ::log::error!("Error in thread: {:?}", error);
            }
        }

        if !self.using_remote {
            self.detach_local_producers();
        }
        else {
            self.command.borrow_mut().stop();
        }
        if let Some(notifications) = &self.notifications {
            notifications.lock().unwrap().stop();
        }
        self.metrics.borrow_mut().stop();
        self.news.borrow_mut().stop();
    }
}
