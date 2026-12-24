/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

extern crate qmetaobject;
use qmetaobject::*;

use crate::configuration;
use crate::enums::Criticality;
use crate::frontend;
use crate::module::command::CommandResult;
use crate::module::monitoring::AlertLeaf;
use crate::module::monitoring::MonitoringData;


#[derive(QObject, Default)]
#[allow(non_snake_case)]
pub struct HostDataManagerModel {
    base: qt_base_class!(trait QObject),
    monitorCriticalCount: qt_property!(u64; NOTIFY criticalityCountsChanged),
    monitorErrorCount: qt_property!(u64; NOTIFY criticalityCountsChanged),
    monitorWarningCount: qt_property!(u64; NOTIFY criticalityCountsChanged),
    monitorNormalCount: qt_property!(u64; NOTIFY criticalityCountsChanged),
    monitorNoDataCount: qt_property!(u64; NOTIFY criticalityCountsChanged),
    alertCount: qt_property!(u64; NOTIFY criticalityCountsChanged),
    alertCriticality: qt_property!(QString; NOTIFY criticalityCountsChanged),
    certAlertCount: qt_property!(u64; NOTIFY criticalityCountsChanged),
    certAlertCriticality: qt_property!(QString; NOTIFY criticalityCountsChanged),

    //
    // Signals
    //

    criticalityCountsChanged: qt_signal!(),

    updateReceived: qt_signal!(host_id: QString),
    /// Full host list replaced (e.g. remote core InitialState); UI should rebuild the host table.
    hostsReset: qt_signal!(),
    monitorStateChanged: qt_signal!(host_id: QString, monitor_id: QString, new_criticality: QString),
    commandResultReceived: qt_signal!(command_result: QString, invocation_id: u64),
    monitoringDataReceived: qt_signal!(host_id: QString, category: QString, monitoring_data_qv: QVariant, invocation_id: u64),
    errorReceived: qt_signal!(criticality: QString, error: QString),
    confirmationRequested: qt_signal!(
        host_id: QString,
        kind: QString,
        invocation_id: u64,
        source_id: QString,
        message: QString,
        parameter: QString
    ),

    //
    // Slots
    //

    getMonitoringData: qt_method!(fn(&self, host_id: QString, monitor_id: QString) -> QVariant),
    getMonitoringDataJson: qt_method!(fn(&self, host_id: QString, monitor_id: QString) -> QString),
    getDisplayData: qt_method!(fn(&self) -> QVariant),
    getHostDisplayData: qt_method!(fn(&self, host_id: QString) -> QVariant),
    getCategories: qt_method!(fn(&self, host_id: QString, ignore_empty: bool) -> QStringList),
    getCategoryMonitorIds: qt_method!(fn(&self, host_id: QString, category: QString) -> QStringList),
    getAlerts: qt_method!(fn(&self) -> QString),
    refresh_hosts_on_start: qt_method!(fn(&self) -> bool),
    isHostInitialized: qt_method!(fn(&self, host_id: QString) -> bool),
    removeHost: qt_method!(fn(&self, host_id: QString)),

    getPendingMonitorCount: qt_method!(fn(&self, host_id: QString) -> u64),
    /// Pending monitor invocations across all hosts except the certificate-monitor host.
    getPendingMonitorCountTotal: qt_method!(fn(&self) -> u64),
    getPendingMonitorCountForCategory: qt_method!(fn(&self, host_id: QString, category: QString) -> u64),
    getPendingCommandCount: qt_method!(fn(&self, host_id: QString) -> u64),
    getPendingCommandCountForCategory: qt_method!(fn(&self, host_id: QString, category: QString) -> u64),
    getPendingCommandProgress: qt_method!(fn(&self, invocation_id: u64) -> u8),

    getCertificateMonitorHostId: qt_method!(fn(&self) -> QString),
    // These methods are used to get the data in JSON and parsed in QML side.
    // JSON is required since there doesn't seem to be a way to return a self-defined QObject.
    getSummaryMonitorData: qt_method!(fn(&self, host_id: QString) -> QStringList),
    getHostDataJson: qt_method!(fn(&self, host_id: QString) -> QString),

    //
    // Private properties
    //

