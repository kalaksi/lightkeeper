/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

import Lightkeeper 1.0

import "Text"
import "Misc"
import "Button"
import "Dialog"
import "StyleOverride" as StyleOverride
import "js/Parse.js" as Parse
import "js/Utils.js" as Utils


Item {
    id: root
    property bool open: false
    property var alerts: []
    property var history: []
    property int historyInvocationId: -1
    // 0 = Alerts, 1 = History
    property int modeIndex: 0

    readonly property var unacked: alerts.filter(alert => !alert.acknowledged)
    readonly property var acked: alerts.filter(alert => alert.acknowledged)
    readonly property int panelWidth: Math.min(460, Math.max(360, parent ? parent.width * 0.36 : 460))

    signal closeRequested()
    signal alertActivated(var alert)
    signal proLicenseDialogOpened()

    visible: open || panel.x < width

    // Dimmer over main content.
    Rectangle {
        anchors.fill: parent
        color: "#99000000"
        opacity: root.open ? 1 : 0
        visible: opacity > 0.01

        Behavior on opacity {
            NumberAnimation {
                duration: Theme.animationDuration
                easing.type: Easing.OutQuad
            }
        }

        MouseArea {
            anchors.fill: parent
            onClicked: root.closeRequested()
        }
    }

    BorderRectangle {
        id: panel
        width: root.panelWidth
        height: parent.height
        // Stay off-screen when closed; open state docks to the right edge.
        // Use states/transitions (not Behavior) so resize does not animate x.
        x: parent.width
        backgroundColor: Theme.backgroundColor
        borderColor: Theme.borderColor
        borderLeft: 1
        clip: true
        focus: root.open

        states: State {
            name: "open"
            when: root.open

            PropertyChanges {
                target: panel
                x: root.width - panel.width
            }
        }

        transitions: Transition {
            NumberAnimation {
                property: "x"
                duration: Theme.animationDuration
                easing.type: Easing.OutQuad
            }
        }

        ColumnLayout {
            anchors.fill: parent
            anchors.leftMargin: Theme.spacingNormal
            anchors.rightMargin: Theme.spacingNormal
            anchors.bottomMargin: Theme.spacingNormal
            // No top margin here — title row provides matching top/bottom padding.
            spacing: 0

            RowLayout {
                Layout.fillWidth: true
                Layout.topMargin: Theme.spacingNormal
                Layout.bottomMargin: Theme.spacingNormal
                spacing: Theme.spacingNormal

                OverlayImage {
                    source: "qrc:/main/images/button/alerts"
                    color: Theme.iconColor
                    Layout.preferredWidth: 20
                    Layout.preferredHeight: 20
                    Layout.alignment: Qt.AlignVCenter
                }

                Row {
                    Layout.fillWidth: true
                    Layout.alignment: Qt.AlignVCenter
                    spacing: Theme.spacingTight

                    NormalText {
                        text: root.unacked.length > 0 ? ("Alerts (" + root.unacked.length + ")") : "Alerts"
                        font.bold: root.modeIndex === 0
                        color: root.modeIndex === 0 ? Theme.textColor : Theme.textColorDark

                        MouseArea {
                            anchors.fill: parent
                            cursorShape: Qt.PointingHandCursor
                            onClicked: root.modeIndex = 0
                        }
                    }

                    NormalText {
                        text: "|"
                        color: Theme.textColorDark
                    }

                    NormalText {
                        text: root.history.length > 0 ? ("History (" + root.history.length + ")") : "History"
                        font.bold: root.modeIndex === 1
                        color: root.modeIndex === 1 ? Theme.textColor : Theme.textColorDark

                        MouseArea {
                            anchors.fill: parent
                            cursorShape: Qt.PointingHandCursor
                            onClicked: root.modeIndex = 1
                        }
                    }
                }
            }

            StackLayout {
                currentIndex: root.modeIndex
                Layout.fillWidth: true
                Layout.fillHeight: true

                ListView {
                    id: alertList
                    clip: true
                    boundsBehavior: Flickable.StopAtBounds
                    spacing: Theme.spacingTight
                    model: alerts

                    delegate: Rectangle {
                        required property var modelData
                        required property int index

                        // Leave room for the overlay scrollbar so it doesn't cover ack/status.
                        width: alertList.width - Theme.marginScrollbar
                        height: rowContent.implicitHeight + Theme.spacingNormal
                        radius: 6
                        color: Theme.categoryBackgroundColor
                        border.width: 1
                        border.color: "#20ffffff"

                        HoverHandler {
                            id: hoverHandler
                        }

                        Rectangle {
                            anchors.fill: parent
                            radius: parent.radius
                            color: "#18ffffff"
                            visible: hoverHandler.hovered
                        }

                        MouseArea {
                            anchors.fill: parent
                            hoverEnabled: true
                            cursorShape: Qt.PointingHandCursor
                            onClicked: root.alertActivated(modelData)
                        }

                        RowLayout {
                            id: rowContent
                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.top: parent.top
                            anchors.margins: Theme.spacingNormal / 2.0
                            spacing: Theme.spacingNormal

                            ColumnLayout {
                                id: textColumn
                                Layout.fillWidth: true
                                Layout.alignment: Qt.AlignVCenter
                                spacing: 0
                                // Dim alert content when acked; keep ack button at full opacity.
                                opacity: modelData.acknowledged ? 0.45 : 1.0

                                SmallText {
                                    text: modelData.host_id
                                    font.bold: true
                                    elide: Text.ElideRight
                                    Layout.fillWidth: true
                                }

                                SmallText {
                                    text: modelData.category + " · " + modelData.monitor_id
                                    color: Theme.textColorDark
                                    elide: Text.ElideRight
                                    Layout.fillWidth: true
                                }

                                SmallText {
                                    text: modelData.label + (modelData.value !== "" ? (" — " + modelData.value) : "")
                                    elide: Text.ElideRight
                                    Layout.fillWidth: true
                                }
                            }

                            ColumnLayout {
                                Layout.preferredHeight: textColumn.height
                                Layout.alignment: Qt.AlignRight | Qt.AlignTop
                                spacing: Theme.spacingTight

                                PillText {
                                    id: criticalityPill
                                    text: modelData.criticality
                                    pillColor: Theme.colorForCriticality(modelData.criticality)
                                    Layout.alignment: Qt.AlignRight
                                    opacity: modelData.acknowledged ? 0.45 : 1.0
                                }

                                ImageButton {
                                    flatButton: true
                                    size: Math.max(
                                        26,
                                        textColumn.height - criticalityPill.height - Theme.spacingTight
                                    )
                                    imageRelativeWidth: 0.9
                                    imageRelativeHeight: 0.9
                                    // Stronger than iconColor so the control stays readable on an acked row.
                                    color: Theme.textColor
                                    hoverColor: Theme.highlightColorLight
                                    // Show current state: crossed = muted/acked, bell = active.
                                    imageSource: modelData.acknowledged
                                        ? "qrc:/main/images/button/alerts-disabled"
                                        : "qrc:/main/images/button/alerts"
                                    tooltip: modelData.acknowledged
                                        ? "Clear acknowledgment"
                                        : "Acknowledge alert"
                                    Layout.alignment: Qt.AlignRight
                                    enabled: LK.coreWritable
                                    onClicked: {
                                        LK.acknowledgeMonitorEntry(
                                            modelData.host_id,
                                            modelData.monitor_id,
                                            modelData.entry_id,
                                            !modelData.acknowledged
                                        )
                                    }
                                }
                            }
                        }
                    }

                    ScrollBar.vertical: StyleOverride.ScrollBar {
                        policy: ScrollBar.AsNeeded
                        fadeWhenIdle: false
                        anchors.rightMargin: Theme.spacingNormal
                    }
                }

                ColumnLayout {
                    spacing: Theme.spacingNormal

                    SmallText {
                        visible: LK.config.showCharts && LK.metrics.licenseStatus !== "valid"
                        Layout.fillWidth: true
                        color: Theme.textColorDark
                        textFormat: Text.RichText
                        text: 'The free version includes 24 hours of alert history. <a href="#">Get Pro</a>'
                        onLinkActivated: root.proLicenseDialogOpened()

                        MouseArea {
                            anchors.fill: parent
                            acceptedButtons: Qt.NoButton
                            cursorShape: parent.hoveredLink ? Qt.PointingHandCursor : Qt.ArrowCursor
                        }
                    }

                    ColumnLayout {
                        Layout.fillWidth: true
                        visible: LK.config.showCharts
                        spacing: Theme.spacingTight

                        StyleOverride.TextField {
                            id: historySearchField
                            Layout.fillWidth: true
                            placeholderText: "by host or monitor..."
                            placeholderTextColor: Theme.textColorDark

                            onTextChanged: historySearchDebounce.restart()
                        }

                        RowLayout {
                            Layout.fillWidth: true
                            spacing: Theme.spacingTight

                            DateTimeField {
                                id: historyStartTime
                                Layout.fillWidth: true
                                placeholderText: "From"
                                placeholderTextColor: Theme.textColorDark
                                text: root.defaultHistoryStartText()
                                onAccepted: historySearchDebounce.restart()
                                onPicked: historySearchDebounce.restart()
                            }

                            DateTimeField {
                                id: historyEndTime
                                Layout.fillWidth: true
                                placeholderText: "To"
                                placeholderTextColor: Theme.textColorDark
                                text: "now"
                                onAccepted: historySearchDebounce.restart()
                                onPicked: historySearchDebounce.restart()
                            }
                        }
                    }

                    Item {
                        Layout.fillWidth: true
                        Layout.fillHeight: true

                        ListView {
                            id: historyList
                            anchors.fill: parent
                            clip: true
                            boundsBehavior: Flickable.StopAtBounds
                            spacing: Theme.spacingTight
                            model: root.history
                            visible: LK.config.showCharts

                            delegate: Rectangle {
                                required property var modelData
                                required property int index

                                width: historyList.width - Theme.marginScrollbar
                                height: historyContent.implicitHeight + Theme.spacingNormal
                                radius: 6
                                color: Theme.categoryBackgroundColor
                                border.width: 1
                                border.color: "#20ffffff"

                                ColumnLayout {
                                    id: historyContent
                                    anchors.left: parent.left
                                    anchors.right: parent.right
                                    anchors.top: parent.top
                                    anchors.margins: Theme.spacingNormal / 2.0
                                    spacing: Theme.spacingTight

                                    SmallText {
                                        text: Qt.locale().toString(new Date(modelData.time * 1000), Locale.ShortFormat)
                                        color: Theme.textColorDark
                                        Layout.fillWidth: true
                                    }

                                    SmallText {
                                        text: modelData.host_id
                                        font.bold: true
                                        elide: Text.ElideRight
                                        Layout.fillWidth: true
                                    }

                                    RowLayout {
                                        Layout.fillWidth: true
                                        spacing: Theme.spacingNormal

                                        SmallText {
                                            text: modelData.monitor_id
                                                + (modelData.label !== "" ? (" · " + modelData.label) : "")
                                                + (modelData.value !== "" ? (" — " + modelData.value) : "")
                                            elide: Text.ElideRight
                                            Layout.fillWidth: true
                                            Layout.alignment: Qt.AlignVCenter
                                        }

                                        RowLayout {
                                            spacing: Theme.spacingTight
                                            Layout.alignment: Qt.AlignRight | Qt.AlignVCenter

                                            PillText {
                                                text: modelData.from_level
                                                pillColor: Theme.colorForCriticality(modelData.from_level)
                                                opacity: 0.55
                                            }

                                            OverlayImage {
                                                source: "qrc:/main/images/button/go-next"
                                                color: Theme.iconColor
                                                Layout.preferredWidth: 12
                                                Layout.preferredHeight: 12
                                                Layout.alignment: Qt.AlignVCenter
                                            }

                                            PillText {
                                                text: modelData.to_level
                                                pillColor: Theme.colorForCriticality(modelData.to_level)
                                            }
                                        }
                                    }
                                }
                            }

                            ScrollBar.vertical: StyleOverride.ScrollBar {
                                policy: ScrollBar.AsNeeded
                                fadeWhenIdle: false
                                anchors.rightMargin: Theme.spacingNormal
                            }
                        }

                        Column {
                            anchors.centerIn: parent
                            spacing: Theme.spacingNormal
                            visible: !LK.config.showCharts
                            width: parent.width * 0.85

                            NormalText {
                                width: parent.width
                                horizontalAlignment: Text.AlignHCenter
                                wrapMode: Text.WordWrap
                                text: "Alert history needs Light Metrics Server."
                            }

                            NormalText {
                                width: parent.width
                                horizontalAlignment: Text.AlignHCenter
                                wrapMode: Text.WordWrap
                                color: Theme.textColorDark
                                text: "Enable charts in preferences (restart required)."
                            }
                        }

                        NormalText {
                            anchors.centerIn: parent
                            visible: LK.config.showCharts && root.history.length === 0
                            color: Theme.textColorDark
                            text: historySearchField.text !== ""
                                ? "No matching alerts"
                                : LK.metrics.licenseStatus === "valid" ? "No alert history" : "No alert history in the last day"
                        }
                    }
                }
            }
        }
    }

    Connections {
        target: LK.metrics

        function onAlertHistoryReceived(invocationId, alertDataJson) {
            if (invocationId !== root.historyInvocationId) {
                return
            }

            root.history = Parse.TryParseJson(alertDataJson) || []
        }
    }

    Shortcut {
        enabled: root.open
        sequence: "Escape"
        onActivated: root.closeRequested()
    }

    Shortcut {
        enabled: root.open && root.modeIndex === 1 && LK.config.showCharts
        sequences: [StandardKey.Find, "/"]
        onActivated: {
            historySearchField.forceActiveFocus()
            historySearchField.selectAll()
        }
    }

    Timer {
        id: historySearchDebounce
        interval: 300
        onTriggered: root.refreshHistory()
    }

    onOpenChanged: {
        if (open) {
            panel.forceActiveFocus()
            // Load history whenever the drawer opens so the History (N) label stays accurate.
            root.refreshHistory()
        }
    }

    onModeIndexChanged: {
        if (root.open && root.modeIndex === 1) {
            root.refreshHistory()
        }
    }

    function defaultHistoryStartText() {
        return Utils.getLocalTimezoneISOString(Date.now() - 30 * 24 * 60 * 60 * 1000).replace("T", " ")
    }

    function refreshHistory() {
        if (!LK.config.showCharts) {
            root.history = []
            root.historyInvocationId = -1
            return
        }

        if (historyStartTime.text.trim() === "") {
            historyStartTime.text = root.defaultHistoryStartText()
        }
        if (historyEndTime.text.trim() === "") {
            historyEndTime.text = "now"
        }

        let startSec = Math.floor(historyStartTime.parseDateTime(historyStartTime.text).getTime() / 1000)
        let endSec = Math.floor(historyEndTime.parseDateTime(historyEndTime.text).getTime() / 1000)
        root.historyInvocationId = LK.metrics.refreshAlertHistory(historySearchField.text, startSec, endSec)
    }
}
