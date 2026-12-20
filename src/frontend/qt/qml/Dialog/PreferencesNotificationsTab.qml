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

    readonly property bool notificationsOn: enableNotificationsBox.checked
    readonly property bool webhookEditable: root.notificationsOn && webhookEnableBox.checked
    readonly property bool slackMattermostEditable: root.notificationsOn && slackMattermostEnableBox.checked
    readonly property bool discordEditable: root.notificationsOn && discordEnableBox.checked
    readonly property bool matrixEditable: root.notificationsOn && matrixEnableBox.checked
    readonly property bool canTest: !LK.isUsingRemoteCore() || LK.isCoreWritable()

    function loadFromConfig() {
        let preferences = LK.config.getPreferences()
        enableNotificationsBox.checked = !!preferences.notificationsEnabled
        trayBox.checked = !!preferences.notificationsTray
        webhookEnableBox.checked = !!preferences.notificationsWebhookEnabled
        webhookUrlField.text = preferences.notificationsWebhookUrl || ""
        webhookSecretField.text = preferences.notificationsWebhookSecret || ""
        slackMattermostEnableBox.checked = !!preferences.notificationsSlackMattermostEnabled
        slackMattermostUrlField.text = preferences.notificationsSlackMattermostUrl || ""
        discordEnableBox.checked = !!preferences.notificationsDiscordEnabled
        discordUrlField.text = preferences.notificationsDiscordUrl || ""
        matrixEnableBox.checked = !!preferences.notificationsMatrixEnabled
        matrixHomeserverField.text = preferences.notificationsMatrixHomeserver || ""
        matrixAccessTokenField.text = preferences.notificationsMatrixAccessToken || ""
        matrixRoomIdField.text = preferences.notificationsMatrixRoomId || ""
        let minCriticality = preferences.notificationsMinCriticality || "Warning"
        minCriticalityCombo.currentIndex = Math.max(0, minCriticalityCombo.indexOfValue(minCriticality))
    }

    function applyToPreferences(preferences) {
        preferences.notificationsEnabled = enableNotificationsBox.checked
        preferences.notificationsTray = trayBox.checked
        preferences.notificationsWebhookEnabled = webhookEnableBox.checked
        preferences.notificationsWebhookUrl = webhookUrlField.text.trim()
        preferences.notificationsWebhookSecret = webhookSecretField.text
        preferences.notificationsSlackMattermostEnabled = slackMattermostEnableBox.checked
        preferences.notificationsSlackMattermostUrl = slackMattermostUrlField.text.trim()
        preferences.notificationsDiscordEnabled = discordEnableBox.checked
        preferences.notificationsDiscordUrl = discordUrlField.text.trim()
        preferences.notificationsMatrixEnabled = matrixEnableBox.checked
        preferences.notificationsMatrixHomeserver = matrixHomeserverField.text.trim()
        preferences.notificationsMatrixAccessToken = matrixAccessTokenField.text
        preferences.notificationsMatrixRoomId = matrixRoomIdField.text.trim()
        preferences.notificationsMinCriticality = minCriticalityCombo.currentValue || "Warning"
        return preferences
    }

    // ScrollView doesn't have boundsBehavior so this is the workaround.
    Binding {
        target: scroll.contentItem
        property: "boundsBehavior"
        value: Flickable.StopAtBounds
    }

    ScrollView {
        id: scroll
        anchors.fill: parent
        clip: true
        contentWidth: availableWidth
        ScrollBar.vertical.policy: ScrollBar.AlwaysOn

        ColumnLayout {
            width: scroll.availableWidth - Theme.marginScrollbar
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
                }

                CheckBox {
                    id: enableNotificationsBox
                }
            }

            RowLayout {
                Layout.fillWidth: true

                Column {
                    Layout.fillWidth: true
                    Layout.alignment: Qt.AlignVCenter

                    Label {
                        width: parent.width
                        text: "Desktop tray notification"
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
                }
            }

            RowLayout {
                Layout.fillWidth: true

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
                }
            }

            Button {
                text: "Test"
                display: AbstractButton.TextBesideIcon
                icon.source: "qrc:/main/images/button/document-send"
                icon.width: 22
                icon.height: 22
                enabled: root.notificationsOn && root.canTest
                opacity: Theme.opacity(enabled)
                Layout.alignment: Qt.AlignRight
                onClicked: LK.testNotification()
            }

            SectionFrame {
                title: "Webhook"
                Layout.fillWidth: true
                Layout.topMargin: Theme.spacingNormal
                enabled: root.notificationsOn

                RowLayout {
                    Layout.fillWidth: true
                    spacing: Theme.spacingNormal

                    SmallText {
                        Layout.fillWidth: true
                        Layout.alignment: Qt.AlignVCenter
                        text: "HTTPS endpoint for Lightkeeper alert JSON (Hookshot, n8n, custom bots)."
                        color: Theme.textColorDark
                        wrapMode: Text.WordWrap
                    }

                    Label {
                        text: "Enabled"
                        Layout.alignment: Qt.AlignVCenter
                    }

                    CheckBox {
                        id: webhookEnableBox
                        Layout.alignment: Qt.AlignVCenter
                    }
                }

                TextField {
                    id: webhookUrlField
                    Layout.fillWidth: true
                    enabled: root.webhookEditable
                    placeholderText: "https://example.invalid/hooks/..."
                }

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
                    enabled: root.webhookEditable
                    echoMode: TextInput.Password
                    placeholderText: "optional"
                }
            }

            SectionFrame {
                title: "Slack / Mattermost"
                Layout.fillWidth: true
                Layout.topMargin: Theme.spacingNormal
                enabled: root.notificationsOn

                RowLayout {
                    Layout.fillWidth: true
                    spacing: Theme.spacingNormal

                    SmallText {
                        Layout.fillWidth: true
                        Layout.alignment: Qt.AlignVCenter
                        text: "Incoming Webhook URL for Slack or Mattermost."
                        color: Theme.textColorDark
                        wrapMode: Text.WordWrap
                    }

                    Label {
                        text: "Enabled"
                        Layout.alignment: Qt.AlignVCenter
                    }

                    CheckBox {
                        id: slackMattermostEnableBox
                        Layout.alignment: Qt.AlignVCenter
                    }
                }

                TextField {
                    id: slackMattermostUrlField
                    Layout.fillWidth: true
                    enabled: root.slackMattermostEditable
                    placeholderText: "https://hooks.slack.com/services/... or https://mattermost.example.invalid/hooks/..."
                }
            }

            SectionFrame {
                title: "Discord"
                Layout.fillWidth: true
                Layout.topMargin: Theme.spacingNormal
                enabled: root.notificationsOn

                RowLayout {
                    Layout.fillWidth: true
                    spacing: Theme.spacingNormal

                    SmallText {
                        Layout.fillWidth: true
                        Layout.alignment: Qt.AlignVCenter
                        text: "Incoming Webhook URL for Discord."
                        color: Theme.textColorDark
                        wrapMode: Text.WordWrap
                    }

                    Label {
                        text: "Enabled"
                        Layout.alignment: Qt.AlignVCenter
                    }

                    CheckBox {
                        id: discordEnableBox
                        Layout.alignment: Qt.AlignVCenter
                    }
                }

                TextField {
                    id: discordUrlField
                    Layout.fillWidth: true
                    enabled: root.discordEditable
                    placeholderText: "https://discord.com/api/webhooks/..."
                }
            }

            SectionFrame {
                title: "Matrix"
                Layout.fillWidth: true
                Layout.topMargin: Theme.spacingNormal
                enabled: root.notificationsOn

                RowLayout {
                    Layout.fillWidth: true
                    spacing: Theme.spacingNormal

                    SmallText {
                        Layout.fillWidth: true
                        Layout.alignment: Qt.AlignVCenter
                        text: "Homeserver domain or URL, access token, and room id. The account must already be in the room."
                        color: Theme.textColorDark
                        wrapMode: Text.WordWrap
                    }

                    Label {
                        text: "Enabled"
                        Layout.alignment: Qt.AlignVCenter
                    }

                    CheckBox {
                        id: matrixEnableBox
                        Layout.alignment: Qt.AlignVCenter
                    }
                }

                Label {
                    Layout.fillWidth: true
                    text: "Homeserver"
                }

                TextField {
                    id: matrixHomeserverField
                    Layout.fillWidth: true
                    enabled: root.matrixEditable
                    placeholderText: "example.invalid or https://matrix.example.invalid"
                }

                Label {
                    Layout.fillWidth: true
                    text: "Access token"
                }

                TextField {
                    id: matrixAccessTokenField
                    Layout.fillWidth: true
                    enabled: root.matrixEditable
                    echoMode: TextInput.Password
                    placeholderText: "access token"
                }

                Label {
                    Layout.fillWidth: true
                    text: "Room id"
                }

                TextField {
                    id: matrixRoomIdField
                    Layout.fillWidth: true
                    enabled: root.matrixEditable
                    placeholderText: "!roomid:example.invalid"
                }
            }

            SmallText {
                Layout.fillWidth: true
                visible: LK.notificationDeliveryFailures.length > 0
                color: Theme.colorForCriticality("Error")
                wrapMode: Text.WordWrap
                text: "Delivery failures:\n" + LK.notificationDeliveryFailures
            }
        }
    }

    component SectionFrame: Item {
        id: frame
        property string title: ""
        default property alias contents: sectionColumn.data

        implicitHeight: sectionColumn.implicitHeight + 2 * Theme.spacingNormal + sectionTitle.height / 2

        Rectangle {
            anchors.fill: parent
            color: Theme.backgroundColor
            border.color: Theme.borderColor
            border.width: 1
        }

        Label {
            id: sectionTitle
            z: 1
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.top: parent.top
            anchors.topMargin: -height / 2
            padding: Theme.spacingTight
            text: frame.title

            background: Rectangle {
                color: Theme.backgroundColor
            }
        }

        ColumnLayout {
            id: sectionColumn
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: Theme.spacingNormal
            anchors.topMargin: Theme.spacingLoose
            spacing: Theme.spacingNormal
        }
    }
}