    // Basically contains the state of hosts and relevant data.
    // Synced from HostManager on configuration reload.
    display_data: frontend::DisplayData,
    display_options_category_order: Vec<String>,
    configuration_preferences: configuration::Preferences,
    hosts_config: configuration::Hosts,
}

#[allow(non_snake_case)]
impl HostDataManagerModel {
    pub fn new(
        display_data: frontend::DisplayData,
        config: configuration::Configuration,
        hosts_config: configuration::Hosts,
    ) -> Self {
        let mut priorities = config.display_options.categories.iter()
                                                              .map(|(category, options)| (category.clone(), options.priority))
                                                              .collect::<Vec<_>>();

        priorities.sort_by(|left, right| left.1.cmp(&right.1));

        let mut result = HostDataManagerModel {
            display_data: display_data,
            display_options_category_order: priorities.into_iter().map(|(category, _)| category).collect(),
            configuration_preferences: config.preferences,
            hosts_config: hosts_config,
            ..Default::default()
        };

        result.update_criticality_counts();
        result
    }

    pub fn sync_after_reload(
        &mut self,
        display_data: frontend::DisplayData,
        hosts_config: configuration::Hosts,
        preferences: configuration::Preferences,
    ) {
        self.display_data = display_data;
        self.hosts_config = hosts_config;
        self.configuration_preferences = preferences;
        self.update_criticality_counts();
    }

    pub fn clear_hosts(&mut self) {
        self.display_data.hosts.clear();
        self.update_criticality_counts();
    }

    pub fn replace_hosts(&mut self, display_data: frontend::DisplayData) {
        self.display_data = display_data;
        self.update_criticality_counts();
        self.hostsReset();
    }

    pub fn set_hosts_config(&mut self, hosts_config: configuration::Hosts) {
        self.hosts_config = hosts_config;
        self.update_criticality_counts();
    }

    pub fn set_configuration_preferences(&mut self, preferences: configuration::Preferences) {
        self.configuration_preferences = preferences;
    }

    pub fn process_update(&mut self, new_display_data: frontend::HostDisplayData) {
        // HostDataModel cannot be passed between threads so parsing happens here.
        let frontend::HostDisplayData { host_state, new_monitoring_data, new_command_result, new_errors, confirmation_requests } =
            new_display_data;
        let host_name = host_state.host.name.clone();
        let maybe_old_data = self.display_data.hosts.insert(host_name.clone(), frontend::HostDisplayData {
            host_state,
            ..Default::default()
        });

        if let Some((invocation_id, command_result)) = new_command_result {
            let json = QString::from(serde_json::to_string(&command_result).unwrap());
            self.commandResultReceived(json, invocation_id);
        }

        if let Some((invocation_id, new_monitor_data)) = new_monitoring_data {
            self.monitoringDataReceived(QString::from(host_name.as_str()),
                                        QString::from(new_monitor_data.display_options.category.clone()),
                                        new_monitor_data.to_qvariant(),
                                        invocation_id);

            // Find out any monitor state changes and signal accordingly.
            if let Some(old_data) = maybe_old_data {
                let new_criticality = new_monitor_data.values.back().map(|p| p.criticality).unwrap_or(Criticality::NoData);

                if let Some(old_monitor_data) = old_data.host_state.monitor_data.get(&new_monitor_data.monitor_id) {
                    let old_criticality = old_monitor_data.values.back().map(|p| p.criticality).unwrap_or(Criticality::NoData);

                    if new_criticality != old_criticality {
                        self.monitorStateChanged(
                            QString::from(host_name.as_str()),
                            QString::from(new_monitor_data.monitor_id.clone()),
                            QString::from(new_criticality.to_string())
                        );
                    }
                }
            }

            // Also covers multivalue leaf count changes that keep the parent criticality.
            self.update_criticality_counts();
        }

        for error in new_errors {
            self.errorReceived(QString::from(error.criticality.to_string()), QString::from(error.message));
        }

        for request in confirmation_requests {
            self.confirmationRequested(
                QString::from(host_name.as_str()),
                QString::from(request.kind),
                request.invocation_id,
                QString::from(request.source_id),
                QString::from(request.message),
                QString::from(request.parameter),
            );
        }

        self.updateReceived(QString::from(host_name));
    }

