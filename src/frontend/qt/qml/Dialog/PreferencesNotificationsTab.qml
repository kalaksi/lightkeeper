/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

import QtQuick
import QtQuick.Layouts
import QtQuick.Controls

import Lightkeeper 1.0

import "../Text"
import "../Misc"
import ".."
import "../StyleOverride"

Item {
    id: root

    property bool enabledNotifications: false
    property bool trayEnabled: false
    property string webhookUrl: ""
    property string webhookSecret: ""
    property string minCriticality: "Warning"
    property bool _loadingUi: false

    function loadFromConfig() {
        root._loadingUi = true
        let preferences = LK.config.getPreferences()
        root.enabledNotifications = !!preferences.notificationsEnabled
        root.trayEnabled = !!preferences.notificationsTray
        root.webhookUrl = preferences.notificationsWebhookUrl || ""
        root.webhookSecret = preferences.notificationsWebhookSecret || ""
        root.minCriticality = preferences.notificationsMinCriticality || "Warning"
        enableNotificationsBox.checkState = root.enabledNotifications ? Qt.Checked : Qt.Unchecked
        trayBox.checkState = root.trayEnabled ? Qt.Checked : Qt.Unchecked
        webhookUrlField.text = root.webhookUrl
        webhookSecretField.text = root.webhookSecret
        let criticalityIndex = Math.max(0, minCriticalityCombo.indexOfValue(root.minCriticality))
        minCriticalityCombo.currentIndex = criticalityIndex
        let failure = LK.getNotificationLastFailure()
        lastFailureText.text = failure ? ("Last delivery failure: " + failure) : ""
        root._loadingUi = false
    }

    function applyToPreferences(preferences) {
        preferences.notificationsEnabled = enableNotificationsBox.checkState === Qt.Checked
        preferences.notificationsTray = trayBox.checkState === Qt.Checked
        preferences.notificationsWebhookUrl = webhookUrlField.text.trim()
        preferences.notificationsWebhookSecret = webhookSecretField.text
        preferences.notificationsMinCriticality = minCriticalityCombo.currentValue || "Warning"
        return preferences
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: Theme.spacingLoose

        RowLayout {
            Layout.fillWidth: true

            Column {
                Layout.fillWidth: true
                Layout.alignment: Qt.AlignVCenter

                Label {
                    width: parent.width
                    text: "Enable notifications"
                }

                SmallText {
                    width: parent.width
                    text: "Off by default. Starts the notification service when enabled with at least one destination."
                    color: Theme.textColorDark
                    wrapMode: Text.WordWrap
                }
            }

            CheckBox {
                id: enableNotificationsBox
                checkState: root.enabledNotifications ? Qt.Checked : Qt.Unchecked

                Layout.leftMargin: root.width * 0.30
            }
        }

        RowLayout {
            Layout.fillWidth: true
            enabled: enableNotificationsBox.checkState === Qt.Checked

            Column {
                Layout.fillWidth: true
                Layout.alignment: Qt.AlignVCenter

                Label {
                    width: parent.width
                    text: "Desktop tray"
                }

                SmallText {
                    width: parent.width
                    text: "Show a system tray notification when a monitor reaches the minimum criticality."
                    color: Theme.textColorDark
                    wrapMode: Text.WordWrap
                }
            }

            CheckBox {
                id: trayBox
                checkState: root.trayEnabled ? Qt.Checked : Qt.Unchecked

                Layout.leftMargin: root.width * 0.30
            }
        }

        RowLayout {
            Layout.fillWidth: true
            enabled: enableNotificationsBox.checkState === Qt.Checked

            Column {
                Layout.fillWidth: true
                Layout.alignment: Qt.AlignVCenter

                Label {
                    width: parent.width
                    text: "Minimum criticality"
                }

                SmallText {
                    width: parent.width
                    text: "Only notify when the new level is at least this high."
                    color: Theme.textColorDark
                    wrapMode: Text.WordWrap
                }
            }

            ComboBox {
                id: minCriticalityCombo
                model: ["Warning", "Error", "Critical"]
                Layout.preferredWidth: 160
                Layout.leftMargin: root.width * 0.30
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            enabled: enableNotificationsBox.checkState === Qt.Checked
            spacing: Theme.spacingNormal

            Label {
                Layout.fillWidth: true
                text: "Webhook URL"
            }

            SmallText {
                Layout.fillWidth: true
                text: "HTTPS endpoint for alert JSON (Slack/Discord Incoming Webhooks, Hookshot, n8n, custom bots)."
                color: Theme.textColorDark
                wrapMode: Text.WordWrap
            }

            TextField {
                id: webhookUrlField
                Layout.fillWidth: true
                placeholderText: "https://example.com/hooks/..."
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            enabled: enableNotificationsBox.checkState === Qt.Checked
            spacing: Theme.spacingNormal

            Label {
                Layout.fillWidth: true
                text: "Webhook secret (optional)"
            }

            SmallText {
                Layout.fillWidth: true
                text: "When set, requests include an HMAC-SHA256 hex digest in the X-Lightkeeper-Signature header."
                color: Theme.textColorDark
                wrapMode: Text.WordWrap
            }

            TextField {
                id: webhookSecretField
                Layout.fillWidth: true
                echoMode: TextInput.Password
                placeholderText: "optional"
            }
        }

        SmallText {
            id: lastFailureText
            Layout.fillWidth: true
            visible: text.length > 0
            color: Theme.colorForCriticality("Error")
            wrapMode: Text.WordWrap
            text: ""
        }

        Item {
            Layout.fillHeight: true
        }
    }
}
