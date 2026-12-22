/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

import Lightkeeper 1.0

import "Misc"
import "Button"
import "StyleOverride"


ToolBar {
    id: root
    property bool enableShortcuts: false
    property bool enableEditButtons: false
    property bool remoteCoreBlocked: false
    property bool usingRemoteCore: false
    property string coreConnectionState: "disconnected"
    property int refreshProgress: 100
    property alias autoRefreshInterval: autoRefreshButton.autoRefreshInterval
    property alias nextAutoRefreshIn: autoRefreshButton.nextAutoRefreshIn
    property int iconSize: 24
    readonly property int alertCount: LK.hosts.alertCount
    readonly property string alertCriticality: LK.hosts.alertCriticality
    readonly property int certAlertCount: LK.hosts.certAlertCount
    readonly property string certAlertCriticality: LK.hosts.certAlertCriticality

    readonly property string coreButtonIcon: {
        if (root.usingRemoteCore
            && root.coreConnectionState !== "connected"
            && root.coreConnectionState !== "connecting_ssh"
            && root.coreConnectionState !== "handshaking") {
            return "qrc:/main/images/button/network-disconnect"
        }
        return "qrc:/main/images/button/network-connect"
    }

    readonly property string coreButtonTooltip: {
        if (!root.usingRemoteCore) {
            return "Lightkeeper Core"
        }
        if (root.coreConnectionState === "connected") {
            return "Connected to remote core"
        }
        if (root.coreConnectionState === "connecting_ssh"
            || root.coreConnectionState === "handshaking") {
            return "Connecting..."
        }
        return "Remote core disconnected"
    }

    focus: true
    height: 42

    signal clickedAdd()
    signal clickedRemove()
    signal clickedEdit()
    signal clickedPreferences()
    signal clickedHotkeyHelp()
    signal clickedAlerts()
    signal clickedCertificateMonitor()
    signal clickedCoreConnection()
    signal clickedAutoRefresh()
    signal autoRefreshIntervalSelected(int intervalSec)
    signal filterChanged(string search)
    signal hotReload()

    background: BorderRectangle {
        backgroundColor: Theme.backgroundColor
        borderColor: Theme.borderColor
        borderBottom: 1
    }

    RowLayout {
        width: parent.width
        anchors.verticalCenter: parent.verticalCenter
        spacing: Theme.spacingNormal

        ToolButton {
            icon.source: root.coreButtonIcon
            text: root.coreButtonTooltip
            display: AbstractButton.IconOnly
            onClicked: root.clickedCoreConnection()
            icon.height: root.iconSize
            icon.width: root.iconSize
            padding: 4

            ToolTip.visible: hovered
            ToolTip.delay: Theme.tooltipDelay
            ToolTip.text: root.coreButtonTooltip
        }

        ToolSeparator {
        }

        ToolButton {
            enabled: !root.remoteCoreBlocked && LK.coreWritable
            opacity: Theme.opacity(enabled)
            icon.source: "qrc:/main/images/button/add"
            text: "Add host"
            display: AbstractButton.IconOnly
            onClicked: root.clickedAdd()
            icon.height: root.iconSize
            icon.width: root.iconSize

            ToolTip.visible: hovered
            ToolTip.delay: Theme.tooltipDelay
            ToolTip.text: text
        }

        ToolButton {
            enabled: !root.remoteCoreBlocked && root.enableEditButtons && LK.coreWritable
            opacity: Theme.opacity(enabled)
            text: "Remove host"
            display: AbstractButton.IconOnly
            icon.source: "qrc:/main/images/button/remove"
            onClicked: root.clickedRemove()
            icon.height: root.iconSize
            icon.width: root.iconSize
            padding: 4

            ToolTip.visible: hovered
            ToolTip.delay: Theme.tooltipDelay
            ToolTip.text: text
        }

        ToolSeparator {
        }

        ToolButton {
            enabled: !root.remoteCoreBlocked && root.enableEditButtons
            opacity: Theme.opacity(enabled)
            display: AbstractButton.IconOnly
            text: "Edit host"
            icon.source: "qrc:/main/images/button/entry-edit"
            onClicked: root.clickedEdit()
            icon.height: root.iconSize
            icon.width: root.iconSize
            padding: 4
        }

        Item {
            Layout.fillWidth: true

            Row {
                spacing: Theme.spacingLoose
                anchors.centerIn: parent

                Label {
                    text: "Search:"
                    anchors.verticalCenter: parent.verticalCenter
                    opacity: Theme.opacity(!root.remoteCoreBlocked)
                }

                TextField {
                    id: searchInput
                    anchors.verticalCenter: parent.verticalCenter
                    enabled: !root.remoteCoreBlocked
                    opacity: Theme.opacity(enabled)
                    placeholderText: "by name or address..."
                    // TODO: color from global theme / palette? by default it's too dark.
                    placeholderTextColor: Theme.textColorDark
                    width: root.width * 0.3
                    onTextChanged: root.filterChanged(searchInput.text)
                }

                AutoRefreshButton {
                    id: autoRefreshButton
                    enabled: !root.remoteCoreBlocked && root.refreshProgress === 100
                    spinning: root.refreshProgress < 100
                    size: certMonitorButton.height
                    intervalSelectable: LK.coreWritable
                    onClicked: root.clickedAutoRefresh()
                    onIntervalSelected: function(intervalSec) {
                        root.autoRefreshIntervalSelected(intervalSec)
                    }
                }
            }
        }

        ToolButton {
            id: certMonitorButton
            icon.source: "qrc:/main/images/button/certificates"
            text: "Cert. monitor"
            display: AbstractButton.TextBesideIcon
            onClicked: root.clickedCertificateMonitor()
            icon.height: root.iconSize
            icon.width: root.iconSize
            padding: 4
            // Extra right padding so the count badge sits beside the label instead of over it.
            rightPadding: 12

            Rectangle {
                visible: root.certAlertCount > 0
                anchors.right: parent.right
                anchors.top: parent.top
                anchors.rightMargin: 2
                anchors.topMargin: 2
                width: Math.max(16, certBadgeLabel.implicitWidth + 6)
                height: 16
                radius: 8
                color: Theme.colorForCriticality(root.certAlertCriticality)
                z: 2

                Label {
                    id: certBadgeLabel
                    anchors.centerIn: parent
                    text: root.certAlertCount > 99 ? "99+" : String(root.certAlertCount)
                    color: Theme.textColor
                    font.pixelSize: 10
                    font.bold: true
                }
            }
        }

        ToolSeparator { }

        ToolButton {
            icon.source: "qrc:/main/images/button/keyboard-shortcuts"
            text: "Keyboard shortcuts"
            display: AbstractButton.IconOnly
            onClicked: root.clickedHotkeyHelp()
            icon.height: root.iconSize
            icon.width: root.iconSize
            padding: 4
            topPadding: 2
            bottomPadding: 6
        }

        ToolButton {
            icon.source: "qrc:/main/images/button/configure"
            text: "Configuration"
            display: AbstractButton.IconOnly
            onClicked: root.clickedPreferences()
            icon.height: root.iconSize
            icon.width: root.iconSize
            padding: 4
        }

        ToolSeparator { }

        ToolButton {
            id: alertsButton
            enabled: !root.remoteCoreBlocked
            opacity: Theme.opacity(enabled)
            icon.source: "qrc:/main/images/button/alerts"
            text: root.alertCount > 0
                ? (root.alertCount === 1 ? "1 alert" : root.alertCount + " alerts")
                : "Alerts"
            display: AbstractButton.IconOnly
            onClicked: root.clickedAlerts()
            icon.height: root.iconSize
            icon.width: root.iconSize
            padding: 4
            // Extra right padding so the count badge sits beside the icon instead of over it.
            rightPadding: 12
            Layout.rightMargin: Theme.spacingNormal

            ToolTip.visible: hovered
            ToolTip.delay: Theme.tooltipDelay
            ToolTip.text: text

            Rectangle {
                visible: root.alertCount > 0
                anchors.right: parent.right
                anchors.top: parent.top
                anchors.rightMargin: 2
                anchors.topMargin: 2
                width: Math.max(16, badgeLabel.implicitWidth + 6)
                height: 16
                radius: 8
                color: Theme.colorForCriticality(root.alertCriticality)
                z: 2

                Label {
                    id: badgeLabel
                    anchors.centerIn: parent
                    text: root.alertCount > 99 ? "99+" : String(root.alertCount)
                    color: Theme.textColor
                    font.pixelSize: 10
                    font.bold: true
                }
            }
        }
    }

    Shortcut {
        enabled: root.enableShortcuts
        sequences: [StandardKey.Find, "/"]
        onActivated: searchInput.forceActiveFocus()
    }
}