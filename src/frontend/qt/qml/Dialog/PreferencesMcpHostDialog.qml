/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

import Lightkeeper 1.0

import "../Text"
import "../Button"
import ".."
import "../StyleOverride"

LightkeeperDialog {
    id: root

    property string hostId: ""
    property string defaultMode: "read_only"
    property string defaultModules: "follow_host"
    property var prefsState: ({})
    property string mode: "default"
    property string modules: "default"
    property var disabledMonitors: []
    property var disabledCommands: []
    property var extraMonitors: []
    property var extraCommands: []
    property var _monitors: []
    property var _commands: []
    property var _addMonitors: []
    property var _addCommands: []
    property int _enabledCount: 0
    property int _totalCount: 0
    property int _buttonSize: 26
    property int _nameColWidth: 220
    property int _tagColWidth: 110
    property int _accessColWidth: 100

    title: "MCP host overrides for " + root.hostId
    implicitWidth: 640
    implicitHeight: 700
    standardButtons: Dialog.Ok | Dialog.Cancel
    signal acceptedOverride(var overrideRow)

    onOpened: {
        root._rebuildAccessModel()
        root._rebuildModulesModel()
        accessCombo.currentIndex = Math.max(0, accessCombo.indexOfValue(root.mode))
        modulesCombo.currentIndex = Math.max(0, modulesCombo.indexOfValue(root.modules))
        root.refreshEditor()
        root.standardButton(Dialog.Ok).enabled = LK.coreWritable
    }

    onAccepted: {
        if (!LK.coreWritable) {
            return
        }
        root.acceptedOverride({
            hostId: root.hostId,
            mode: root.mode,
            modules: root.modules,
            disabledMonitors: root.disabledMonitors,
            disabledCommands: root.disabledCommands,
            extraMonitors: root.extraMonitors,
            extraCommands: root.extraCommands,
            enabledCount: root._enabledCount,
            totalCount: root._totalCount,
        })
    }

    Binding {
        target: scrollView.contentItem
        property: "boundsBehavior"
        value: Flickable.StopAtBounds
    }

    contentItem: ColumnLayout {
        anchors.fill: parent
        anchors.margins: Theme.marginDialog
        anchors.topMargin: Theme.marginDialogTop
        anchors.bottomMargin: Theme.marginDialogBottom
        spacing: Theme.spacingNormal

        SmallText {
            Layout.fillWidth: true
            text: "Most hosts use the global MCP defaults. Change only if this host must differ."
            wrapMode: Text.WordWrap
            color: Theme.textColorDark
        }

        RowLayout {
            Layout.fillWidth: true

            Label {
                text: "Access"
                Layout.preferredWidth: 100
            }

            ComboBox {
                id: accessCombo
                Layout.fillWidth: true
                textRole: "label"
                valueRole: "value"
                model: ListModel { id: accessModel }
                onActivated: {
                    root.mode = currentValue
                    root.refreshEditor()
                }
            }
        }

        RowLayout {
            Layout.fillWidth: true

            Label {
                text: "Modules"
                Layout.preferredWidth: 100
            }

            ComboBox {
                id: modulesCombo
                Layout.fillWidth: true
                textRole: "label"
                valueRole: "value"
                model: ListModel { id: modulesModel }
                onActivated: {
                    root.modules = currentValue
                    root.refreshEditor()
                }
            }
        }

        SmallText {
            Layout.fillWidth: true
            text: "Exposed to MCP: " + root._enabledCount + "/" + root._totalCount
            color: Theme.textColorDark
        }

        ScrollView {
            id: scrollView
            Layout.fillWidth: true
            Layout.fillHeight: true
            contentWidth: availableWidth
            clip: true
            ScrollBar.vertical.policy: ScrollBar.AlwaysOn

            ColumnLayout {
                width: scrollView.availableWidth - Theme.marginScrollbar
                spacing: Theme.spacingTight

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Theme.spacingTight

                    RowLayout {
                        Layout.fillWidth: true

                        BigText {
                            topPadding: Theme.spacingLoose
                            text: "Monitors"
                            Layout.fillWidth: true
                        }

                        ImageButton {
                            imageSource: "qrc:/main/images/button/add"
                            flatButton: true
                            roundButton: false
                            tooltip: "Add monitor"
                            size: root._buttonSize
                            Layout.alignment: Qt.AlignBottom
                            onClicked: root._openAddDialog(true)
                        }
                    }

                    OptionalText {
                        visible: root._monitors.length === 0
                        placeholder: "No monitor modules"
                        text: ""
                        Layout.leftMargin: Theme.commonIndent
                    }

                    Repeater {
                        model: root._monitors
                        delegate: moduleRowComponent
                    }
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Theme.spacingTight

                    RowLayout {
                        Layout.fillWidth: true

                        BigText {
                            topPadding: Theme.spacingLoose
                            text: "Commands"
                            Layout.fillWidth: true
                        }

                        ImageButton {
                            imageSource: "qrc:/main/images/button/add"
                            flatButton: true
                            roundButton: false
                            tooltip: "Add command"
                            size: root._buttonSize
                            Layout.alignment: Qt.AlignBottom
                            onClicked: root._openAddDialog(false)
                        }
                    }

                    OptionalText {
                        visible: root._commands.length === 0
                        placeholder: "No command modules"
                        text: ""
                        Layout.leftMargin: Theme.commonIndent
                    }

                    Repeater {
                        model: root._commands
                        delegate: moduleRowComponent
                    }
                }
            }
        }

        Button {
            text: "Reset to default"
            Layout.alignment: Qt.AlignLeft
            onClicked: {
                root.mode = "default"
                root.modules = "default"
                root.disabledMonitors = []
                root.disabledCommands = []
                root.extraMonitors = []
                root.extraCommands = []
                accessCombo.currentIndex = Math.max(0, accessCombo.indexOfValue("default"))
                modulesCombo.currentIndex = Math.max(0, modulesCombo.indexOfValue("default"))
                root.refreshEditor()
            }
        }
    }

    Component {
        id: moduleRowComponent

        Column {
            // modelData includes isMonitor from refreshEditor().
            property var moduleData: modelData
            Layout.fillWidth: true
            Layout.leftMargin: Theme.commonIndent
            opacity: moduleData.enabled && !moduleData.blockedReason ? 1.0 : 0.45

            RowHighlight {
                width: parent.width
                height: moduleRow.height

                onClicked: {
                    descriptionText.text = descriptionText.text !== ""
                        ? ""
                        : LK.config.getModuleDescription(moduleData.id)
                }

                Column {
                    id: moduleRow
                    width: parent.width

                    RowLayout {
                        width: parent.width
                        spacing: Theme.spacingTight

                        NormalText {
                            text: moduleData.id || ""
                            elide: Text.ElideRight
                            Layout.preferredWidth: root._nameColWidth
                            Layout.maximumWidth: root._nameColWidth
                            Layout.alignment: Qt.AlignVCenter
                        }

                        Item {
                            Layout.preferredWidth: root._tagColWidth
                            Layout.maximumWidth: root._tagColWidth
                            Layout.alignment: Qt.AlignVCenter
                            implicitHeight: tagRow.height

                            Row {
                                id: tagRow
                                anchors.verticalCenter: parent.verticalCenter
                                spacing: Theme.spacingTight

                                PillText {
                                    visible: !!moduleData.sudo
                                    text: "sudo"
                                    pillColor: Theme.colorForCriticality("Info")
                                    tooltip: "may require sudo for root privileges"
                                }

                                PillText {
                                    visible: !!moduleData.sensitive
                                    text: "Sensitive?"
                                    tooltip: "May contain sensitive information such as secrets"
                                }
                            }
                        }

                        Item {
                            Layout.preferredWidth: 44
                            Layout.alignment: Qt.AlignVCenter

                            SmallText {
                                anchors.verticalCenter: parent.verticalCenter
                                visible: moduleData.source === "extra"
                                text: "added"
                                color: Theme.textColorDark
                            }
                        }

                        SmallText {
                            text: root._accessRequirementLabel(moduleData.access)
                            color: Theme.textColorDark
                            Layout.preferredWidth: root._accessColWidth
                            Layout.alignment: Qt.AlignVCenter
                        }

                        Item {
                            Layout.fillWidth: true
                        }

                        ImageButton {
                            imageSource: "qrc:/main/images/button/cancel"
                            flatButton: true
                            roundButton: false
                            tooltip: moduleData.enabled ? "Disable" : "Enable"
                            size: root._buttonSize
                            Layout.alignment: Qt.AlignVCenter
                            onClicked: root._toggleDisabled(
                                moduleData.id, !!moduleData.isMonitor, moduleData.enabled)
                        }

                        Item {
                            Layout.preferredWidth: root._buttonSize
                            Layout.preferredHeight: root._buttonSize
                            Layout.alignment: Qt.AlignVCenter

                            ImageButton {
                                anchors.centerIn: parent
                                visible: moduleData.source === "extra"
                                imageSource: "qrc:/main/images/button/delete"
                                flatButton: true
                                roundButton: false
                                tooltip: "Remove added module"
                                size: root._buttonSize
                                onClicked: root._removeExtra(moduleData.id, !!moduleData.isMonitor)
                            }
                        }
                    }

                    SmallText {
                        id: descriptionText
                        visible: text !== ""
                        text: ""
                        color: Theme.textColorDark
                    }
                }
            }
        }
    }

    InputDialog {
        id: addDialog
        width: 500
        height: 200
        property bool addingMonitor: true
        inputSpecs: [{
            label: "Module",
            field_type: "Option",
            options: [],
            option_descriptions: []
        }]
        onInputValuesGiven: function(inputValues) {
            let moduleId = inputValues[0]
            if (addingMonitor) {
                if (root.extraMonitors.indexOf(moduleId) < 0) {
                    root.extraMonitors = root.extraMonitors.concat([moduleId])
                }
                root.disabledMonitors = root.disabledMonitors.filter((id) => id !== moduleId)
            }
            else {
                if (root.extraCommands.indexOf(moduleId) < 0) {
                    root.extraCommands = root.extraCommands.concat([moduleId])
                }
                root.disabledCommands = root.disabledCommands.filter((id) => id !== moduleId)
            }
            root.refreshEditor()
        }
    }

    function refreshEditor() {
        let flickable = scrollView.contentItem
        let oldContentY = flickable ? flickable.contentY : 0

        let editor = JSON.parse(
            LK.config.getMcpHostEditorModules(root.hostId, JSON.stringify(root._draftPrefsState())))
        root._monitors = (editor.monitors || []).map((row) => Object.assign({ isMonitor: true }, row))
        root._commands = (editor.commands || []).map((row) => Object.assign({ isMonitor: false }, row))
        root._addMonitors = editor.addMonitors || []
        root._addCommands = editor.addCommands || []
        root._enabledCount = editor.enabledCount || 0
        root._totalCount = editor.totalCount || 0

        // Model reassignment recreates Repeater delegates and drops scroll; restore after layout.
        Qt.callLater(() => {
            if (!flickable) {
                return
            }
            let maxY = Math.max(0, flickable.contentHeight - flickable.height)
            flickable.contentY = Math.min(oldContentY, maxY)
        })
    }

    function _draftHostRow() {
        return {
            hostId: root.hostId,
            mode: root.mode === "default" ? null : root.mode,
            modules: root.modules === "default" ? null : root.modules,
            disabledMonitors: root.disabledMonitors,
            disabledCommands: root.disabledCommands,
            extraMonitors: root.extraMonitors,
            extraCommands: root.extraCommands,
        }
    }

    function _draftPrefsState() {
        let state = Object.assign({}, root.prefsState)
        let found = false
        state.hosts = (state.hosts || []).map((row) => {
            if (row.hostId !== root.hostId) {
                return row
            }
            found = true
            return root._draftHostRow()
        })
        if (!found) {
            state.hosts = (state.hosts || []).concat([root._draftHostRow()])
        }
        return state
    }

    function _toggleDisabled(moduleId, isMonitor, currentlyEnabled) {
        if (isMonitor) {
            if (currentlyEnabled) {
                if (root.disabledMonitors.indexOf(moduleId) < 0) {
                    root.disabledMonitors = root.disabledMonitors.concat([moduleId])
                }
            }
            else {
                root.disabledMonitors = root.disabledMonitors.filter((id) => id !== moduleId)
            }
        }
        else if (currentlyEnabled) {
            if (root.disabledCommands.indexOf(moduleId) < 0) {
                root.disabledCommands = root.disabledCommands.concat([moduleId])
            }
        }
        else {
            root.disabledCommands = root.disabledCommands.filter((id) => id !== moduleId)
        }
        root.refreshEditor()
    }

    function _removeExtra(moduleId, isMonitor) {
        if (isMonitor) {
            root.extraMonitors = root.extraMonitors.filter((id) => id !== moduleId)
            root.disabledMonitors = root.disabledMonitors.filter((id) => id !== moduleId)
        }
        else {
            root.extraCommands = root.extraCommands.filter((id) => id !== moduleId)
            root.disabledCommands = root.disabledCommands.filter((id) => id !== moduleId)
        }
        root.refreshEditor()
    }

    function _openAddDialog(isMonitor) {
        let candidates = isMonitor ? root._addMonitors : root._addCommands
        if (candidates.length === 0) {
            return
        }
        addDialog.addingMonitor = isMonitor
        addDialog.inputSpecs = [{
            label: isMonitor ? "Monitor module" : "Command module",
            field_type: "Option",
            options: candidates,
            option_descriptions: candidates.map((id) => LK.config.getModuleDescription(id))
        }]
        addDialog.open()
    }

    function _accessRequirementLabel(access) {
        if (access === "read") {
            return "Read access"
        }
        if (access === "write") {
            return "Write access"
        }
        if (access === "delete") {
            return "Delete access"
        }
        return access ? (access + " access") : ""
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

    function _rebuildAccessModel() {
        accessModel.clear()
        accessModel.append({
            value: "default",
            label: "Default (" + root._accessChoiceLabel(root.defaultMode) + ")",
        })
        accessModel.append({ value: "off", label: "None" })
        accessModel.append({ value: "read_only", label: "Read" })
        accessModel.append({ value: "read_write", label: "Read-write" })
    }

    function _rebuildModulesModel() {
        modulesModel.clear()
        modulesModel.append({
            value: "default",
            label: "Default (" + root._modulesChoiceLabel(root.defaultModules) + ")",
        })
        modulesModel.append({ value: "follow_host", label: "Follow host configuration" })
        modulesModel.append({ value: "none", label: "None" })
    }
}