    pub fn process_command_result(&mut self, invocation_id: u64, command_result: CommandResult) {
        let json = QString::from(serde_json::to_string(&command_result).unwrap());
        self.commandResultReceived(json, invocation_id);
    }

    // Get monitoring data as a QVariant.
    fn getMonitoringData(&self, host_id: QString, monitor_id: QString) -> QVariant {
        let host_id = host_id.to_string();
        let monitor_id = monitor_id.to_string();

        self.display_data.hosts.get(&host_id)
            .and_then(|display_data| display_data.host_state.monitor_data.get(&monitor_id))
            .map(|monitor_data| monitor_data.to_qvariant())
            .unwrap_or_else(|| MonitoringData::default().to_qvariant())
    }

    // TODO: getMonitorDisplayData and a QML model for it?
    fn getMonitoringDataJson(&self, host_id: QString, monitor_id: QString) -> QString {
        let host_id = host_id.to_string();
        let monitor_id = monitor_id.to_string();

        let default_monitor_data = MonitoringData::default();
        let monitor_data = self.display_data.hosts.get(&host_id)
            .and_then(|display_data| display_data.host_state.monitor_data.get(&monitor_id))
            .unwrap_or(&default_monitor_data);

        let mut value = serde_json::to_value(&monitor_data).unwrap_or(serde_json::Value::Null);
        if let Some(obj) = value.as_object_mut() {
            let warning = if monitor_data.display_options.charts_warning_level_setting.is_empty() {
                None
            } else {
                self.hosts_config.hosts.get(&host_id)
                    .and_then(|host| host.effective.monitors.get(&monitor_id))
                    .and_then(|m| m.settings.get(&monitor_data.display_options.charts_warning_level_setting))
                    .and_then(|v| v.parse().ok())
            }.or(monitor_data.display_options.charts_warning_value_default);
            let critical = if monitor_data.display_options.charts_critical_level_setting.is_empty() {
                None
            } else {
                self.hosts_config.hosts.get(&host_id)
                    .and_then(|host| host.effective.monitors.get(&monitor_id))
                    .and_then(|m| m.settings.get(&monitor_data.display_options.charts_critical_level_setting))
                    .and_then(|v| v.parse().ok())
            }.or(monitor_data.display_options.charts_critical_value_default);
            obj.insert(
                "charts_warning_value".to_string(),
                warning.map(serde_json::Value::from).unwrap_or(serde_json::Value::Null),
            );
            obj.insert(
                "charts_critical_value".to_string(),
                critical.map(serde_json::Value::from).unwrap_or(serde_json::Value::Null),
            );
        }
        QString::from(value.to_string())
    }

    fn getDisplayData(&self) -> QVariant {
        self.display_data.to_qvariant()
    }

    fn getHostDisplayData(&self, host_id: QString) -> QVariant {
        self.display_data.hosts
            .get(&host_id.to_string())
            .map(|display_data| display_data.to_qvariant())
            .unwrap_or_else(|| frontend::HostDisplayData::default().to_qvariant())
    }

    // Get list of monitors for category.
    fn getCategoryMonitorIds(&self, host_id: QString, category: QString) -> QStringList {
        let host_id = host_id.to_string();
        let category = category.to_string();

        let mut result = QStringList::default();

        if let Some(display_data) = self.display_data.hosts.get(&host_id) {
            let overridden_monitors = display_data.host_state.monitor_data.values()
                .filter(|data| !data.display_options.override_summary_monitor_id.is_empty())
                .map(|data| &data.display_options.override_summary_monitor_id)
                .collect::<Vec<&String>>();

            for (monitor_id, monitor_data) in display_data.host_state.monitor_data.iter() {
                if monitor_data.display_options.category == category
                    && !overridden_monitors.contains(&monitor_id)
                {
                    result.push(QString::from(monitor_id.clone()));
                }
            }
        }

        result
    }

