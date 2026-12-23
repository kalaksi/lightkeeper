/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

import Lightkeeper 1.0

import ".."
import "../js/Parse.js" as Parse
import "../StyleOverride" as StyleOverride

Item {
    id: root
    property string hostId: ""
    property var _hostDetails: Parse.TryParseJson(LK.hosts.getHostDataJson(hostId))
    property var _categories: []
    property bool _showEmptyCategories: true

    property int columnMinimumWidth: Theme.groupboxMinWidth
    property int columnMaximumWidth: Theme.groupboxMaxWidth
    property int columnMinimumHeight: 450
    property int columnMaximumHeight: 450
    property int columnSpacing: Theme.spacingNormal

    signal customCommandsDialogOpened()
    signal categoryConfigDialogOpened(string categoryName)

    Component.onCompleted: {
        root._categories = []
        root.refresh()
    }

    Connections {
        target: LK.hosts

        function onMonitoringDataReceived(hostId, category, _monitoringDataQv, _invocationId) {
            if (hostId === root.hostId) {
                root.refreshCategory(category)
                customCommandsGroupBox.isBlocked = !LK.hosts.isHostInitialized(root.hostId)
            }
        }
    }

    // ScrollView doesn't have boundsBehavior so this is the workaround.
    Binding {
        target: rootScrollView.contentItem
        property: "boundsBehavior"
        value: Flickable.StopAtBounds
    }

    WorkingSprite {
        visible: root._categories.length === 0
        scale: 1.5
        text: "Connecting..."
    }

    StyleOverride.ScrollView {
        id: rootScrollView
        anchors.fill: parent
        contentWidth: availableWidth
        clip: true

        ScrollBar.vertical: StyleOverride.ScrollBar {
            parent: rootScrollView
            x: rootScrollView.mirrored ? 0 : rootScrollView.width - width
            y: rootScrollView.topPadding
            height: rootScrollView.availableHeight
            policy: ScrollBar.AsNeeded
        }

        GridLayout {
            id: grid
            columns: Math.floor(parent.width / root.columnMinimumWidth)
            columnSpacing: root.columnSpacing

            HostGroupBox {
                id: hostGroupBox
                visible: root._categories.includes("host") && root._hostDetails && root._hostDetails.host
                categoryName: "host"
                hostId: root._hostDetails && root._hostDetails.host ? root._hostDetails.host.name : ""
                status: root._hostDetails && root._hostDetails.status ? root._hostDetails.status : ""
                fqdn: root._hostDetails && root._hostDetails.host ? root._hostDetails.host.fqdn : ""
                ipAddress: root._hostDetails && root._hostDetails.host ? root._hostDetails.host.ip_address : ""

                Layout.minimumWidth: root.columnMinimumWidth
                Layout.maximumWidth: root.columnMaximumWidth
                Layout.preferredWidth: root.columnMinimumWidth +
                                        (rootScrollView.availableWidth % root.columnMinimumWidth / grid.columns) - root.columnSpacing
                Layout.minimumHeight: root.columnMinimumHeight
                Layout.maximumHeight: root.columnMaximumHeight
                Layout.alignment: Qt.AlignTop

                onRefreshClicked: {
                    LK.command.refreshMonitorsOfCategory(root.hostId, hostGroupBox.categoryName)
                    hostGroupBox.refreshProgress = 0
                }

                onConfigClicked: {
                    root.categoryConfigDialogOpened(hostGroupBox.categoryName)
                }
            }

            CustomCommandGroupBox {
                id: customCommandsGroupBox
                hostId: root.hostId
                visible: root.hostId !== ""

                Layout.minimumWidth: root.columnMinimumWidth
                Layout.maximumWidth: root.columnMaximumWidth
                Layout.preferredWidth: root.columnMinimumWidth +
                                        (rootScrollView.availableWidth % root.columnMinimumWidth / grid.columns) - root.columnSpacing
                Layout.minimumHeight: root.columnMinimumHeight
                Layout.maximumHeight: root.columnMaximumHeight
                Layout.alignment: Qt.AlignTop

                onConfigClicked: {
                    root.customCommandsDialogOpened()
                }
            }

            Repeater {
                model: root._categories.filter(category => category !== "host")

                CategoryGroupBox {
                    required property string modelData

                    id: groupBox
                    categoryName: modelData
                    hostId: root.hostId

                    // Link between invocation and command button has to be stored and handled on higher level and not in
                    // e.g. CommandButton or CommandButtonRow since those are not persistent.
                    property var _invocationIdToButton: {}
                    property bool _contentOverflows: false
                    property bool _tall: groupBox.autoExpandEnabled && groupBox._contentOverflows
                    readonly property int _cellHeight: root.columnMinimumHeight
                    readonly property int _tallHeight: 2 * groupBox._cellHeight + root.columnSpacing

                    Layout.minimumWidth: root.columnMinimumWidth
                    Layout.maximumWidth: root.columnMaximumWidth
                    Layout.preferredWidth: root.columnMinimumWidth +
                                            (rootScrollView.availableWidth % root.columnMinimumWidth / grid.columns) - root.columnSpacing
                    Layout.minimumHeight: groupBox._tall ? groupBox._tallHeight : groupBox._cellHeight
                    Layout.maximumHeight: groupBox._tall ? groupBox._tallHeight : groupBox._cellHeight
                    Layout.rowSpan: groupBox._tall ? 2 : 1
                    Layout.alignment: Qt.AlignTop

                    onRefreshClicked: {
                        LK.command.refreshMonitorsOfCategory(root.hostId, groupBox.categoryName)
                        groupBox.refreshProgress = 0
                    }

                    onConfigClicked: {
                        root.categoryConfigDialogOpened(groupBox.categoryName)
                    }

                    Component.onCompleted: {
                        groupBox._invocationIdToButton = {}
                        groupBox.updateContentOverflow()
                    }

                    function updateContentOverflow() {
                        let needed = propertyTable.topMargin + propertyTable.bottomMargin
                        let rows = propertyTable.model.rowCount()
                        for (let row = 0; row < rows; row++) {
                            needed += propertyTable.model.getRowHeight(row)
                        }
                        if (categoryCommands.visible) {
                            needed += categoryCommands.height + Theme.spacingLoose
                        }
                        let available = groupBox._cellHeight - groupBox.label.height
                        groupBox._contentOverflows = needed > available + 66
                    }

                    Connections {
                        target: LK.hosts

                        // Update group box monitor refresh progress and remove block/mask if finished.
                        function onMonitoringDataReceived(hostId, category, monitoringDataQv) {
                            if (hostId === root.hostId && category === groupBox.categoryName) {
                                groupBox.refreshProgress = LK.hosts.getPendingMonitorCountForCategory(root.hostId, category) > 0 ?  0 : 100

                                if (monitoringDataQv !== undefined) {
                                    propertyTable.model.update(monitoringDataQv)
                                }
                                groupBox.updateContentOverflow()
                            }
                        }

                        function onUpdateReceived(hostId) {
                            if (hostId === root.hostId) {
                                let pending = LK.hosts.getPendingMonitorCountForCategory(root.hostId, groupBox.categoryName)
                                if (pending > 0) {
                                    groupBox.refreshProgress = 0
                                }
                                // During host refresh, category might not yet have pending monitor requests until
                                // platform info has been received.
                                else if (LK.hosts.getPendingMonitorCount(hostId) === 0) {
                                    groupBox.refreshProgress = 100
                                }
                            }
                        }

                        // Update command progress. Starts automatic refresh of relevant monitors if finished.
                        function onCommandResultReceived(commandResultJson, invocationId) {
                            if (groupBox._invocationIdToButton[invocationId] !== undefined) {
                                let buttonId = groupBox._invocationIdToButton[invocationId]
                                let progress = LK.hosts.getPendingCommandProgress(invocationId)
                                categoryCommands.updateProgress(buttonId, progress)
                                propertyTable.updateProgress(buttonId, progress)

                                if (progress >= 100) {
                                    let commandResult = JSON.parse(commandResultJson)
                                    LK.command.refreshMonitorsOfCommand(root.hostId, commandResult.command_id)
                                    delete groupBox._invocationIdToButton[invocationId]
                                }
                            }
                        }
                    }

                    Connections {
                        target: LK.command

                        function onHostInitializing(hostId) {
                            if (hostId === root.hostId) {
                                groupBox.refreshProgress = 0
                            }
                        }
                        // Reset command progress to 0.
                        function onCommandExecuted(invocationId, hostId, commandId, category, buttonId) {
                            if (hostId === root.hostId && category === groupBox.categoryName) {
                                groupBox._invocationIdToButton[invocationId] = buttonId
                                categoryCommands.updateProgress(buttonId, 0)
                                propertyTable.updateProgress(buttonId, 0)
                            }
                        }
                    }

                    ColumnLayout {
                        id: column
                        anchors.fill: parent
                        spacing: 0

                        // Category-level command buttons (buttons on top of the category area).
                        CommandButtonRow {
                            id: categoryCommands
                            visible: commands.length > 0
                            size: 34
                            flatButtons: false
                            roundButtons: false
                            commands: LK.command.getCommandsOnLevel(root.hostId, groupBox.categoryName, "", 0).map(JSON.parse)
                            hoverEnabled: !groupBox.isBlocked

                            Layout.alignment: Qt.AlignHCenter
                            Layout.bottomMargin: Theme.spacingLoose

                            onClicked: function(buttonId, commandId, params) {
                                LK.command.execute(buttonId, root.hostId, commandId, params)
                            }
                        }

                        PropertyTable {
                            id: propertyTable
                            category: groupBox.categoryName
                            monitoring_datas: LK.hosts.getCategoryMonitorIds(root.hostId, groupBox.categoryName)
                                                      .map(monitorId => LK.hosts.getMonitoringData(root.hostId, monitorId))
                            command_datas: LK.command.getCategoryCommands(root.hostId, groupBox.categoryName)

                            Layout.fillHeight: true
                            Layout.fillWidth: true

                            onMonitoring_datasChanged: groupBox.updateContentOverflow()
                            onCommand_datasChanged: groupBox.updateContentOverflow()

                            onButtonClicked: function(buttonId, commandId, params) {
                                LK.command.execute(buttonId, root.hostId, commandId, params)
                            }
                        }

                        Connections {
                            target: categoryCommands

                            function onVisibleChanged() {
                                groupBox.updateContentOverflow()
                            }

                            function onHeightChanged() {
                                groupBox.updateContentOverflow()
                            }
                        }
                    }
                }
            }
        }
    }

    function refresh() {
        if (root.hostId !== "") {
            root._hostDetails = Parse.TryParseJson(LK.hosts.getHostDataJson(root.hostId))
            // Clear first so category delegates (and PropertyTables) are recreated.
            root._categories = []
            root._categories = LK.hosts.getCategories(root.hostId, !root._showEmptyCategories)
            customCommandsGroupBox.refresh()
        }
    }

    function refreshCustomCommands() {
        customCommandsGroupBox.refresh()
    }

    function refreshCategory(category) {
        if (root.hostId !== "") {
            if (category === "host") {
                root._hostDetails = Parse.TryParseJson(LK.hosts.getHostDataJson(root.hostId))
            }
            else {
                // TODO: effect on performance if checking categories every time?
                root._categories =  LK.hosts.getCategories(root.hostId, !root._showEmptyCategories)
            }
        }
    }

    function refreshContent() {
        if (root.hostId !== "") {
            LK.command.forceInitializeHost(hostId)
        }
    }

    function activate() {
        // Do nothing.
    }

    function deactivate() {
        // Do nothing.
    }
}
