/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

import QtQuick

import Lightkeeper 1.0

import "../Misc"


Item {
    id: root
    property bool selected: false
    property bool hovered: false
    property bool rowAcknowledged: false
    property bool gradient: false
    property bool firstItem: false
    property bool lastItem: false
    property int radius: 9

    property color _backgroundColor: root.selected ? Qt.darker(Theme.categoryBackgroundColor, 1.20) : Theme.categoryBackgroundColor

    opacity: rowAcknowledged ? 0.45 : 1.0

    signal clicked()
    signal cellHovered(bool inside)

    Loader {
        active: root.firstItem && root.selected
        // Force on top so that scrolling text is cut neatly.
        z: 12
        sourceComponent: leftRoundingComponent
    }

    // Only the active background is created as an optimization.
    Loader {
        // Sometimes drawing in order doesn't work correctly for some reason and gradient background doesn't cover the content
        // like it should. Therefore, we need to play around with z indices a bit in PropertyTable and here.
        z: root.gradient ? 1 : 0
        sourceComponent: root.gradient ? gradientBackgroundComponent : backgroundComponent
    }

    Component {
        id: leftRoundingComponent

        Item {
            width: leftRounding.width
            height: leftRounding.height

            // Background for semicircle.
            Rectangle {
                height: leftRounding.height
                width: leftRounding.width / 2
                color: Theme.categoryBackgroundColor
            }

            SemiCircle {
                id: leftRounding
                radius: root.radius
                color: root._backgroundColor
            }
        }
    }

    Component {
        id: backgroundComponent

        Rectangle {
            width: root.width
            height: root.height
            color: root._backgroundColor

            MouseArea {
                anchors.fill: parent
                hoverEnabled: true
                onClicked: root.clicked()
                onEntered: root.cellHovered(true)
                onExited: root.cellHovered(false)
            }
        }
    }

    // Backgrounds are also used to clip overflowing text from label on the left.
    // Avoids clip-property on the label itself, since it could cause performance issues if not used sparingly.
    // This also allows more customized style for the clipping.
    Component {
        id: gradientBackgroundComponent

        Rectangle {
            x: -root.width * 0.3
            width: root.width * 1.3
            height: root.height
            radius: root.lastItem ? root.radius : 0

            gradient: Gradient {
                orientation: Gradient.Horizontal
                GradientStop { position: 0.0; color: "#00000000" }
                GradientStop { position: 0.15; color: root._backgroundColor }
                GradientStop { position: 1.0; color: root._backgroundColor }
            }
        }
    }
}