    // TODO: proper data model in QML?
    fn getAlerts(&self) -> QString {
        let mut alerts = Vec::new();

        for (host_id, display_data) in self.display_data.hosts.iter() {
            if host_id.starts_with('_') {
                continue;
            }

            for (monitor_id, monitor_data) in display_data.host_state.monitor_data.iter() {
                let Some(last) = monitor_data.values.back() else {
                    continue;
                };

                for leaf in last.collect_alert_leaves(
                    monitor_data.display_options.use_alert_rows(),
                    &monitor_data.display_options.display_text,
                ) {
                    alerts.push(MonitorAlert {
                        host_id: host_id.clone(),
                        category: monitor_data.display_options.category.clone(),
                        monitor_id: monitor_id.clone(),
                        leaf,
                    });
                }
            }
        }

        alerts.sort_by(|left, right| {
            right.leaf.criticality.cmp(&left.leaf.criticality)
                .then(left.leaf.acknowledged.cmp(&right.leaf.acknowledged))
                .then(left.host_id.cmp(&right.host_id))
                .then(left.category.cmp(&right.category))
                .then(left.leaf.label.cmp(&right.leaf.label))
        });

        QString::from(serde_json::to_string(&alerts).unwrap_or_else(|_| String::from("[]")))
    }

    fn refresh_hosts_on_start(&self) -> bool {
        self.configuration_preferences.refresh_hosts_on_start
    }

    fn isHostInitialized(&self, host_id: QString) -> bool {
        if let Some(display_data) = self.display_data.hosts.get(&host_id.to_string()) {
            display_data.host_state.is_initialized
        }
        else {
            false
        }
    }

    fn removeHost(&mut self, host_id: QString) {
        self.display_data.hosts.remove(&host_id.to_string());
    }

    fn getPendingMonitorCount(&self, host_id: QString) -> u64 {
        let host_id = host_id.to_string();

        if let Some(host_display_data) = self.display_data.hosts.get(&host_id) {
            host_display_data.host_state.monitor_invocations.len() as u64
        }
        else {
            0
        }
    }

    fn getPendingMonitorCountTotal(&self) -> u64 {
        self.display_data.hosts.iter()
            .filter(|(host_id, _)| host_id.as_str() != crate::monitor_manager::CERT_MONITOR_HOST_ID)
            .map(|(_, host_display_data)| host_display_data.host_state.monitor_invocations.len() as u64)
            .sum()
    }

    fn getPendingMonitorCountForCategory(&self, host_id: QString, category: QString) -> u64 {
        let host_id = host_id.to_string();
        let category = category.to_string();

        let Some(host_display_data) = self.display_data.hosts.get(&host_id) else {
            ::log::error!("Invalid host: {}", host_id);
            return 0;
        };

        host_display_data.host_state.monitor_invocations.values()
            .filter(|invocation| invocation.category == category)
            .count() as u64
    }

    fn getPendingCommandCount(&self, host_id: QString) -> u64 {
        let host_id = host_id.to_string();

        let Some(host_display_data) = self.display_data.hosts.get(&host_id) else {
            ::log::error!("Invalid host: {}", host_id);
            return 0;
        };

        host_display_data.host_state.command_invocations.len() as u64
    }

    fn getPendingCommandCountForCategory(&self, host_id: QString, category: QString) -> u64 {
        let host_id = host_id.to_string();
        let category = category.to_string();

        let Some(host_display_data) = self.display_data.hosts.get(&host_id) else {
            ::log::error!("Invalid host: {}", host_id);
            return 0;
        };

        host_display_data.host_state.command_invocations.values()
            .filter(|invocation| invocation.category == category)
            .count() as u64
    }

    fn getPendingCommandProgress(&self, invocation_id: u64) -> u8 {
        for host_display_data in self.display_data.hosts.values() {
            if let Some(command_invocation) = host_display_data.host_state.command_invocations.get(&invocation_id) {
                return command_invocation.progress;
            }
        }

        return 100;
    }

    fn is_empty_category(&self, host_id: &str, category: &str) -> bool {
        let Some(display_data) = self.display_data.hosts.get(host_id) else {
            ::log::error!("Invalid host: {}", host_id);
            return true;
        };

        display_data.host_state.monitor_data.values()
            .filter(|monitor_data| monitor_data.display_options.category == category)
            .all(|monitor_data| monitor_data.values.iter()
                .all(|data_point| data_point.criticality == Criticality::Ignore || data_point.is_empty())
            )
    }

