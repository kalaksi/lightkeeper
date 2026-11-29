/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

import QtQuick
import QtQuick.Layouts
import QtQuick.Controls
import QtQuick.Window

import Lightkeeper 1.0

import "../Text"
import "../Button"
import "../Misc"
import ".."
import "../StyleOverride"

Item {
    id: root

    property bool enabledMcp: false
    property string defaultMode: "read_only"
    property string defaultModules: "follow_host"
    property var hostRows: []
    property bool _loadingUi: false

    function loadFromConfig() {
        root._loadingUi = true
        let state = JSON.parse(LK.config.getMcpAccessState())
        root.enabledMcp = !!state.enabled
        root.defaultMode = state.defaultMode || "read_only"
        root.defaultModules = state.defaultModules || "follow_host"
        root.hostRows = (state.hosts || []).map(row => ({
            hostId: row.hostId,
            mode: row.mode || "default",
            modules: row.modules || "default",
            enabledCount: row.enabledCount || 0,
            totalCount: row.totalCount || 0,
            disabledMonitors: row.disabledMonitors || [],
            disabledCommands: row.disabledCommands || [],
            extraMonitors: row.extraMonitors || [],
            extraCommands: row.extraCommands || [],
        }))
        hostFilter.text = ""
        enableMcpBox.checkState = root.enabledMcp ? Qt.Checked : Qt.Unchecked
        defaultModulesCombo.currentIndex = Math.max(0, defaultModulesCombo.indexOfValue(root.defaultModules))
        defaultAccessCombo.currentIndex = Math.max(0, defaultAccessCombo.indexOfValue(root.defaultMode))
        _rebuildHostModel()
        root._loadingUi = false
    }

    function collectStateJson() {
        return JSON.stringify({
            enabled: root.enabledMcp,
            defaultMode: root.defaultMode,
            defaultModules: root.defaultModules,
            hosts: root.hostRows.map(row => ({
                hostId: row.hostId,
                mode: row.mode === "default" ? null : row.mode,
                modules: row.modules === "default" ? null : row.modules,
                enabledCount: row.enabledCount,
                totalCount: row.totalCount,
                disabledMonitors: row.disabledMonitors || [],
                disabledCommands: row.disabledCommands || [],
                extraMonitors: row.extraMonitors || [],
                extraCommands: row.extraCommands || [],
            })),
        })
    }

    function saveToConfig() {
        return LK.config.setMcpAccessState(collectStateJson())
    }

    function _refreshCounts() {
        let refreshed = JSON.parse(LK.config.refreshMcpAccessState(collectStateJson()))
        if (!refreshed.hosts) {
            return
        }
        let byId = {}
        for (let row of refreshed.hosts) {
            byId[row.hostId] = row
        }
        root.hostRows = root.hostRows.map(row => {
            let updated = byId[row.hostId]
            if (!updated) {
                return row
            }
            return Object.assign({}, row, {
                enabledCount: updated.enabledCount || 0,
                totalCount: updated.totalCount || 0,
            })
        })
        _rebuildHostModel()
    }

    function _rebuildHostModel() {
        hostModel.clear()
        let filter = hostFilter.text.trim().toLowerCase()
        for (let row of root.hostRows) {
            if (filter.length > 0 && !row.hostId.toLowerCase().includes(filter)) {
                continue
            }
            hostModel.append({
                hostId: row.hostId,
                mode: row.mode,
                modules: row.modules,
                summary: row.enabledCount + "/" + row.totalCount + " modules enabled",
            })
        }
    }

    function _updateHostRow(hostId, field, value) {
        root.hostRows = root.hostRows.map(row => {
            if (row.hostId !== hostId) {
                return row
            }
            let next = Object.assign({}, row)
            next[field] = value
            return next
        })
        _refreshCounts()
    }

    function _openEffective(hostId) {
        let stateJson = root.collectStateJson()
        effectiveConfigDialog.groupConnectorSettings = ({})
        effectiveConfigDialog.groupMonitorSettings = JSON.parse(
            LK.config.getMcpEffectiveModuleSettings(hostId, stateJson, "monitor"))
        effectiveConfigDialog.groupCommandSettings = JSON.parse(
            LK.config.getMcpEffectiveModuleSettings(hostId, stateJson, "command"))
        effectiveConfigDialog.open()
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: Theme.spacingLoose

        ColumnLayout {
            Layout.fillWidth: true
            spacing: Theme.spacingTight

            Image {
                // Always rasterize the SVG at full logical size * DPR so embedded text stays sharp
                // when PreserveAspectFit scales it down to the dialog width.
                source: "qrc:/main/images/mcp-topology"
                sourceSize.width: 848 * Screen.devicePixelRatio
                sourceSize.height: 160 * Screen.devicePixelRatio
                fillMode: Image.PreserveAspectFit
                smooth: true
                Layout.fillWidth: true
                Layout.preferredHeight: width > 0 ? width * 160 / 848 : 160
            }

            SmallText {
                Layout.fillWidth: true
                text: "lightkeeper-mcp should only have access to mcp.sock on lightkeeper-core, which controls what gets executed on monitored hosts"
                wrapMode: Text.WordWrap
                color: Theme.textColorDark
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: Theme.spacingTight

            CheckBox {
                id: enableMcpBox
                text: "Enable MCP"
                onCheckStateChanged: {
                    if (root._loadingUi) {
                        return
                    }
                    root.enabledMcp = checkState === Qt.Checked
                    _refreshCounts()
                }
            }

            SmallText {
                Layout.fillWidth: true
                text: "Enabling MCP requires a lightkeeper-core restart so it can listen on mcp.sock."
                wrapMode: Text.WordWrap
                color: Theme.textColorDark
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: Theme.spacingNormal
            enabled: root.enabledMcp
            opacity: root.enabledMcp ? 1.0 : 0.45

            Label {
                text: "Modules and access"
                font.bold: true
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Theme.spacingLoose

                Label {
                    text: "Default modules"
                }

                ComboBox {
                    id: defaultModulesCombo
                    Layout.preferredWidth: 220
                    textRole: "label"
                    valueRole: "value"
                    model: ListModel {
                        ListElement { value: "follow_host"; label: "Follow host configuration" }
                        ListElement { value: "none"; label: "None" }
                    }
                    onActivated: {
                        root.defaultModules = currentValue
                        _refreshCounts()
                    }
                }

                Label {
                    text: "Default access"
                }

                ComboBox {
                    id: defaultAccessCombo
                    Layout.preferredWidth: 140
                    textRole: "label"
                    valueRole: "value"
                    model: ListModel {
                        ListElement { value: "off"; label: "None" }
                        ListElement { value: "read_only"; label: "Read" }
                        ListElement { value: "read_write"; label: "Read-write" }
                    }
                    onActivated: {
                        root.defaultMode = currentValue
                        _refreshCounts()
                    }
                }
            }

            SmallText {
                Layout.fillWidth: true
                text: "Access limits will disable modules that would require more access privileges. So commands requiring write-access won't be available with read-access."
                wrapMode: Text.WordWrap
                color: Theme.textColorDark
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: Theme.spacingNormal
            enabled: root.enabledMcp
            opacity: root.enabledMcp ? 1.0 : 0.45

            Label {
                text: "Custom commands"
                font.bold: true
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Theme.spacingNormal

                NormalText {
                    text: "0 custom commands available"
                }

                Button {
                    text: "Manage custom commands..."
                    enabled: false
                }
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: Theme.spacingNormal
            enabled: root.enabledMcp
            opacity: root.enabledMcp ? 1.0 : 0.45

            Label {
                text: "Hosts"
                font.bold: true
            }

            TextField {
                id: hostFilter
                Layout.preferredWidth: 220
                placeholderText: "Filter hosts..."
                onTextChanged: root._rebuildHostModel()
            }

            Frame {
                Layout.fillWidth: true
                Layout.fillHeight: true
                padding: 0

                ColumnLayout {
                    anchors.fill: parent
                    spacing: 0

                    RowLayout {
                        Layout.fillWidth: true
                        Layout.leftMargin: Theme.spacingNormal
                        Layout.rightMargin: Theme.spacingNormal
                        Layout.topMargin: Theme.spacingTight
                        Layout.bottomMargin: Theme.spacingTight

                        Label {
                            text: "Host"
                            font.bold: true
                            Layout.preferredWidth: 160
                        }

                        Label {
                            text: "Access"
                            font.bold: true
                            Layout.preferredWidth: 120
                        }

                        Label {
                            text: "Modules"
                            font.bold: true
                            Layout.preferredWidth: 180
                        }

                        Item {
                            Layout.fillWidth: true
                        }
                    }

                    Rectangle {
                        Layout.fillWidth: true
                        height: 1
                        color: Theme.borderColor
                    }

                    ListView {
                        id: hostList
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        clip: true
                        model: ListModel {
                            id: hostModel
                        }

                        delegate: RowLayout {
                            id: hostRow
                            required property string hostId
                            required property string mode
                            required property string modules
                            required property string summary

                            width: hostList.width
                            height: Math.max(accessCombo.implicitHeight, 28) + Theme.spacingTight
                            spacing: Theme.spacingTight

                            NormalText {
                                text: hostRow.hostId
                                Layout.preferredWidth: 160
                                Layout.minimumWidth: 120
                                Layout.leftMargin: Theme.spacingNormal
                                elide: Text.ElideRight
                            }

                            ComboBox {
                                id: accessCombo
                                Layout.preferredWidth: 120
                                textRole: "label"
                                valueRole: "value"
                                model: ListModel {
                                    ListElement { value: "default"; label: "Default" }
                                    ListElement { value: "off"; label: "None" }
                                    ListElement { value: "read_only"; label: "Read" }
                                    ListElement { value: "read_write"; label: "Read-write" }
                                }
                                Component.onCompleted: currentIndex = Math.max(0, indexOfValue(hostRow.mode))
                                onActivated: root._updateHostRow(hostRow.hostId, "mode", currentValue)
                            }

                            ComboBox {
                                id: modulesCombo
                                Layout.preferredWidth: 180
                                textRole: "label"
                                valueRole: "value"
                                model: ListModel {
                                    ListElement { value: "default"; label: "Default" }
                                    ListElement { value: "follow_host"; label: "Follow host configuration" }
                                    ListElement { value: "none"; label: "None" }
                                }
                                Component.onCompleted: currentIndex = Math.max(0, indexOfValue(hostRow.modules))
                                onActivated: root._updateHostRow(hostRow.hostId, "modules", currentValue)
                            }

                            NormalText {
                                text: hostRow.summary
                                Layout.preferredWidth: 160
                                Layout.fillWidth: true
                                elide: Text.ElideRight
                            }

                            Button {
                                text: "Configure..."
                                enabled: false
                                Layout.preferredWidth: 100
                            }

                            ImageButton {
                                imageSource: "qrc:/main/images/button/search"
                                flatButton: true
                                tooltip: "Show effective configuration"
                                size: accessCombo.implicitHeight
                                Layout.rightMargin: Theme.spacingNormal
                                onClicked: root._openEffective(hostRow.hostId)
                            }
                        }
                    }
                }
            }
        }
    }

    GroupConfigurationDialog {
        id: effectiveConfigDialog
        readOnly: true
        preferProvidedSettings: true
        groupName: ""
        title: "Effective MCP configuration"
        allowModuleAddRemove: false
    }
}
