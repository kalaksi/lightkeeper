/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */


extern crate qmetaobject;
use std::collections::HashMap;
use qmetaobject::*;
use serde::Serialize;

use crate::command_handler::CommandButtonData;
use crate::enums::Criticality;
use crate::{frontend, configuration};
use crate::module::monitoring::{DataPoint, MonitoringData};


const SEPARATOR_TOKEN: &str = "sep";

const LABEL_ROLE: i32 = USER_ROLE;
const DESCRIPTION_ROLE: i32 = USER_ROLE + 1;
const DISPLAY_STYLE_ROLE: i32 = USER_ROLE + 2;
const VALUE_ROLE: i32 = USER_ROLE + 3;
const VALUE_FLOAT_ROLE: i32 = USER_ROLE + 4;
const UNIT_ROLE: i32 = USER_ROLE + 5;
const CRITICALITY_ROLE: i32 = USER_ROLE + 6;
const TAGS_ROLE: i32 = USER_ROLE + 7;
const COMMANDS_ROLE: i32 = USER_ROLE + 8;
const BUTTON_PROGRESSES_ROLE: i32 = USER_ROLE + 9;

#[derive(QObject, Default)]
#[allow(non_snake_case)]
pub struct PropertyTableModel {
    base: qt_base_class!(trait QAbstractTableModel),

    // Monitoring and command data properties.
    monitoring_datas: qt_property!(QVariantList; WRITE set_monitoring_datas),
    command_datas: qt_property!(QVariantList; WRITE set_command_datas),
    display_options: qt_property!(QVariant; WRITE set_display_options),

    // init: qt_method!(fn(&mut self, monitoring_datas: QVariantList, command_datas: QVariantList)),
    update: qt_method!(fn(&mut self, monitoring_data: QVariant)),
    get_separator_label: qt_method!(fn(&mut self, row: QVariant) -> QString),
    getRowHeight: qt_method!(fn(&mut self, row: QVariant) -> u32),
    get_column_width: qt_method!(fn(&self, row: QVariant, column: QVariant) -> f32),
    get_row_acknowledged: qt_method!(fn(&self, row: QVariant) -> bool),
    updateProgress: qt_method!(fn(&mut self, button_id: QString, progress: i32)),

    // Internal data structures.
    i_monitoring_datas: Vec<MonitoringData>,
    i_command_datas: Vec<CommandButtonData>,
    i_display_options: configuration::DisplayOptions,

    /// Holds preprocessed data more fitting for table rows.
    row_datas: Vec<RowData>,
    /// Command progress by button ID. Stored here so it persists when delegates are recreated.
    button_progresses: HashMap<String, i32>,
}

#[allow(non_snake_case)]
impl PropertyTableModel {
    /// Updates monitoring data. Expects MonitoringData as QVariant.
    pub fn update(&mut self, new_data: QVariant) {
        let mut new_data = MonitoringData::from_qvariant(new_data).unwrap();

        self.begin_reset_model();
        if let Some(old_data) = self.i_monitoring_datas.iter_mut().find(|old_data| old_data.monitor_id == new_data.monitor_id) {
            std::mem::swap(old_data, &mut new_data);
        }
        else {
            self.i_monitoring_datas.push(new_data);
        }

        self.update_row_datas();
        self.end_reset_model();
    }

    fn set_monitoring_datas(&mut self, monitoring_datas: QVariantList) {
        self.begin_reset_model();
        self.i_monitoring_datas = monitoring_datas.into_iter().map(|qv| MonitoringData::from_qvariant(qv.clone()).unwrap()).collect();
        self.update_row_datas();
        self.end_reset_model();
    }

    fn set_command_datas(&mut self, command_datas: QVariantList) {
        self.begin_reset_model();
        self.i_command_datas = command_datas.into_iter().map(|qv| CommandButtonData::from_qvariant(qv.clone()).unwrap()).collect();
        self.update_row_datas();
        self.end_reset_model();
    }