    /// Returns a readily sorted list of unique categories for a host. Gathered from monitoring data.
    fn getCategories(&self, host_id: QString, ignore_empty: bool) -> QStringList {
        let host_id = host_id.to_string();
        let Some(display_data) = self.display_data.hosts.get(&host_id.to_string()) else {
            ::log::error!("Invalid host: {}", host_id);
            return QStringList::default();
        };

        // Get unique categories from monitoring datas, and sort them according to config and alphabetically.
        let mut categories = display_data.host_state.monitor_data.values()
            .filter(|monitor_data| !monitor_data.display_options.category.is_empty())
            .map(|monitor_data| monitor_data.display_options.category.clone())
            .collect::<Vec<String>>();

        categories.sort();
        categories.dedup();

        let mut result = QStringList::default();

        // First add categories in the order they are defined in the config.
        for prioritized_category in self.display_options_category_order.iter() {
            if categories.contains(prioritized_category) &&
               !ignore_empty ||
               !self.is_empty_category(&host_id, &prioritized_category) {

                result.push(QString::from(prioritized_category.clone()));
            }
        }

        for remaining_category in categories.iter() {
            if !self.display_options_category_order.contains(remaining_category) {
                if !ignore_empty || !self.is_empty_category(&host_id, &remaining_category) {
                    result.push(QString::from(remaining_category.clone()));
                }
            }
        }

        result
    }

    fn getCertificateMonitorHostId(&self) -> QString {
        QString::from(crate::monitor_manager::CERT_MONITOR_HOST_ID)
    }

    // TODO: proper data model in QML?
    fn getSummaryMonitorData(&self, host_id: QString) -> QStringList {
        let host_id = host_id.to_string();
        let mut result = QStringList::default();

        if let Some(display_data) = self.display_data.hosts.get(&host_id) {
            let overridden_monitors = display_data.host_state.monitor_data.values()
                .filter(|data| !data.display_options.override_summary_monitor_id.is_empty())
                .map(|data| &data.display_options.override_summary_monitor_id)
                .collect::<Vec<&String>>();

            let summary_compatible = display_data.host_state.monitor_data.values()
                .filter(|data| !data.display_options.use_without_summary && !overridden_monitors.contains(&&data.monitor_id))
                .collect();

            let sorted_keys = self.get_monitor_data_keys_sorted(summary_compatible);

            for key in sorted_keys {
                let monitoring_data = display_data.host_state.monitor_data.get(&key).unwrap();

                result.push(serde_json::to_string(&monitoring_data).unwrap().into());
            }
        }

        result
    }

    // TODO: proper data model in QML?
    fn getHostDataJson(&self, host_id: QString) -> QString {
        // Doesn't include monitor data.
        if let Some(display_data) = self.display_data.hosts.get(&host_id.to_string()) {
            let mut stripped = display_data.host_state.clone();
            stripped.monitor_data.clear();
            QString::from(serde_json::to_string(&stripped).unwrap())
        }
        else {
            QString::from("")
        }
    }

    // Returns list of MonitorData structs in JSON. Empty if host doesn't exist.
    fn get_monitor_data_keys_sorted(&self, monitoring_data: Vec<&MonitoringData>) -> Vec<String> {
        let mut keys_ordered = Vec::<String>::new();

        // First include data of categories in an order that's defined in configuration.
        for category in self.display_options_category_order.iter() {
            let category_monitors = monitoring_data.iter().filter(|data| &data.display_options.category == category)
                                                          .collect::<Vec<&&MonitoringData>>();
            keys_ordered.extend(Self::sort_by_value_type(category_monitors));
        }

        let rest_of_monitors = monitoring_data.iter().filter(|data| !keys_ordered.contains(&data.monitor_id))
                                                     .collect::<Vec<&&MonitoringData>>();
        keys_ordered.extend(Self::sort_by_value_type(rest_of_monitors));

        keys_ordered
    }

    // Sorts first by value type (multivalue vs. single value) and then alphabetically.
    fn sort_by_value_type(datas: Vec<&&MonitoringData>) -> Vec<String> {
        let mut single_value_keys = datas.iter().filter(|data| !data.display_options.use_multivalue)
                                                .map(|data| data.monitor_id.clone())
                                                .collect::<Vec<String>>();
        single_value_keys.sort();

        let mut multivalue_keys = datas.iter().filter(|data| data.display_options.use_multivalue)
                                              .map(|data| data.monitor_id.clone())
                                              .collect::<Vec<String>>();
        multivalue_keys.sort();

        [ single_value_keys, multivalue_keys ].concat()
    }

