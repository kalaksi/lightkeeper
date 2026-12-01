/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

import QtQuick
import Qt5Compat.GraphicalEffects


Item {
    id: root
    property bool antialiasing: false
    property alias source: image.source
    property color color: "transparent"
    property alias sourceSize: image.sourceSize

    Image {
        id: image
        anchors.fill: parent
        source: root.source
        antialiasing: root.antialiasing
    }

    // Transparent overlay has no visible effect, so it's not created at all as an optimization.
    Loader {
        anchors.fill: image
        active: root.color.a > 0

        sourceComponent: ColorOverlay {
            source: image
            color: root.color
            antialiasing: root.antialiasing
        }
    }
}