    fn set_display_options(&mut self, display_options: QVariant) {
        self.begin_reset_model();
        self.i_display_options = configuration::DisplayOptions::from_qvariant(display_options).unwrap();
        self.update_row_datas();
        self.end_reset_model();
    }

    fn update_row_datas(&mut self) {
        let overridden_monitors = self.i_monitoring_datas.iter()
            .filter(|data| !data.display_options.override_summary_monitor_id.is_empty())
            .map(|data| data.display_options.override_summary_monitor_id.as_str())
            .collect::<Vec<&str>>();

        let mut row_datas = self.i_monitoring_datas.iter()
            .filter(|m_data| !overridden_monitors.contains(&m_data.monitor_id.as_str()))
            .flat_map(|m_data| Self::convert_to_row_data(m_data, &self.i_command_datas))
            .collect();
        self.sort_row_data(&mut row_datas);
        Self::insert_multivalue_separator_rows(&mut row_datas);
        self.row_datas = row_datas;
    }

    fn get_separator_label(&mut self, row: QVariant) -> QString {
        let row = usize::from_qvariant(row).unwrap();

        if let Some(row_data) = self.row_datas.get(row) {
            if row_data.value.value == SEPARATOR_TOKEN {
                return QString::from(row_data.display_options.display_text.clone());
            }
        }
        QString::from("")
    }

    // Higher row if description is present.
    fn getRowHeight(&mut self, row: QVariant) -> u32 {
        let row = usize::from_qvariant(row).unwrap();
        if let Some(row_data) = self.row_datas.get(row) {
            if row_data.value.value == SEPARATOR_TOKEN {
                50
            }
            // If any row has description set, use a higher row height.
            else if self.row_datas.iter().any(|row_data| !row_data.value.description.is_empty()) {
                30
            }
            else {
                22
            }
        }
        else {
            0
        }
    }

    fn get_row_acknowledged(&self, row: QVariant) -> bool {
        let row = usize::from_qvariant(row).unwrap();
        self.row_datas.get(row)
            .map(|row_data| row_data.value.acknowledged)
            .unwrap_or(false)
    }

    fn updateProgress(&mut self, button_id: QString, progress: i32) {
        let button_id = button_id.to_string();
        if self.button_progresses.insert(button_id.clone(), progress) == Some(progress) {
            return;
        }

        let changed_rows = self.row_datas.iter().enumerate()
            .filter(|(_, row_data)| row_data.command_datas.iter()
                .any(|command| button_id.split('|').next() == Some(&command.command_id)))
            .map(|(row, _)| row as i32)
            .collect::<Vec<i32>>();

        for row in changed_rows {
            let index = self.index(row, 2);
            self.data_changed(index.clone(), index);
        }
    }

    fn get_column_width(&self, row: QVariant, column: QVariant) -> f32 {
        let row = usize::from_qvariant(row).unwrap();
        let column = usize::from_qvariant(column).unwrap();
        let width_for_commands = 0.175;

        let show_commands = self.row_datas.iter().any(|row_data| !row_data.command_datas.is_empty());

        if self.row_datas.get(row).is_some() {
            match column {
                0 => 0.48,
                1 => {
                    if show_commands {
                        0.47 - width_for_commands
                    }
                    else {
                        0.47
                    }
                },
                2 => {
                    if show_commands {
                        0.05 + width_for_commands
                    }
                    else {
                        0.05
                    }
                }
                _ => 0.0,
            }
        }
        else {
            0.0
        }
    }

    // Practically flattens multivalue data and does some filtering.
    fn convert_to_row_data(monitoring_data: &MonitoringData, command_datas: &[CommandButtonData]) -> Vec<RowData> {
        let mut row_datas = Vec::<RowData>::new();
        let last_data_point = monitoring_data.values.iter().last().unwrap();

        if monitoring_data.display_options.use_multivalue {

            for multivalue1 in last_data_point.multivalue.iter() {
                if let Some(row_data) = Self::create_single_row_data(monitoring_data, multivalue1.clone(), 1, command_datas) {
                    row_datas.push(row_data);
                }

                for multivalue2 in multivalue1.multivalue.iter() {
                    if let Some(row_data) = Self::create_single_row_data(monitoring_data, multivalue2.clone(), 2, command_datas) {
                        row_datas.push(row_data);
                    }
                }
            }
        }
        else {
            if let Some(row_data) = Self::create_single_row_data(monitoring_data, last_data_point.clone(), 0, command_datas) {
                row_datas.push(row_data);
            }
        }

        row_datas
    }

