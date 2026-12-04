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
    property bool _showHostSummary: hostFrame.width >= 760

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
        _rebuildHostComboModels()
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

    function _applyHostOverride(overrideRow) {
        root.hostRows = root.hostRows.map(row => {
            if (row.hostId !== overrideRow.hostId) {
                return row
            }
            return {
                hostId: overrideRow.hostId,
                mode: overrideRow.mode || "default",
                modules: overrideRow.modules || "default",
                enabledCount: overrideRow.enabledCount || 0,
                totalCount: overrideRow.totalCount || 0,
                disabledMonitors: overrideRow.disabledMonitors || [],
                disabledCommands: overrideRow.disabledCommands || [],
                extraMonitors: overrideRow.extraMonitors || [],
                extraCommands: overrideRow.extraCommands || [],
            }
        })
        _refreshCounts()
    }

    function _scrollHostList(deltaY) {
        let maxY = Math.max(0, hostList.contentHeight - hostList.height)
        hostList.contentY = Math.max(0, Math.min(maxY, hostList.contentY - deltaY))
    }

    function _openConfigure(hostId) {
        let row = root.hostRows.find((item) => item.hostId === hostId)
        if (!row) {
            return
        }
        hostDialog.hostId = hostId
        hostDialog.defaultMode = root.defaultMode
        hostDialog.defaultModules = root.defaultModules
        hostDialog.prefsState = JSON.parse(root.collectStateJson())
        hostDialog.mode = row.mode
        hostDialog.modules = row.modules
        hostDialog.disabledMonitors = (row.disabledMonitors || []).slice()
        hostDialog.disabledCommands = (row.disabledCommands || []).slice()
        hostDialog.extraMonitors = (row.extraMonitors || []).slice()
        hostDialog.extraCommands = (row.extraCommands || []).slice()
        hostDialog.open()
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

    function _accessChoiceLabel(value) {
        if (value === "off") {
            return "None"
        }
        if (value === "read_only") {
            return "Read"
        }
        if (value === "read_write") {
            return "Read-write"
        }
        return value
    }

    function _modulesChoiceLabel(value) {
        if (value === "follow_host") {
            return "Follow host configuration"
        }
        if (value === "none") {
            return "None"
        }
        return value
    }

    function _rebuildHostComboModels() {
        hostAccessModel.clear()
        hostAccessModel.append({
            value: "default",
            label: "Default (" + root._accessChoiceLabel(root.defaultMode) + ")",
        })
        hostAccessModel.append({ value: "off", label: "None" })
        hostAccessModel.append({ value: "read_only", label: "Read" })
        hostAccessModel.append({ value: "read_write", label: "Read-write" })

        hostModulesModel.clear()
        hostModulesModel.append({
            value: "default",
            label: "Default (" + root._modulesChoiceLabel(root.defaultModules) + ")",
        })
        hostModulesModel.append({ value: "follow_host", label: "Follow host configuration" })
        hostModulesModel.append({ value: "none", label: "None" })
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
                text: "lightkeeper-mcp should ideally use a separate SSH account that only has access to mcp.sock "
                    + "(and not core.sock). Lightkeeper Core can then fully control what operations are allowed. "
                    + 'See <a href="https://github.com/kalaksi/lightkeeper/blob/master/doc/lightkeeper-mcp.md">'
                    + "setup guide</a>."
                textFormat: Text.RichText
                wrapMode: Text.WordWrap
                color: Theme.textColorDark
                onLinkActivated: (link) => Qt.openUrlExternally(link)

                MouseArea {
                    anchors.fill: parent
                    acceptedButtons: Qt.NoButton
                    cursorShape: parent.hoveredLink ? Qt.PointingHandCursor : Qt.ArrowCursor
                }
            }

        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: Theme.spacingTight

            RowLayout {
                Layout.fillWidth: true
                spacing: Theme.spacingNormal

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

                Item {
                    Layout.fillWidth: true
                }

                Button {
                    text: "Copy client config..."
                    enabled: root.enabledMcp
                    opacity: root.enabledMcp ? 1.0 : 0.45
                    onClicked: clientConfigDialog.open()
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
                        root._rebuildHostComboModels()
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
                        root._rebuildHostComboModels()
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
            visible: false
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
                Layout.fillWidth: true
                Layout.preferredWidth: 220
                placeholderText: "Filter hosts..."
                onTextChanged: root._rebuildHostModel()
            }

            Frame {
                id: hostFrame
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
                            Layout.preferredWidth: 140
                            Layout.minimumWidth: 100
                        }

                        Label {
                            text: "Access"
                            font.bold: true
                            Layout.preferredWidth: 130
                            Layout.minimumWidth: 120
                        }

                        Label {
                            text: "Modules"
                            font.bold: true
                            Layout.fillWidth: true
                            Layout.minimumWidth: 180
                        }

                        Label {
                            visible: root._showHostSummary
                            text: "Summary"
                            font.bold: true
                            Layout.preferredWidth: 160
                            Layout.minimumWidth: 120
                        }

                        Item {
                            Layout.preferredWidth: 100 + Theme.spacingTight + 28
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
                        boundsBehavior: Flickable.StopAtBounds
                        ScrollBar.vertical: ScrollBar {
                            policy: ScrollBar.AsNeeded
                            fadeWhenIdle: false
                        }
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
                                Layout.preferredWidth: 140
                                Layout.minimumWidth: 100
                                Layout.leftMargin: Theme.spacingNormal
                                elide: Text.ElideRight
                            }

                            ComboBox {
                                id: accessCombo
                                Layout.preferredWidth: 130
                                Layout.minimumWidth: 120
                                textRole: "label"
                                valueRole: "value"
                                wheelEnabled: false
                                model: hostAccessModel
                                Component.onCompleted: currentIndex = Math.max(0, indexOfValue(hostRow.mode))
                                onActivated: root._updateHostRow(hostRow.hostId, "mode", currentValue)
                            }

                            ComboBox {
                                id: modulesCombo
                                Layout.fillWidth: true
                                Layout.minimumWidth: 180
                                textRole: "label"
                                valueRole: "value"
                                wheelEnabled: false
                                model: hostModulesModel
                                Component.onCompleted: currentIndex = Math.max(0, indexOfValue(hostRow.modules))
                                onActivated: root._updateHostRow(hostRow.hostId, "modules", currentValue)
                            }

                            NormalText {
                                visible: root._showHostSummary
                                text: hostRow.summary
                                Layout.preferredWidth: 160
                                Layout.minimumWidth: 120
                                elide: Text.ElideRight
                            }

                            Button {
                                text: "Configure..."
                                Layout.preferredWidth: 100
                                onClicked: root._openConfigure(hostRow.hostId)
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

    ListModel {
        id: hostAccessModel
    }

    ListModel {
        id: hostModulesModel
    }

    PreferencesMcpHostDialog {
        id: hostDialog
        onAcceptedOverride: function(overrideRow) {
            root._applyHostOverride(overrideRow)
        }
    }

    PreferencesMcpClientConfigDialog {
        id: clientConfigDialog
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
