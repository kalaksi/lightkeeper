/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

import Lightkeeper 1.0

import "../Text"


// Pro description, purchase buttons and contact line shared by the Pro dialog and the Preferences Pro tab.
ColumnLayout {
    id: root
    property bool showPurchase: true

    spacing: Theme.spacingLoose

    NormalText {
        visible: root.showPurchase
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        text: "Lightkeeper Pro removes the time range limits on charts and alert history. " +
              "History that Lightkeeper has already stored becomes available right away."
    }

    NormalText {
        visible: root.showPurchase
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        color: Theme.textColorDark
        text: "Buying Pro supports the continued development of Lightkeeper. Pro features are intentionally " +
              "only a small part of Lightkeeper, so most features can stay open source and free."
    }

    RowLayout {
        visible: root.showPurchase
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
        visible: root.showPurchase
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
