/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

import Lightkeeper 1.0

import "../Text"


LightkeeperDialog {
    id: root
    title: "Lightkeeper Pro"
    implicitWidth: 640
    implicitHeight: 400
    standardButtons: Dialog.Close

    contentItem: ColumnLayout {
        anchors.fill: parent
        anchors.margins: Theme.marginDialog
        anchors.topMargin: Theme.marginDialogTop
        anchors.bottomMargin: Theme.marginDialogBottom
        spacing: Theme.spacingLoose

        NormalText {
            Layout.fillWidth: true
            wrapMode: Text.WordWrap
            text: "Lightkeeper Pro removes the time range limits on charts and alert history. " +
                  "History that Lightkeeper has already stored becomes available right away."
        }

        NormalText {
            Layout.fillWidth: true
            wrapMode: Text.WordWrap
            color: Theme.textColorDark
            text: "Buying Pro supports the continued development of Lightkeeper. Pro features are intentionally " +
                  "only a small part of Lightkeeper, so most features can stay open source and free."
        }

        RowLayout {
            Layout.alignment: Qt.AlignHCenter
            Layout.topMargin: Theme.spacingLoose
            spacing: Theme.spacingLoose

            Button {
                text: "Get Pro for 2 months"
                onClicked: Qt.openUrlExternally("https://payhip.com/b/9wSxr")
            }

            Button {
                text: "Get Pro for 1 year"
                onClicked: Qt.openUrlExternally("https://payhip.com/b/70G3z")
            }
        }

        SmallText {
            Layout.fillWidth: true
            wrapMode: Text.WordWrap
            horizontalAlignment: Text.AlignHCenter
            color: Theme.textColorDark
            text: "The license key is delivered right after purchase. No account, online activation or automatic renewal."
        }

        Item {
            Layout.fillHeight: true
        }

        NormalText {
            Layout.fillWidth: true
            wrapMode: Text.WordWrap
            horizontalAlignment: Text.AlignHCenter
            textFormat: Text.RichText
            text: 'For commercial licensing or support, contact <a href="mailto:info@whitebark.dev">info@whitebark.dev</a>.'
            onLinkActivated: (link) => Qt.openUrlExternally(link)

            MouseArea {
                anchors.fill: parent
                acceptedButtons: Qt.NoButton
                cursorShape: parent.hoveredLink ? Qt.PointingHandCursor : Qt.ArrowCursor
            }
        }
    }
}
