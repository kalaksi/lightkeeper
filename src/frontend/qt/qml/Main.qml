/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

import QtQuick
import QtQuick.Window
import QtQuick.Controls
import QtQuick.Layouts

import Lightkeeper 1.0

import "./Button"
import "./DetailsView"
import "./Text"
import "js/Parse.js" as Parse
import "js/Test.js" as Test 
import "js/Utils.js" as Utils


ApplicationWindow {
    property int errorCount: 0
    property bool remoteCoreBlocked: false
    property bool usingRemoteCore: false
    property string coreConnectionState: "disconnected"
    property string coreConnectionError: ""
    property string remoteCoreStatus: ""
    property string remoteCoreHostLabel: ""
    property string lastHostId: ""
    property string previousHostId: ""
    property bool licenseReminderShown: false

    // For convenience.
    property DialogHandler dialogHandler: dialogHandlerLoader.item as DialogHandler
    property HostDetails hostDetails: hostDetailsLoader.item as HostDetails

    id: root
    visible: true
    minimumWidth: 1280
    minimumHeight: 840
    width: minimumWidth + 100
    height: minimumHeight
    font.pointSize: Theme.fontSize
    title: "Lightkeeper"

    palette.alternateBase: Theme.alternateBaseColor
    palette.base: Theme.baseColor
    palette.brightText: "#ffffff"
    palette.button: "#31363b"
    palette.buttonText: Theme.textColor
    palette.dark: "#141618"
    palette.highlight: "#3daee9"
    palette.highlightedText: "#fcfcfc"
    palette.light: "#474d54"
    palette.link: "#1d99f3"
    palette.linkVisited: "#9b59b6"
    palette.mid: "#24282b"
    palette.midlight: "#3a4045"
    palette.shadow: "#0f1012"
    palette.text: "#fcfcfc"
    palette.toolTipBase: "#31363b"
    palette.toolTipText: "#fcfcfc"
    palette.window: "#2a2e32"
    palette.windowText: Theme.textColor


    onWidthChanged: {
        hostTable.forceLayout()
    }

    onClosing: function(close) {
        if (LK.config.getPreferences().closeToTray) {
            close.accepted = false
            root.hide()
        }
        else {
            root.quit()
        }
    }


    menuBar: MainMenuBar {
        remoteCoreBlocked: root.remoteCoreBlocked
        usingRemoteCore: root.usingRemoteCore
        coreConnectionState: root.coreConnectionState
        autoRefreshInterval: LK.config.getPreferences().autoRefreshInterval

        onClickedAdd: {
            root.dialogHandler.openNewHostConfig()
        }
        onClickedRemove: {
            let hostId = hostTableModel.getSelectedHostId()
            root.dialogHandler.openConfirmationDialog("Remove host " + hostId + "?", () => {
                LK.config.beginHostConfiguration()
                LK.config.removeHost(hostId)
                LK.config.endHostConfiguration()
                hostTableModel.toggleRow(hostTableModel.selectedRow)
                // LK.hosts retains host data until explicitly removed.
                LK.hosts.removeHost(hostId)
                LK.reload()
            })
        }
        onClickedEdit: {
            LK.config.beginHostConfiguration()
            let hostId = hostTableModel.getSelectedHostId()
            dialogHandler.openHostConfig(hostId)
        }
        onClickedCertificateMonitor: {
            root.dialogHandler.openCertificateMonitor()
        }
        onClickedCoreConnection: {
            root.dialogHandler.openCoreConnection()
        }
        onClickedPreferences: {
            root.dialogHandler.openPreferences()
        }
        onClickedHotkeyHelp: {
            root.dialogHandler.openHotkeyHelp()
        }
        onClickedAlerts: {
            alertDrawer.open = !alertDrawer.open
            if (alertDrawer.open) {
                root.refreshAlerts()
            }
        }
        onClickedAutoRefresh: {
            LK.command.forceInitializeHosts()
        }
        onAutoRefreshIntervalSelected: function(intervalSec) {
            if (!LK.coreWritable) {
                return
            }
            let preferences = LK.config.getPreferences()
            preferences.autoRefreshInterval = intervalSec
            LK.config.setPreferences(preferences)
            LK.reload()
        }
        onFilterChanged: function(searchText) {
            hostTableModel.filter(searchText)
        }

        // Shortcuts are enabled if no host is selected and alert drawer is closed.
        enableShortcuts: !root.remoteCoreBlocked && hostTableModel.selectedRow === -1 && !alertDrawer.open
        enableEditButtons: !root.remoteCoreBlocked && hostTableModel.selectedRow !== -1
    }

    footer: StatusBar {
        id: statusBar
        visible: LK.config.showStatusBar === true
        errorCount: root.errorCount
        jobsLeft: 0
        hostCount: hostTableModel.rowCount
        remoteCoreStatus: root.remoteCoreStatus
    }

    Connections {
        target: LK

        function onCrashed() {
            root.dialogHandler.openConfirmationDialog(
                "A fatal error has occurred. Lightkeeper will reload now.\n"+
                "Logs can provide more information.",
                () => LK.reload(),
                true
            )
        }

        function onCoreConnectionChanged() {
            let wasConnected = root.coreConnectionState === "connected"
            root.refreshRemoteCoreBlocked()
            if (!wasConnected && root.usingRemoteCore && root.coreConnectionState === "connected" &&
                ["Uninitialized", "NoKey", "Locked"].includes(LK.getSecretStoreStatus())) {
                root.dialogHandler.openSecretStoreDialog()
            }
            if (root.coreConnectionState === "failed") {
                let challenge = LK.getCoreHostKeyChallenge()
                if (challenge && challenge.keyId) {
                    root.dialogHandler.openCoreConnection()
                }
            }
        }

        function onRestartRequested() {
            root.dialogHandler.openConfirmationDialog(
                "Lightkeeper will now restart in local mode.",
                () => root.quit(),
                true
            )
        }

        function onSecretStoreActionFinished(error, message) {
            if (error !== "") {
                // SecretStoreDialog shows the error while open.
                root.errorCount += 1;
            }
            else if (message !== "") {
                snackbarContainer.addSnackbar("Info", message)
            }
        }

        function onTimersChanged(hostsSecsLeft, _certsSecsLeft) {
            root.menuBar.nextAutoRefreshIn = hostsSecsLeft
        }

        function onNotificationReceived(title, body) {
            if (LK.config.getPreferences().notificationsTray === true) {
                tray.showMessage(title, body)
            }
        }

        function onReloaded(error, resetHosts) {
            hostTableModel.displayData = LK.hosts.getDisplayData()
            root.menuBar.autoRefreshInterval = LK.config.getPreferences().autoRefreshInterval
            // Rebuild details tables from post-reload state (update() only upserts monitors).
            root.hostDetails.refresh()
            root.refreshRemoteCoreBlocked()

            if (error !== "") {
                root.errorCount += 1;
                snackbarContainer.addSnackbar("Critical", error)
            }
            else {
                // Only the shown host is refreshed right away; other reset hosts wait for user or timer.
                let shownHostId = hostTableModel.getSelectedHostId()
                if (shownHostId === "") {
                    shownHostId = root.hostDetails.hostId
                }
                if (shownHostId !== "") {
                    root.hostDetails.hostId = shownHostId
                    if (resetHosts.includes(shownHostId) || !LK.hosts.isHostInitialized(shownHostId)) {
                        LK.command.initializeHost(shownHostId)
                    }
                }
            }
        }
    }

    Connections {
        target: LK.hosts

        function onHostsReset() {
            hostTableModel.displayData = LK.hosts.getDisplayData()
            root.refreshAlerts()
        }

        function onUpdateReceived(hostId) {
            hostTableModel.updateHostRow(LK.hosts.getHostDisplayData(hostId))
            root.refreshAlerts()

            if (hostId === hostTableModel.getSelectedHostId()) {
                statusBar.jobsLeft = LK.hosts.getPendingCommandCount(hostId) + LK.hosts.getPendingMonitorCount(hostId)
            }

            root.menuBar.refreshProgress = LK.hosts.getPendingMonitorCountTotal() > 0 ? 0 : 100
        }

        function onMonitorStateChanged(hostId, monitorId, newCriticality) {
            // Tray alerts come from NotificationService via LK.notificationReceived.

            // TODO: disabled because a bit buggy
            // hostTable.highlightMonitor(hostId, monitorId, newCriticality)
        }

        function onCommandResultReceived(commandResultJson, invocationId) {
            let commandResult = JSON.parse(commandResultJson)

            if (["Error", "Critical"].includes(commandResult.criticality)) {
                root.errorCount += 1;
            }

            if (commandResult.show_in_notification === true &&
                (commandResult.criticality !== "Normal" || LK.config.showInfoNotifications === false)) {

                if (commandResult.error !== "") {
                    snackbarContainer.addSnackbar(commandResult.criticality, commandResult.error)
                }
                else {
                    snackbarContainer.addSnackbar(commandResult.criticality, commandResult.message)
                }
            }

            LK.command.processCommandResult(invocationId, commandResult.criticality)

            // No need to check if invocation is relevant to specific dialogs. DialogHandler takes care of that.
            root.dialogHandler.updateTextDialog(invocationId, commandResult.message)
            root.dialogHandler.updateCommandOutputDialog(invocationId, commandResult.message, commandResult.error, commandResult.progress)
        }

        function onErrorReceived(criticality, message) {
            root.errorCount += 1;
            if (criticality === "Critical") {
                root.dialogHandler.openErrorDialog(message)
            }
            else {
                snackbarContainer.addSnackbar(criticality, message)
            }
        }

        function onConfirmationRequested(hostId, kind, invocationId, connectorId, message, keyId) {
            if (kind !== "HostKeyNotVerified") {
                return
            }

            let text = message + "\n\n" + keyId

            root.dialogHandler.openConfirmationDialog(
                text,
                () => {
                    LK.command.verifyHostKey(hostId, connectorId, keyId)
                    LK.command.initializeHost(hostId)
                }
            )
        }
    }

    Connections {
        target: LK.command

        function onConfirmationDialogOpened(text, buttonId, hostId, commandId, commandParams) {
            root.dialogHandler.openConfirmationDialog(text, () => LK.command.executeConfirmed(buttonId, hostId, commandId, commandParams))
        }

        function onTextDialogOpened(invocationId) {
            root.dialogHandler.openTextDialog(invocationId)
        }

        function onCommandOutputDialogOpened(title, invocationId) {
            root.dialogHandler.openCommandOutputDialog(invocationId, title)
        }

        function onInputDialogOpened(inputSpecsJson, buttonId, hostId, commandId, commandParams) {
            let inputSpecs = JSON.parse(inputSpecsJson)
            root.dialogHandler.openInput(
                inputSpecs,
                (inputValues) => LK.command.executeConfirmed(buttonId, hostId, commandId, commandParams.concat(inputValues))
            )
        }

        function onError(message) {
            snackbarContainer.addSnackbar("Error", message)
        }
    }

    Connections {
        target: DesktopPortal
        function onOpenFileResponse(token) {
            console.log("************ Received open file response: " + token)
            // TODO
        }

        function onError(message) {
            root.errorCount += 1;
            snackbarContainer.addSnackbar("Critical", message)
        }
    }

    Connections {
        target: LK.metrics

        function onLicenseStatusChanged() {
            let daysLeft = Utils.licenseDaysLeft(LK.metrics.licenseExpiry)
            if (!root.licenseReminderShown && LK.metrics.licenseStatus === "valid" && LK.metrics.licenseExpiry > 0 && daysLeft <= 14) {
                root.licenseReminderShown = true
                snackbarContainer.addSnackbar("Info", `Lightkeeper Pro license expires in ${daysLeft} days.`)
            }
        }
    }

    Connections {
        target: LK.config

        function onHostConfigurationChanged() {
            root.hostDetails.refresh()
        }

        function onError(message) {
            snackbarContainer.addSnackbar("Error", message)
        }
    }

    Component.onCompleted: {
        // Initialize loader components.
        root.hotReload()

        // Starts the thread that receives host state updates in the backend. Also starts metrics if charts are enabled.
        LK.receiveUpdates()

        // Starts the thread that receives portal responses from D-Bus.
        DesktopPortal.receiveResponses()

        LK.config.startUpdateCheck()

        root.refreshAlerts()
        root.refreshRemoteCoreBlocked()

        for (let error of LK.config.checkConfigErrors()) {
            snackbarContainer.addSnackbar("Error", "Configuration error: " + error)
        }

        let coreProfile = LK.config.getCoreConnection()
        if (coreProfile.autoConnect && !LK.isCoreAutoConnectSkipped() && (coreProfile.host || "").trim().length > 0) {
            // Defer so the window can paint before connect starts; UI follows model state updates.
            Qt.callLater(function() {
                LK.connectCore()
            })
        }
        else if (LK.hosts.refresh_hosts_on_start()) {
            LK.command.forceInitializeHosts()
        }
    }

    Loader {
        id: dialogHandlerLoader
        anchors.fill: parent
    }

    Item {
        id: body
        objectName: "body"
        anchors.fill: parent
        property real splitSize: 0.0
        property bool _wasResizing: false
        property bool _animateSplit: true

        SplitView {
            id: mainSplitView
            anchors.fill: parent
            orientation: Qt.Vertical
            enabled: !root.remoteCoreBlocked

            onResizingChanged: {
                if (body._wasResizing && !resizing) {
                    let ratio = hostDetailsLoader.height / body.height
                    // Temporarily disable animation so animation doesn't restart when setting splitSize.
                    body._animateSplit = false
                    body.splitSize = ratio
                    body._animateSplit = true

                    // Save value after finished resizing.
                    if (LK.coreWritable) {
                        LK.config.mainViewSplitRatio = ratio
                    }
                }
                body._wasResizing = resizing
            }

            HostTable {
                id: hostTable
                objectName: "hostTable"
                width: parent.width
                SplitView.fillHeight: true

                model: HostTableModel {
                    id: hostTableModel
                    selectedRow: -1
                    displayData: LK.hosts.getDisplayData()

                    onSelectedRowChanged: {
                        let hostId = hostTableModel.getSelectedHostId()
                        root.hostDetails.hostId = hostId

                        if (hostId !== "" && hostId !== root.lastHostId) {
                            root.previousHostId = root.lastHostId
                            root.lastHostId = hostId
                        }

                        if (hostId !== "") {
                            if (!LK.hosts.isHostInitialized(hostId)) {
                                LK.command.initializeHost(hostId)
                            }
                            statusBar.jobsLeft = LK.hosts.getPendingCommandCount(hostId) +
                                                 LK.hosts.getPendingMonitorCount(hostId)
                        }
                    }

                    onSelectionActivated: {
                        body.splitSize = LK.config.mainViewSplitRatio
                    }

                    onSelectionDeactivated: {
                        body.splitSize = 0.0
                    }
                }
            }

            Loader {
                id: hostDetailsLoader
                visible: body.splitSize > 0.01
                width: parent.width

                SplitView.minimumHeight: 0.1 * body.height
                SplitView.preferredHeight: body.splitSize * body.height
                SplitView.maximumHeight: 0.9 * body.height
            }

            Binding {
                target: hostDetailsLoader.item
                property: "enableShortcuts"
                when: hostDetailsLoader.item !== null
                value: !root.remoteCoreBlocked &&
                       hostDetailsLoader.item.visible &&
                       (root.dialogHandler === null || !root.dialogHandler.preferencesOpen)
            }

            Connections {
                target: hostDetailsLoader.item

                function onMinimizeClicked() {
                    body.splitSize = LK.config.mainViewSplitRatio
                }

                function onMaximizeClicked() {
                    body.splitSize = 1.0
                }

                function onCloseClicked() {
                    hostTableModel.toggleRow(hostTableModel.selectedRow)
                }

                function onCustomCommandsDialogOpened() {
                    root.dialogHandler.openCustomCommandsDialog(hostDetailsLoader.item.hostId)
                }

                function onCategoryConfigDialogOpened(categoryName) {
                    root.dialogHandler.openCategoryConfigDialog(hostDetailsLoader.item.hostId, categoryName)
                }

                function onProLicenseDialogOpened() {
                    root.dialogHandler.openProLicense()
                }
            }
        }

        Item {
            id: remoteCoreOverlay
            anchors.fill: parent
            z: 100
            visible: root.remoteCoreBlocked

            readonly property bool connecting: root.coreConnectionState === "connecting_ssh"
                || root.coreConnectionState === "handshaking"

            Rectangle {
                anchors.fill: parent
                color: "#60000000"

                MouseArea {
                    anchors.fill: parent
                }
            }

            Rectangle {
                anchors.centerIn: parent
                width: Math.min(parent.width - Theme.marginDialog * 2, 440)
                height: overlayColumn.implicitHeight + Theme.spacingLoose * 2
                color: Theme.backgroundColor
                border.color: Theme.borderColor
                border.width: 1
                radius: 6

                ColumnLayout {
                    id: overlayColumn
                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    anchors.margins: Theme.spacingLoose
                    spacing: Theme.spacingNormal

                    NormalText {
                        Layout.fillWidth: true
                        text: remoteCoreOverlay.connecting
                            ? (root.remoteCoreHostLabel !== ""
                                ? "Connecting to remote core " + root.remoteCoreHostLabel + "..."
                                : "Connecting to remote core...")
                            : "Remote core unavailable"
                        horizontalAlignment: Text.AlignHCenter
                        font.bold: !remoteCoreOverlay.connecting
                    }

                    Item {
                        Layout.alignment: Qt.AlignHCenter
                        Layout.preferredWidth: 80
                        Layout.preferredHeight: 80
                        visible: remoteCoreOverlay.connecting

                        WorkingSprite {
                            show: remoteCoreOverlay.connecting
                            text: ""
                        }
                    }

                    NormalText {
                        Layout.fillWidth: true
                        horizontalAlignment: Text.AlignHCenter
                        wrapMode: Text.WordWrap
                        visible: !remoteCoreOverlay.connecting
                        text: root.coreConnectionError !== ""
                            ? root.coreConnectionError
                            : "Connect to remote Lightkeeper core, or restart to use locally."
                    }

                    RowLayout {
                        Layout.alignment: Qt.AlignHCenter
                        spacing: Theme.spacingNormal
                        visible: remoteCoreOverlay.connecting

                        Button {
                            text: "Cancel"
                            onClicked: LK.cancelConnectCore()
                        }
                    }

                    RowLayout {
                        Layout.alignment: Qt.AlignHCenter
                        spacing: Theme.spacingNormal
                        visible: !remoteCoreOverlay.connecting

                        Button {
                            text: "Open connection settings"
                            onClicked: root.dialogHandler.openCoreConnection()
                        }

                        Button {
                            text: root.usingRemoteCore ? "Restart locally" : "Use locally"
                            onClicked: root.dismissRemoteCoreOverlay()
                        }

                        Button {
                            text: "Quit"
                            onClicked: root.quit()
                        }
                    }
                }
            }
        }

        Behavior on splitSize {
            enabled: body._animateSplit
            NumberAnimation {
                duration: Theme.animationDuration
                easing.type: Easing.OutQuad
            }
        }
    }

    SnackbarContainer {
        id: snackbarContainer
        // Above modal dialogs (Preferences etc.), which also live in Overlay.overlay.
        parent: Overlay.overlay
        anchors.fill: parent
        anchors.margins: 20
        z: 1000
    }

    AlertDrawer {
        id: alertDrawer
        anchors.fill: parent
        z: 60
        open: false
        alerts: []

        onCloseRequested: open = false
        onAlertActivated: function(alert) {
            hostTableModel.selectHostById(alert.host_id)
        }
        onProLicenseDialogOpened: root.dialogHandler.openProLicense()
    }

    ImageButton {
        visible: LK.config.isDevBuild()
        imageSource: "qrc:/main/images/button/refresh"
        tooltip: "Hot reload"
        roundButton: true
        onClicked: root.hotReload()
        height: 52
        width: 52
        z: 100
        // Bottom right corner
        anchors.bottom: parent.bottom
        anchors.right: parent.right
        anchors.margins: 20
    }

    Shortcut {
        sequence: StandardKey.Quit
        onActivated: root.quit()
    }

    Shortcut {
        enabled: !root.remoteCoreBlocked && root.previousHostId !== ""
        sequence: "Ctrl+Tab"
        onActivated: hostTableModel.selectHostById(root.previousHostId)
    }

    LightkeeperTray {
        id: tray
        onShowClicked: root.toggleShow()
        onQuitClicked: root.quit()

        criticalCount: LK.hosts.monitorCriticalCount
        errorCount: LK.hosts.monitorErrorCount
        warningCount: LK.hosts.monitorWarningCount
        normalCount: LK.hosts.monitorNormalCount
        nodataCount: LK.hosts.monitorNoDataCount
    }

    function toggleShow() {
        if (root.visible) {
            root.hide()
        }
        else {
            root.show()
        }
    }

    function quit() {
        LK.stop()
        DesktopPortal.stop()
        Qt.quit()
    }

    function refreshRemoteCoreBlocked() {
        root.usingRemoteCore = LK.isUsingRemoteCore()
        root.coreConnectionState = LK.getCoreConnectionState()
        root.coreConnectionError = LK.getCoreConnectionError()
        root.remoteCoreHostLabel = root.formatCoreHostLabel(LK.config.getCoreConnection())

        let connecting = root.coreConnectionState === "connecting_ssh"
            || root.coreConnectionState === "handshaking"
        root.remoteCoreBlocked = connecting
            || root.coreConnectionState === "failed"
            || (root.usingRemoteCore && root.coreConnectionState !== "connected")

        if (root.usingRemoteCore && root.coreConnectionState === "connected") {
            let status = root.remoteCoreHostLabel !== ""
                ? "Connected to remote core " + root.remoteCoreHostLabel
                : "Connected to remote core"
            if (!LK.coreWritable) {
                status += " (read-only config)"
            }
            root.remoteCoreStatus = status
        }
        else {
            root.remoteCoreStatus = ""
        }
        if (root.remoteCoreBlocked) {
            alertDrawer.open = false
        }
    }

    function formatCoreHostLabel(profile) {
        let host = (profile.host || "").trim()
        if (host === "") {
            return ""
        }
        let user = (profile.username || "").trim()
        let port = (profile.port || "").trim()
        let label = user !== "" ? (user + "@" + host) : host
        if (port !== "" && port !== "22") {
            label += ":" + port
        }
        return label
    }

    function dismissRemoteCoreOverlay() {
        let wasRemote = root.usingRemoteCore
        LK.dismissCoreConnection()
        if (!wasRemote && LK.hosts.refresh_hosts_on_start()) {
            LK.command.forceInitializeHosts()
        }
    }

    function refreshAlerts() {
        // Badge state comes from LK.hosts.alertCount / alertCriticality.
        if (!alertDrawer.open) {
            return
        }
        alertDrawer.alerts = Parse.TryParseJson(LK.hosts.getAlerts()) || []
    }

    function hotReload() {
        dialogHandlerLoader.source = ""
        dialogHandlerLoader.active = false
        dialogHandlerLoader.source = "DialogHandler.qml"
        dialogHandlerLoader.active = true

        hostDetailsLoader.setSource("")
        hostDetailsLoader.active = false
        hostDetailsLoader.setSource("DetailsView/HostDetails.qml", {
            hostId: hostTableModel.getSelectedHostId()
        })
        hostDetailsLoader.active = true
    }

    /// For testing.
    function test() {
        return Test.test(root)
    }
}
