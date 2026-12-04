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

    contentItem: ColumnLayout {
        anchors.fill: parent
        anchors.margins: Theme.marginDialog
        anchors.topMargin: Theme.marginDialogTop
        anchors.bottomMargin: Theme.marginDialogBottom
        spacing: Theme.spacingNormal

        ScrollView {
            Layout.fillWidth: true
            Layout.fillHeight: true

            TextArea {
                id: configText
                readOnly: true
                selectByMouse: true
                font.family: "monospace"
            }
        }

        SmallText {
            Layout.fillWidth: true
            text: "Cursor: paste into ~/.cursor/mcp.json or project .cursor/mcp.json. "
                + "Claude Desktop: paste into claude_desktop_config.json (Developer > Edit Config).\n"
                + "If the file already exists, merge into its mcpServers. "
                + "command must point to the installed lightkeeper-mcp binary and "
                + "LIGHTKEEPER_MCP_SSH_KEY to the MCP account's key.\n"
                + "If LIGHTKEEPER_MCP_SSH_HOST_KEY is missing, connect to the core once so its host key is known."
            wrapMode: Text.WordWrap
            color: Theme.textColorDark
        }

        Button {
            text: "Copy"
            Layout.alignment: Qt.AlignRight
            onClicked: {
                configText.selectAll()
                configText.copy()
            }
        }
    }
}