    fn sort_row_data(&self, row_datas: &mut Vec<RowData>) {
        if row_datas.is_empty() {
            return;
        }

        let category = &row_datas.first().unwrap().display_options.category;
        let monitor_order = match &self.i_display_options.categories.get(category) {
            Some(category_data) => category_data.monitor_order.clone().unwrap_or_default(),
            None => Vec::new(),
        };

        // Orders first by predefined order and then alphabetically.
        row_datas.sort_by_key(|row_data| {
            // Priority will be the position in the predefined order or (shared) last priority if not found.
            let priority = monitor_order.iter().position(|id| id == &row_data.monitor_id)
                                               .unwrap_or(monitor_order.len());

            // Tuple for sorting by priority and then by name.
            (priority, row_data.monitor_id.clone())
        });
    }

    fn create_single_row_data(monitoring_data: &MonitoringData, mut data_point: DataPoint, multivalue_level: u8,
                              command_datas: &[CommandButtonData]) -> Option<RowData> {
        if data_point.criticality == Criticality::Ignore {
            return None;
        }

        // Find commands relevant to this row and populate command.parameters property from data point.
        let level_commands = command_datas.iter()
            .filter(|command| (command.display_options.parent_id == monitoring_data.monitor_id ||
                               command.display_options.secondary_parent_id == monitoring_data.monitor_id) &&
                              (command.display_options.multivalue_level == 0 ||
                               command.display_options.multivalue_level == multivalue_level))
            .map(|command| {
                let mut full_command = command.clone();
                full_command.command_params = data_point.command_params.clone();
                full_command
            })
            .collect::<Vec<CommandButtonData>>();

        if multivalue_level > 1 {
            // TODO: proper padding with QML instead of spaces.
            let indent = "    ".repeat((multivalue_level - 1).into());
            data_point.label = format!("{}{}", indent, data_point.label);
            if !data_point.description.is_empty() {
                let indent_d = "      ".repeat((multivalue_level - 1).into());
                data_point.description = format!("{}{}", indent_d, data_point.description);
            }
        }

        Some(RowData {
            monitor_id: monitoring_data.monitor_id.clone(),
            value: data_point,
            display_options: monitoring_data.display_options.clone(),
            command_datas: level_commands,
        })
    }

    // Adds a special table row for labeled separators before multivalue monitoring data.
    fn insert_multivalue_separator_rows(row_data: &mut Vec<RowData>) {
        // Iterate backwards so that indices don't get messed up when inserting.
        for i in (0..row_data.len()).rev() {
            // Older behavior:
            // Insert separator between multivalue and non-multivalue data, but not on the first row.
            // if row_data[i].display_options.use_multivalue &&
            //    (i > 0 && row_data[i-1].display_options.use_multivalue == false) {

            if i > 0 &&
               row_data[i].display_options.use_multivalue &&
               row_data[i-1].monitor_id != row_data[i].monitor_id {

                let separator_row = RowData {
                    value: DataPoint {
                        value: String::from(SEPARATOR_TOKEN),
                        criticality: Criticality::Ignore,
                        ..Default::default()
                    },
                    display_options: frontend::DisplayOptions {
                        display_text: row_data[i].display_options.display_text.clone(),
                        ..Default::default()
                    },
                    ..Default::default()
                };

                row_data.insert(i, separator_row);
            }
        }
    }
}


impl QAbstractTableModel for PropertyTableModel {
    fn row_count(&self) -> i32 {
        self.row_datas.len() as i32
    }

    fn column_count(&self) -> i32 {
        3
    }

