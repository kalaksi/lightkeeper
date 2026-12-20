/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

import QtQuick
import QtQuick.Controls

import Lightkeeper 1.0

import "../Text"
import "../Misc"


Dialog {
    id: root
    modal: true
    opacity: visible ? 1.0 : 0.0
    title: ""
    // Use `anchors.centerIn: undefined` to avoid automatic centering.
    anchors.centerIn: parent

    property int borderRadius: 6
    property color headerBackground: Theme.titleBarColor
    property bool showCloseButton: true

    background: Rectangle {
        width: root.width
        // To hide the top border, add border.width to the height so it goes under header.
        height: root.height - customHeader.height + border.width
        anchors.bottom: parent.bottom
        color: Theme.backgroundColor
        border.color: Theme.borderColor
        border.width: 1
    }

    Overlay.modal: Rectangle {
        color: "#60000000"
    }

    header: Rectangle {
        id: customHeader
        width: root.width
        height: 30
        radius: root.borderRadius
        color: root.headerBackground
        border.color: Theme.borderColor
        border.width: 1

        // Cover the border and rounding on bottom corners.
        BorderRectangle {
            anchors.bottom: parent.bottom
            width: root.width
            height: root.borderRadius
            backgroundColor: root.headerBackground
            borderColor: customHeader.border.color
            borderLeft: customHeader.border.width
            borderRight: borderLeft
        }

        NormalText {
            anchors.centerIn: parent
            text: root.title
        }

        Rectangle {
            id: closeButton
            visible: root.showCloseButton
            height: parent.height - Theme.spacingNormal
            width: height
            anchors.right: parent.right
            anchors.rightMargin: Theme.spacingTight * 2
            anchors.topMargin: Theme.spacingNormal
            anchors.verticalCenter: parent.verticalCenter
            radius: root.borderRadius
            color: closeMouseArea.containsMouse ? Theme.highlightColorBright : "transparent"

            OverlayImage {
                anchors.centerIn: parent
                // Glyph is square but the SVG viewBox is 320x512, so keep that aspect ratio.
                width: 10
                height: 16
                sourceSize.width: width
                sourceSize.height: height
                source: "qrc:/main/images/button/close"
                color: Theme.iconColor
                scale: closeMouseArea.pressed ? 0.75 : 1.0

                Behavior on scale {
                    NumberAnimation {
                        duration: Theme.animationDurationFast
                        easing.type: Easing.OutQuad
                    }
                }
            }

            MouseArea {
                id: closeMouseArea
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                onClicked: root.reject()
            }
        }
    }

    Behavior on opacity {
        NumberAnimation {
            duration: Theme.animationDurationFast
        }
    }
}