    fn update_criticality_counts(&mut self) {
        let (mut criticals, mut errors, mut warnings, mut normals, mut nodatas) = (0, 0, 0, 0, 0);

        for monitor_data in self.display_data.hosts.values().flat_map(|host_data| host_data.host_state.monitor_data.values()) {
            let criticality = monitor_data.values.back().map(|data_point| data_point.criticality).unwrap_or(Criticality::NoData);

            match criticality {
                Criticality::Critical => criticals += 1,
                Criticality::Error => errors += 1,
                Criticality::Warning => warnings += 1,
                Criticality::Normal => normals += 1,
                Criticality::NoData => nodatas += 1,
                _ => {}
            }
        }

        let (alert_count, alert_criticality) = self.alert_badge_summary();
        let (cert_alert_count, cert_alert_criticality) = self.certificate_alert_summary();

        let mut state_changed = false;
        if criticals != self.monitorCriticalCount {
            self.monitorCriticalCount = criticals;
            state_changed = true;
        }

        if errors != self.monitorErrorCount {
            self.monitorErrorCount = errors;
            state_changed = true;
        }

        if warnings != self.monitorWarningCount {
            self.monitorWarningCount = warnings;
            state_changed = true;
        }

        if normals != self.monitorNormalCount {
            self.monitorNormalCount = normals;
            state_changed = true;
        }

        if nodatas != self.monitorNoDataCount {
            self.monitorNoDataCount = nodatas;
            state_changed = true;
        }

        if alert_count != self.alertCount {
            self.alertCount = alert_count;
            state_changed = true;
        }

        let alert_criticality = QString::from(alert_criticality.to_string());
        if alert_criticality != self.alertCriticality {
            self.alertCriticality = alert_criticality;
            state_changed = true;
        }

        if cert_alert_count != self.certAlertCount {
            self.certAlertCount = cert_alert_count;
            state_changed = true;
        }

        let cert_alert_criticality = QString::from(cert_alert_criticality.to_string());
        if cert_alert_criticality != self.certAlertCriticality {
            self.certAlertCriticality = cert_alert_criticality;
            state_changed = true;
        }

        if state_changed {
            self.criticalityCountsChanged();
        }
    }

    fn alert_badge_summary(&self) -> (u64, Criticality) {
        let mut count = 0;
        let mut worst = Criticality::Warning;

        for (host_id, display_data) in self.display_data.hosts.iter() {
            if host_id.starts_with('_') {
                continue;
            }

            for monitor_data in display_data.host_state.monitor_data.values() {
                let Some(last) = monitor_data.values.back() else {
                    continue;
                };

                for leaf in last.collect_alert_leaves(
                    monitor_data.display_options.use_alert_rows(),
                    &monitor_data.display_options.display_text,
                ) {
                    if leaf.acknowledged {
                        continue;
                    }
                    count += 1;
                    worst = worst.max(leaf.criticality);
                }
            }
        }

        (count, worst)
    }

    fn certificate_alert_summary(&self) -> (u64, Criticality) {
        let configured = &self.hosts_config.certificate_monitors;
        if configured.is_empty() {
            return (0, Criticality::Warning);
        }

        let cert_host_id = crate::monitor_manager::CERT_MONITOR_HOST_ID;
        let Some(last) = self.display_data.hosts.get(cert_host_id)
            .and_then(|host| host.host_state.monitor_data.get(cert_host_id))
            .and_then(|monitor| monitor.values.back())
        else {
            return (0, Criticality::Warning);
        };

        let mut count = 0;
        let mut worst = Criticality::Warning;
        for leaf in last.multivalue.iter() {
            if !configured.iter().any(|address| address == &leaf.label) {
                continue;
            }
            if matches!(leaf.criticality, Criticality::Warning | Criticality::Error) {
                count += 1;
                worst = worst.max(leaf.criticality);
            }
        }
        (count, worst)
    }
}

#[derive(Clone, serde::Serialize)]
struct MonitorAlert {
    host_id: String,
    category: String,
    monitor_id: String,
    #[serde(flatten)]
    leaf: AlertLeaf,
}