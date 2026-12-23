/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

import Lightkeeper 1.0

import "../Text"
import "../StyleOverride"


CategoryGroupBox {
    id: root

    property string status: ""
    property string fqdn: ""
    property string ipAddress: ""
    property string _categoryName: "host"
    property int refreshProgress: 100
    property bool blocked: refreshProgress < 100
    // Link between invocation and command button has to be stored and handled on higher level and not in
    // e.g. CommandButton or CommandButtonRow since those are not persistent.
    property var _invocationIdToButton: ({})
    showAutoExpandButton: false

    Connections {
        target: LK.hosts

        // Update group box monitor refresh progress and remove block/mask if finished.
        function onMonitoringDataReceived(hostId, category, monitoringDataQv) {
            if (hostId === root.hostId && category === root.categoryName) {
                root.refreshProgress = LK.hosts.getPendingMonitorCountForCategory(root.hostId, category) > 0 ?  0 : 100
                propertyTable.model.update(monitoringDataQv)
            }
        }

        function onUpdateReceived(hostId) {
            if (hostId === root.hostId) {
                let pending = LK.hosts.getPendingMonitorCountForCategory(root.hostId, root.categoryName)
                if (pending > 0) {
                    root.refreshProgress = 0
                }
                // During host refresh, category might not yet have pending monitor requests until
                // platform info has been received.
                else if (LK.hosts.getPendingMonitorCount(hostId) === 0) {
                    root.refreshProgress = 100
                }
            }
        }

        // Update command progress. Starts automatic refresh of relevant monitors if finished.
        function onCommandResultReceived(commandResultJson, invocationId) {
            if (root._invocationIdToButton[invocationId] !== undefined) {
                let buttonId = root._invocationIdToButton[invocationId]
                let progress = LK.hosts.getPendingCommandProgress(invocationId)
                categoryCommands.updateProgress(buttonId, progress)
                propertyTable.updateProgress(buttonId, progress)

                if (progress >= 100) {
                    let commandResult = JSON.parse(commandResultJson)
                    LK.command.refreshMonitorsOfCommand(root.hostId, commandResult.command_id)
                    delete root._invocationIdToButton[invocationId]
                }
            }
        }
    }

    Connections {
        target: LK.command

        function onHostInitializing(hostId) {
            if (hostId === root.hostId) {
                root.refreshProgress = 0
                propertyTable.monitoring_datas = LK.hosts.getCategoryMonitorIds(root.hostId, root._categoryName)
                    .map(monitorId => LK.hosts.getMonitoringData(root.hostId, monitorId))
                propertyTable.command_datas = LK.command.getCategoryCommands(root.hostId, root._categoryName)
                categoryCommands.commands = LK.command.getCommandsOnLevel(root.hostId, root._categoryName, "", 0)
                    .map(JSON.parse)
            }
        }
        // Reset command progress to 0.
        function onCommandExecuted(invocationId, hostId, commandId, category, buttonId) {
            if (hostId === root.hostId && category === root.categoryName) {
                root._invocationIdToButton[invocationId] = buttonId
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
            commands: LK.command.getCommandsOnLevel(root.hostId, root._categoryName, "", 0).map(JSON.parse)
            hoverEnabled: !root.blocked

            Layout.alignment: Qt.AlignHCenter
            Layout.bottomMargin: Theme.spacingLoose

            onClicked: function(buttonId, commandId, params) {
                LK.command.execute(buttonId, root.hostId, commandId, params)
            }
        }

        Item {
            id: hostDetails

            Layout.preferredHeight: 90
            Layout.preferredWidth: parent.width

            // Background.
            Rectangle {
                x: -(root.width - column.width) / 2
                width: root.width
                height: parent.height
                color: "#50808080"
            }

            Row {
                spacing: 20
                topPadding: 10
                leftPadding: 20
                rightPadding: 0.1 * width

                Image {
                    id: hostIcon
                    anchors.verticalCenter: parent.verticalCenter
                    source: "qrc:/main/images/host/linux"
                    sourceSize.width: 64
                    sourceSize.height: 64
                }

                Column {
                    anchors.verticalCenter: parent.verticalCenter
                    width: 0.7 * parent.width

                    Row {
                        width: parent.width
                        spacing: 0.075 * parent.width

                        Label {
                            width: 0.25 * parent.width
                            lineHeight: 0.6
                            text: "Name"
                        }

                        SmallText {
                            verticalAlignment: Text.AlignVCenter
                            width: 0.35 * parent.width
                            text: root.hostId
                        }
                    }

                    Row {
                        width: parent.width
                        spacing: 0.075 * parent.width

                        Label {
                            width: 0.25 * parent.width
                            lineHeight: 0.6
                            text: "Status"
                        }

                        SmallText {
                            verticalAlignment: Text.AlignVCenter
                            width: 0.35 * parent.width
                            text: root.status
                        }
                    }

                    Row {
                        width: parent.width
                        spacing: 0.075 * parent.width

                        Label {
                            width: 0.25 * parent.width
                            lineHeight: 0.6
                            text: "FQDN"
                        }

                        SmallText {
                            verticalAlignment: Text.AlignVCenter
                            width: 0.35 * parent.width
                            text: root.fqdn
                        }
                    }

                    Row {
                        width: parent.width
                        spacing: 0.075 * parent.width

                        Label {
                            width: 0.25 * parent.width
                            lineHeight: 0.6
                            text: "IP Address"
                        }

                        SmallText {
                            verticalAlignment: Text.AlignVCenter
                            width: 0.35 * parent.width
                            text: root.ipAddress
                        }
                    }
                }
            }
        }

        PropertyTable {
            id: propertyTable
            category: root._categoryName
            monitoring_datas: LK.hosts.getCategoryMonitorIds(root.hostId, root._categoryName)
                                      .map(monitorId => LK.hosts.getMonitoringData(root.hostId, monitorId))
            command_datas: LK.command.getCategoryCommands(root.hostId, root._categoryName)

            Layout.fillHeight: true
            Layout.fillWidth: true

            onButtonClicked: function(buttonId, commandId, params) {
                if (commandId === "_internal-filebrowser-ls") {
                    let path = (params && params.length > 0) ? params[0] : "/"
                    LK.command.listFiles(root.hostId, path)
                } else {
                    LK.command.execute(buttonId, root.hostId, commandId, params)
                }
            }
        }
    }
}