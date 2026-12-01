/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

import QtQuick
import QtQuick.Controls

import Lightkeeper 1.0

import "../Text"
import "../Misc"
import "../StyleOverride"


/// Provides more flexible button with icon and text.
Item {
    id: root
    property string imageSource: ""
    property real imageRelativeWidth: 0.0
    property real imageRelativeHeight: 0.0
    property string color: "transparent"
    property string tooltip: ""
    property string text: ""
    property bool roundButton: false
    property bool flatButton: false
    property bool hoverEnabled: true
    property bool checkable: false
    property bool checked: false
    property real size: 0.8 * parent.height
    /// Optional soft hover overlay color. Null/empty keeps the default style hover.
    property var hoverColor: null

    readonly property bool _useSoftHover: root.hoverColor !== null && root.hoverColor !== undefined && root.hoverColor !== ""

    height: root.size
    width: root.size + (root.text !== "" && buttonLoader.item ? buttonLoader.item.textImplicitWidth + Theme.spacingNormal * 3 : 0)

    signal clicked()

    // Only the used button type is created as an optimization.
    Loader {
        id: buttonLoader
        anchors.fill: parent
        sourceComponent: root.roundButton ? roundButtonComponent : buttonComponent
    }

    Component {
        id: buttonComponent

        Button {
            id: button
            property real textImplicitWidth: buttonText.implicitWidth
            flat: root.flatButton
            enabled: root.enabled
            opacity: Theme.opacity(enabled)
            onClicked: root.clicked()
            focusPolicy: Qt.NoFocus
            hoverEnabled: root.hoverEnabled
            checkable: root.checkable
            checked: root.checked

            ToolTip.visible: root.tooltip !== "" && hovered
            ToolTip.delay: Theme.tooltipDelay
            ToolTip.text: root.tooltip

            Row {
                anchors.centerIn: parent
                spacing: Theme.spacingNormal
                height: Math.max(buttonImage.height, buttonText.visible ? buttonText.implicitHeight : 0)

                OverlayImage {
                    id: buttonImage
                    anchors.verticalCenter: parent.verticalCenter
                    source: root.imageSource
                    width: root.getIconWidth()
                    height: root.getIconHeight()
                    color: root.color
                }

                NormalText {
                    id: buttonText
                    anchors.verticalCenter: parent.verticalCenter
                    visible: root.text !== ""
                    text: root.text
                }
            }

            // Replaces the style background only when hoverColor is set; otherwise default behavior is kept.
            Binding {
                target: button
                property: "background"
                when: root._useSoftHover
                restoreMode: Binding.RestoreBindingOrValue
                value: softHoverBackground
            }

            Rectangle {
                id: softHoverBackground
                radius: 3
                color: button.down || button.checked || (button.enabled && button.hovered)
                       ? root.hoverColor : "transparent"
                visible: root._useSoftHover && (!button.flat || button.down || button.checked || button.highlighted
                         || button.visualFocus || (button.enabled && button.hovered))
            }
        }
    }

    Component {
        id: roundButtonComponent

        RoundButton {
            // TODO: For some reason, the hover effect is not working on the RoundButton by default.

            property real textImplicitWidth: roundButtonText.implicitWidth
            flat: root.flatButton
            enabled: root.enabled
            opacity: root.enabled ? 1.0 : 0.5
            onClicked: root.clicked()
            focusPolicy: Qt.NoFocus
            hoverEnabled: root.hoverEnabled
            checkable: root.checkable
            checked: root.checked

            ToolTip.visible: root.tooltip !== "" && hovered
            ToolTip.delay: Theme.tooltipDelay
            ToolTip.text: root.tooltip

            Row {
                anchors.centerIn: parent
                spacing: Theme.spacingNormal
                height: Math.max(roundButtonImage.height, roundButtonText.visible ? roundButtonText.implicitHeight : 0)

                OverlayImage {
                    id: roundButtonImage
                    anchors.verticalCenter: parent.verticalCenter
                    source: root.imageSource
                    color: root.color
                    width: root.getIconWidth()
                    height: root.getIconHeight()
                }

                NormalText {
                    id: roundButtonText
                    anchors.verticalCenter: parent.verticalCenter
                    visible: root.text !== ""
                    text: root.text
                }
            }
        }
    }

    /// Icon padding/margins vary a bit so patching a better sizing here.
    function getIconRelativeSize(resourcePath) {
        let icon_name = resourcePath.split("/").pop()
        if (icon_name === "start") {
            return 0.5
        }
        if (icon_name === "stop") {
            return 0.5
        }
        else {
            return 0.8
        }
    }

    function getIconWidth() {
        if (root.imageRelativeWidth > 0.0) {
            return Math.floor(root.imageRelativeWidth * root.height)
        }
        else {
            return Math.floor(getIconRelativeSize(root.imageSource) * root.height)
        }
    }

    function getIconHeight() {
        if (root.imageRelativeHeight > 0.0) {
            return Math.floor(root.imageRelativeHeight * root.height)
        }
        else {
            return Math.floor(getIconRelativeSize(root.imageSource) * root.height)
        }
    }
}
