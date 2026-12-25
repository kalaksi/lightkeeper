/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

import QtQuick
import QtQuick.Layouts
import QtQuick.Controls

import Lightkeeper 1.0
import Lighthouse.InfoBalloon 1.0

import "../Text"
import "../Misc"
import "../Button"
import ".."
import "../StyleOverride"

LightkeeperDialog {
    id: root
    property int initialTabIndex: 0
    readonly property int proTabIndex: 3
    property var _preferences: LK.config.getPreferences()
    property bool _loading: true
    readonly property bool coreWritable: LK.coreWritable

    title: "Preferences"
    implicitWidth: 780
    implicitHeight: 820
    standardButtons: Dialog.Ok | Dialog.Cancel

    signal configurationChanged()
    signal secretStoreDialogRequested()

    onOpened: {
        root._preferences = LK.config.getPreferences()
        root._loading = false
        tabBar.currentIndex = root.initialTabIndex
        proTab.loadFromConfig()
        root.standardButton(Dialog.Ok).enabled = root.coreWritable

        Qt.callLater(function() {
            if (textEditorCombo) {
                textEditorCombo._applyPreferences()
            }
            if (secretsBackendCombo) {
                secretsBackendCombo._applyPreferences()
            }
            if (notificationsTab) {
                notificationsTab.loadFromConfig()
            }
            if (mcpTab) {
                mcpTab.loadFromConfig()
            }
        })
    }

    onAccepted: {
        if (!root.coreWritable || !root._savePreferences()) {
            root._loading = false
            Qt.callLater(function() {
                if (!root.visible) {
                    root.open()
                }
            })
            return
        }
        root._loading = true
    }

    onRejected: {
        root._loading = true
    }

    Connections {
        target: LK

        function onCoreConnectionChanged() {
            if (root.visible && LK.isUsingRemoteCore() && LK.getCoreConnectionState() !== "connected") {
                root.reject()
            }
        }
    }

    Connections {
        target: LK.config

        function onShowChartsChanged() {
            showCharts.checkState = LK.config.showCharts ? Qt.Checked : Qt.Unchecked
        }
    }

    Shortcut {
        enabled: root.visible
        sequences: ["Alt+1", "Ctrl+1"]
        onActivated: tabBar.currentIndex = 0
    }

    Shortcut {
        enabled: root.visible
        sequences: ["Alt+2", "Ctrl+2"]
        onActivated: tabBar.currentIndex = 1
    }

    Shortcut {
        enabled: root.visible
        sequences: ["Alt+3", "Ctrl+3"]
        onActivated: tabBar.currentIndex = 2
    }

    Shortcut {
        enabled: root.visible
        sequences: ["Alt+4", "Ctrl+4"]
        onActivated: tabBar.currentIndex = 3
    }

    Shortcut {
        enabled: root.visible
        sequences: ["Alt+5", "Ctrl+5"]
        onActivated: tabBar.currentIndex = 4
    }

    Shortcut {
        enabled: root.visible
        sequences: [StandardKey.NextChild]
        onActivated: tabBar.currentIndex = (tabBar.currentIndex + 1) % tabBar.count
    }

    Shortcut {
        enabled: root.visible
        sequences: [StandardKey.PreviousChild]
        onActivated: tabBar.currentIndex = (tabBar.currentIndex + tabBar.count - 1) % tabBar.count
    }

    Item {
        visible: root._loading
        Layout.fillWidth: true
        Layout.fillHeight: true

        WorkingSprite {
        }
    }

    contentItem: ColumnLayout {
        id: content
        visible: !root._loading
        anchors.fill: parent
        anchors.margins: Theme.marginDialog
        anchors.topMargin: Theme.marginDialogTop
        anchors.bottomMargin: Theme.marginDialogBottom
        spacing: 0

        NormalText {
            visible: !root.coreWritable
            text: "Config is read-only on this connection."
            color: Theme.textColorDark
            Layout.fillWidth: true
            Layout.bottomMargin: Theme.spacingNormal
        }

        TabBar {
            id: tabBar
            currentIndex: 0
            contentHeight: 36

            Layout.fillWidth: true

            background: Item {
                Rectangle {
                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.bottom: parent.bottom
                    height: 1
                    color: Theme.borderColor
                }
            }

            LKTabButton {
                text: "Settings"
                active: tabBar.currentIndex === 0
            }

            LKTabButton {
                text: "Notifications"
                active: tabBar.currentIndex === 1
            }

            LKTabButton {
                text: "MCP"
                active: tabBar.currentIndex === 2
            }

            LKTabButton {
                text: "Lightkeeper Pro"
                active: tabBar.currentIndex === root.proTabIndex
            }

            LKTabButton {
                text: "About"
                active: tabBar.currentIndex === 4
            }
        }

        StackLayout {
            currentIndex: tabBar.currentIndex

            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.topMargin: Theme.spacingLoose

            //
            // "Settings" tab
            //

            ColumnLayout {
                spacing: Theme.spacingLoose

                RowLayout {
                    Layout.fillWidth: true

                    Column {
                        Layout.fillWidth: true
                        Layout.alignment: Qt.AlignVCenter

                        Label {
                            width: parent.width
                            text: "Close to tray"
                        }

                        SmallText {
                            width: parent.width
                            text: ""
                            color: Theme.textColorDark
                            wrapMode: Text.WordWrap
                        }
                    }

                    CheckBox {
                        id: closeToTray
                        checkState: root._preferences.closeToTray ? Qt.Checked : Qt.Unchecked

                        Layout.leftMargin: content.width * 0.30
                    }
                }

                RowLayout {
                    Layout.fillWidth: true

                    Column {
                        Layout.fillWidth: true
                        Layout.alignment: Qt.AlignVCenter

                        Label {
                            width: parent.width
                            text: "Refresh hosts on start"
                        }

                        SmallText {
                            width: parent.width
                            text: "Refresh all hosts on application start"
                            color: Theme.textColorDark
                            wrapMode: Text.WordWrap
                        }
                    }

                    CheckBox {
                        id: refreshHostsOnStart
                        checkState: root._preferences.refreshHostsOnStart ? Qt.Checked : Qt.Unchecked

                        Layout.leftMargin: content.width * 0.30
                    }
                }

                RowLayout {
                    Layout.fillWidth: true

                    Column {
                        Layout.fillWidth: true
                        Layout.alignment: Qt.AlignVCenter

                        Label {
                            width: parent.width
                            text: "Use remote editor"
                        }

                        SmallText {
                            width: parent.width
                            text: "Some commands allow you to edit a remote file. If checked, will launch a terminal for editing " +
                                  "directly on the remote host instead of first downloading a local copy."
                            color: Theme.textColorDark
                            wrapMode: Text.WordWrap
                        }
                    }

                    CheckBox {
                        id: useRemoteEditor
                        checkState: root._preferences.useRemoteEditor ? Qt.Checked : Qt.Unchecked

                        Layout.leftMargin: content.width * 0.30
                    }
                }

                RowLayout {
                    Layout.fillWidth: true
                    visible: useRemoteEditor.checkState === Qt.Checked

                    Label {
                        text: "Remote text editor"

                        Layout.fillWidth: true
                        Layout.alignment: Qt.AlignTop
                    }

                    TextField {
                        id: remoteTextEditor
                        enabled: useRemoteEditor.checkState === Qt.Checked
                        text: root._preferences.remoteTextEditor
                        validator: RegularExpressionValidator {
                            regularExpression: /^[a-zA-Z0-9_\-\.\/\s]+$/
                        }

                        Layout.preferredWidth: content.width * 0.35
                    }
                }

                RowLayout {
                    Layout.fillWidth: true
                    visible: useRemoteEditor.checkState === Qt.Checked

                    Column {
                        Layout.fillWidth: true
                        Layout.alignment: Qt.AlignVCenter

                        Label {

                            width: parent.width
                            text: "Use sudo with remote editor"
                        }

                        SmallText {
                            width: parent.width
                            text: "Use sudo when editing remote files?"
                            color: Theme.textColorDark
                            wrapMode: Text.WordWrap
                        }
                    }

                    CheckBox {
                        id: useSudoRemoteEditor
                        enabled: useRemoteEditor.checkState === Qt.Checked
                        checkState: root._preferences.sudoRemoteEditor ? Qt.Checked : Qt.Unchecked

                        Layout.leftMargin: content.width * 0.30
                    }
                }

                RowLayout {
                    Layout.fillWidth: true
                    spacing: Theme.spacingNormal

                    Column {
                        Layout.fillWidth: true
                        Layout.alignment: Qt.AlignVCenter

                        Label {
                            width: parent.width
                            text: "Secrets backend"
                        }

                        SmallText {
                            width: parent.width
                            text: root._preferences.secretsBackendHelp || ""
                            color: Theme.textColorDark
                            wrapMode: Text.WordWrap
                        }
                    }

                    ImageButton {
                        id: secretsBackendInfoButton
                        imageSource: "qrc:/main/images/alert/info"
                        flatButton: true
                        roundButton: true
                        size: secretsBackendCombo.implicitHeight
                        onClicked: secretsBackendInfoBalloon.toggle()

                        Layout.preferredWidth: size
                        Layout.alignment: Qt.AlignVCenter
                    }

                    InfoBalloon {
                        id: secretsBackendInfoBalloon
                        anchor: secretsBackendInfoButton
                        text: root._preferences.secretsBackendInfo || ""
                        backgroundColor: Theme.backgroundColor
                        borderColor: Theme.borderColor
                        textColor: Theme.textColor
                        contentPadding: Theme.spacingLoose
                        edgeMargin: Theme.spacingNormal
                        placementGap: Theme.spacingTight
                        fontPointSize: Theme.fontSize
                    }

                    ComboBox {
                        id: secretsBackendCombo
                        textRole: "label"
                        valueRole: "backendId"
                        model: ListModel {
                            ListElement { backendId: "keyring"; label: "Desktop keyring" }
                            ListElement { backendId: "plaintext"; label: "plaintext" }
                            ListElement { backendId: "secretsfile"; label: "Lightkeeper" }
                        }
                        delegate: ItemDelegate {
                            required property string label
                            required property string backendId
                            text: label
                            enabled: root._preferences.allowSecretsBackendChoice
                                ? backendId !== "secretsfile"
                                : backendId === "secretsfile"
                        }

                        function _applyPreferences() {
                            let backend = root._preferences.secretsBackend || "keyring"
                            let index = ["keyring", "plaintext", "secretsfile"].indexOf(backend)
                            currentIndex = index >= 0 ? index : 0
                            if (!root._preferences.allowSecretsBackendChoice) {
                                currentIndex = 2
                            }
                        }

                        Component.onCompleted: _applyPreferences()

                        Layout.preferredWidth: content.width * 0.25
                    }

                    ImageButton {
                        visible: secretsBackendCombo.currentValue === "secretsfile"
                        imageSource: "qrc:/main/images/button/configure"
                        size: secretsBackendCombo.implicitHeight
                        flatButton: false
                        tooltip: "Configure secret store"
                        enabled: root.coreWritable
                        onClicked: root.secretStoreDialogRequested()

                        Layout.preferredWidth: secretsBackendCombo.implicitHeight
                        Layout.preferredHeight: secretsBackendCombo.implicitHeight
                        Layout.alignment: Qt.AlignVCenter
                    }
                }

                RowLayout {
                    Layout.fillWidth: true

                    Column {
                        Layout.fillWidth: true
                        Layout.alignment: Qt.AlignVCenter

                        Label {
                            width: parent.width
                            text: "Local text editor"
                        }

                        SmallText {
                            width: parent.width
                            text: root._preferences.textEditorHelp || ""
                            color: Theme.textColorDark
                            wrapMode: Text.WordWrap
                        }
                    }

                    ComboBox {
                        id: textEditorCombo

                        model: ListModel {
                            ListElement { display: "internal"; value: "internal" }
                            ListElement { display: "internal (simple)"; value: "internal-simple" }
                            ListElement { display: "Other..."; value: "other" }
                        }

                        textRole: "display"

                        delegate: ItemDelegate {
                            text: model.display
                            enabled: root._preferences.allowExternalTextEditor || model.value !== "other"
                        }

                        function _getValue(index) {
                            return model.get(index).value
                        }

                        function _determineCurrentIndex() {
                            let textEditor = root._preferences.textEditor || "internal"

                            if (textEditor === "internal") {
                                return 0
                            } else if (textEditor === "internal-simple") {
                                return 1
                            } else {
                                return 2
                            }
                        }

                        function _applyPreferences() {
                            currentIndex = _determineCurrentIndex()
                            if (currentIndex === 2) {
                                if (!root._preferences.allowExternalTextEditor) {
                                    currentIndex = 0
                                } else {
                                    textEditorOther.text = root._preferences.textEditor || ""
                                }
                            }
                        }

                        Component.onCompleted: _applyPreferences()

                        Layout.preferredWidth: content.width * 0.35
                    }
                }

                RowLayout {
                    Layout.fillWidth: true
                    visible: textEditorCombo.currentIndex === 2

                    Item {
                        Layout.fillWidth: true
                    }

                    TextField {
                        id: textEditorOther
                        enabled: root._preferences.allowExternalTextEditor
                        placeholderText: "execute..."
                        validator: RegularExpressionValidator {
                            regularExpression: /^[a-zA-Z0-9_\-\.\/\s]+$/
                        }

                        Layout.preferredWidth: content.width * 0.35
                    }
                }

                RowLayout {
                    Layout.fillWidth: true

                    Column {
                        Layout.fillWidth: true
                        Layout.alignment: Qt.AlignVCenter

                        Label {
                            width: parent.width
                            text: "Terminal"
                        }

                        SmallText {
                            width: parent.width
                            text: root._preferences.terminalHelp || ""
                            color: Theme.textColorDark
                            wrapMode: Text.WordWrap
                        }
                    }

                    TextField {
                        id: terminalAndArgs
                        text: root._preferences.terminal +
                            (root._preferences.terminalArgs.length > 0 ? " " + root._preferences.terminalArgs.join(" ") : "")
                        enabled: root._preferences.allowExternalTerminal
                        validator: RegularExpressionValidator {
                            regularExpression: /^(internal|[a-zA-Z0-9_\-\.\/\s]+)$/
                        }

                        Layout.preferredWidth: content.width * 0.35
                    }
                }

                RowLayout {
                    Layout.fillWidth: true

                    Column {
                        Layout.fillWidth: true
                        Layout.alignment: Qt.AlignVCenter

                        Label {
                            width: parent.width
                            text: "Enable charts (requires restart)"
                        }

                        SmallText {
                            width: parent.width
                            text: 'Downloads <a href="https://github.com/kalaksi/lmserver-dist">Light Metrics Server</a>'
                                + ' for charts and alert history.'
                            textFormat: Text.RichText
                            color: Theme.textColorDark
                            wrapMode: Text.WordWrap
                            onLinkActivated: (link) => Qt.openUrlExternally(link)

                            MouseArea {
                                anchors.fill: parent
                                acceptedButtons: Qt.NoButton
                                cursorShape: parent.hoveredLink ? Qt.PointingHandCursor : Qt.ArrowCursor
                            }
                        }
                    }

                    CheckBox {
                        id: showCharts
                        checkState: root._preferences.showCharts ? Qt.Checked : Qt.Unchecked

                        Layout.leftMargin: content.width * 0.30
                    }
                }

                // Spacer
                Item {
                    Layout.fillHeight: true
                }
            }

            //
            // "Notifications" tab
            //

            PreferencesNotificationsTab {
                id: notificationsTab
                coreWritable: root.coreWritable
            }

            //
            // "MCP" tab
            //

            PreferencesMcpTab {
                id: mcpTab
            }

            //
            // "Lightkeeper Pro" tab
            //

            PreferencesProTab {
                id: proTab
                coreWritable: root.coreWritable
            }

            //
            // "About" tab
            //

            ColumnLayout {
                spacing: Theme.spacingNormal

                BigText {
                    text: "Lightkeeper"
                    Layout.alignment: Qt.AlignHCenter
                }

                NormalText {
                    text: "Version " + LK.config.getVersion()
                    Layout.alignment: Qt.AlignHCenter
                }

                SmallText {
                    visible: LK.config.updateAvailable
                    text: "Update available: " + LK.config.latestReleaseVersion
                    color: Theme.textColorDark
                    font.bold: true
                    horizontalAlignment: Text.AlignHCenter
                    Layout.fillWidth: true
                }

                SmallText {
                    text: "A customizable server management tool for maintaining servers over SSH."
                    color: Theme.textColorDark
                    wrapMode: Text.WordWrap
                    horizontalAlignment: Text.AlignHCenter

                    Layout.fillWidth: true
                    Layout.topMargin: Theme.spacingLoose
                    Layout.leftMargin: Theme.spacingLoose
                    Layout.rightMargin: Theme.spacingLoose
                }

                SmallText {
                    text: "© 2023 kalaksi@users.noreply.github.com"
                    color: Theme.textColorDark
                    horizontalAlignment: Text.AlignHCenter

                    Layout.fillWidth: true
                    Layout.topMargin: Theme.spacingLoose
                }

                SmallText {
                    text: "Licensed under GNU Affero General Public License 3 or later."
                    color: Theme.textColorDark
                    horizontalAlignment: Text.AlignHCenter

                    Layout.fillWidth: true
                }

                SmallText {
                    text: "Alternative licensing is available. Please get in touch if your organization requires a different license."
                    color: Theme.textColorDark
                    wrapMode: Text.WordWrap
                    horizontalAlignment: Text.AlignHCenter

                    Layout.fillWidth: true
                    Layout.leftMargin: Theme.spacingLoose
                    Layout.rightMargin: Theme.spacingLoose
                }

                NormalText {
                    text: '<a href="https://github.com/kalaksi/lightkeeper">https://github.com/kalaksi/lightkeeper</a>'
                    textFormat: Text.RichText
                    horizontalAlignment: Text.AlignHCenter
                    Layout.fillWidth: true
                    Layout.topMargin: Theme.spacingNormal
                    onLinkActivated: (link) => Qt.openUrlExternally(link)

                    MouseArea {
                        anchors.fill: parent
                        acceptedButtons: Qt.NoButton
                        cursorShape: parent.hoveredLink ? Qt.PointingHandCursor : Qt.ArrowCursor
                    }
                }

                Item {
                    Layout.fillHeight: true
                }

                RowLayout {
                    spacing: Theme.spacingNormal
                    Layout.alignment: Qt.AlignHCenter
                    Layout.bottomMargin: Theme.spacingLoose

                    Image {
                        source: "qrc:/main/images/whitebark-logo"
                        sourceSize.width: 44
                        sourceSize.height: 44
                        Layout.preferredWidth: 44
                        Layout.preferredHeight: 44
                        Layout.alignment: Qt.AlignVCenter
                    }

                    NormalText {
                        text: '<a href="https://whitebark.dev/donate">Whitebark.dev</a>'
                        textFormat: Text.RichText
                        Layout.alignment: Qt.AlignVCenter
                        onLinkActivated: (link) => Qt.openUrlExternally(link)

                        MouseArea {
                            anchors.fill: parent
                            acceptedButtons: Qt.NoButton
                            cursorShape: parent.hoveredLink ? Qt.PointingHandCursor : Qt.ArrowCursor
                        }
                    }
                }
            }
        }
    }

    Button {
        id: applyAndTestButton
        parent: root.footer
        z: 1
        text: "Apply && Test"
        display: AbstractButton.TextBesideIcon
        icon.source: "qrc:/main/images/button/document-send"
        icon.width: 22
        icon.height: 22
        visible: !root._loading && tabBar.currentIndex === 1
        enabled: notificationsTab.notificationsOn && notificationsTab.canTest && root.coreWritable
        opacity: Theme.opacity(enabled)
        height: root.standardButton(Dialog.Ok) ? root.standardButton(Dialog.Ok).height : implicitHeight
        anchors.left: parent.left
        anchors.leftMargin: parent.leftPadding
        anchors.verticalCenter: parent.verticalCenter
        onClicked: {
            if (root.coreWritable && root._savePreferences()) {
                notificationsTab.loadFromConfig()
                LK.testNotification()
            }
        }
    }

    function _savePreferences() {
        let newPreferences = {
            refreshHostsOnStart: refreshHostsOnStart.checkState === Qt.Checked,
            useRemoteEditor: useRemoteEditor.checkState === Qt.Checked,
            remoteTextEditor: remoteTextEditor.text,
            sudoRemoteEditor: useSudoRemoteEditor.checkState === Qt.Checked,
            textEditor: (() => {
                let value = textEditorCombo._getValue(textEditorCombo.currentIndex)
                return value === "other" ? (textEditorOther.text || "internal") : value
            })(),
            terminal: terminalAndArgs.text.split(" ")[0],
            terminalArgs: terminalAndArgs.text.split(" ").slice(1).join(" "),
            secretsBackend: secretsBackendCombo.currentValue || root._preferences.secretsBackend || "keyring",
            showStatusBar: root._preferences.showStatusBar,
            showCharts: showCharts.checkState === Qt.Checked,
            closeToTray: closeToTray.checkState === Qt.Checked,
        }
        newPreferences = notificationsTab.applyToPreferences(newPreferences)

        // Apply MCP into in-memory config first; setPreferences persists both in one write.
        if (mcpTab && !mcpTab.saveToConfig()) {
            return false
        }

        LK.config.setPreferences(newPreferences)
        root._preferences = LK.config.getPreferences()
        root.configurationChanged()
        return true
    }
}