    fn data(&self, index: QModelIndex, role: i32) -> QVariant {
        let Some(row_data) = self.row_datas.get(index.row() as usize) else {
            return QVariant::default();
        };
        let data_point = &row_data.value;

        match role {
            LABEL_ROLE => match row_data.display_options.use_multivalue {
                true => QString::from(data_point.label.as_str()).to_qvariant(),
                false => QString::from(row_data.display_options.display_text.as_str()).to_qvariant(),
            },
            DESCRIPTION_ROLE => QString::from(data_point.description.as_str()).to_qvariant(),
            DISPLAY_STYLE_ROLE => QString::from(row_data.display_options.display_style.to_string()).to_qvariant(),
            VALUE_ROLE => QString::from(data_point.value.as_str()).to_qvariant(),
            VALUE_FLOAT_ROLE => (data_point.value_float as f64).to_qvariant(),
            UNIT_ROLE => QString::from(row_data.display_options.unit.as_str()).to_qvariant(),
            CRITICALITY_ROLE => QString::from(data_point.criticality.to_string()).to_qvariant(),
            TAGS_ROLE => data_point.tags.iter().map(|tag| QString::from(tag.as_str())).collect::<QVariantList>().to_qvariant(),
            COMMANDS_ROLE => {
                // Filters out commands that depend on specific criticality, value or tag that isn't present currently.
                let command_datas = row_data.command_datas.iter()
                    .filter(|command| command.display_options.depends_on_criticality.is_empty() ||
                                      command.display_options.depends_on_criticality.contains(&data_point.criticality))
                    .filter(|command| command.display_options.depends_on_value.is_empty() ||
                                      command.display_options.depends_on_value.contains(&data_point.value))
                    .filter(|command| command.display_options.depends_on_no_value.is_empty() ||
                                      !command.display_options.depends_on_no_value.iter()
                                          .any(|excluded| data_point.value.starts_with(excluded)))
                    .filter(|command| command.display_options.depends_on_tags.iter().all(|tag| data_point.tags.contains(tag)))
                    .filter(|command| command.display_options.depends_on_no_tags.iter().all(|tag| !data_point.tags.contains(tag)))
                    .collect::<Vec<&CommandButtonData>>();

                // Commands are nested structures shared with CommandButtonRow, so they are still passed as JSON.
                // TODO: pass proper objects instead of JSON.
                serde_json::to_string(&command_datas).unwrap().to_qvariant()
            },
            BUTTON_PROGRESSES_ROLE => {
                let mut progresses = QVariantMap::default();
                // Button ID format must match CommandButtonRow.createButtonId().
                let button_ids = row_data.command_datas.iter()
                    .map(|command| {
                        format!("{}|{}", command.command_id, command.command_params.first().map(String::as_str).unwrap_or(""))
                    });

                for button_id in button_ids {
                    if let Some(progress) = self.button_progresses.get(&button_id) {
                        progresses.insert(QString::from(button_id), progress.to_qvariant());
                    }
                }
                progresses.to_qvariant()
            },
            _ => QVariant::default(),
        }
    }

    fn role_names(&self) -> std::collections::HashMap<i32, QByteArray> {
        vec![
            (LABEL_ROLE, QByteArray::from("label")),
            (DESCRIPTION_ROLE, QByteArray::from("description")),
            (DISPLAY_STYLE_ROLE, QByteArray::from("displayStyle")),
            (VALUE_ROLE, QByteArray::from("value")),
            (VALUE_FLOAT_ROLE, QByteArray::from("valueFloat")),
            (UNIT_ROLE, QByteArray::from("unit")),
            (CRITICALITY_ROLE, QByteArray::from("criticality")),
            (TAGS_ROLE, QByteArray::from("tags")),
            (COMMANDS_ROLE, QByteArray::from("commands")),
            (BUTTON_PROGRESSES_ROLE, QByteArray::from("buttonProgresses")),
        ].into_iter().collect()
    }
}


#[derive(Default, Clone, Serialize)]
struct RowData {
    monitor_id: String,
    value: DataPoint,
    display_options: frontend::DisplayOptions,
    command_datas: Vec<CommandButtonData>,
}