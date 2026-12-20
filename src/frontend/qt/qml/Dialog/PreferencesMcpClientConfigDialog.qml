/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

import Lightkeeper 1.0

import "../Text"
import ".."
import "../StyleOverride"

LightkeeperDialog {
    id: root

    title: "MCP client configuration"
    implicitWidth: 720
    implicitHeight: 560
    standardButtons: Dialog.Close

    onOpened: configText.text = LK.config.getMcpClientConfig()

    // ScrollView doesn't have boundsBehavior so this is the workaround.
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

        ScrollView {
            id: scrollView
            Layout.fillWidth: true
            Layout.fillHeight: true
            ScrollBar.vertical.policy: ScrollBar.AlwaysOn

            TextArea {
                id: configText
                readOnly: true
                selectByMouse: true
                font.family: "monospace"
            }
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.spacingNormal

            SmallText {
                Layout.fillWidth: true
                text: "Paste into your MCP client's mcpServers config. "
                    + "If the file already exists, merge into its mcpServers. "
                    + "command must point to the installed lightkeeper-mcp binary.\n"
                    + "Fill in LIGHTKEEPER_MCP_SSH_KEY_FILE and LIGHTKEEPER_MCP_SSH_HOST_KEY if they are empty."
                wrapMode: Text.WordWrap
                color: Theme.textColorDark
            }

            Button {
                text: "Copy"
                Layout.alignment: Qt.AlignTop
                onClicked: {
                    configText.selectAll()
                    configText.copy()
                }
            }
        }
    }
}
