/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

import Lightkeeper 1.0

import "../Text"
import "../js/Utils.js" as Utils


LightkeeperDialog {
    id: root
    property int _daysLeft: 0

    title: "Lightkeeper Pro"
    implicitWidth: 640
    implicitHeight: 420
    standardButtons: Dialog.Close

    signal licenseKeyEntryRequested()

    onOpened: root._daysLeft = Utils.licenseDaysLeft(LK.metrics.licenseExpiry)

    contentItem: ColumnLayout {
        anchors.fill: parent
        anchors.margins: Theme.marginDialog
        anchors.topMargin: Theme.marginDialogTop
        anchors.bottomMargin: Theme.marginDialogBottom
        spacing: Theme.spacingLoose

        NormalText {
            visible: LK.metrics.licenseStatus === "expired" ||
                     (LK.metrics.licenseStatus === "valid" && LK.metrics.licenseExpiry > 0 && root._daysLeft <= 14)
            Layout.fillWidth: true
            wrapMode: Text.WordWrap
            font.bold: true
            text: LK.metrics.licenseStatus === "expired"
                ? "Your Lightkeeper Pro license has expired."
                : "Your Lightkeeper Pro license expires in " + root._daysLeft + " days."
        }

        ProLicenseInfo {
            Layout.fillWidth: true
            Layout.fillHeight: true
        }

        SmallText {
            Layout.fillWidth: true
            horizontalAlignment: Text.AlignHCenter
            textFormat: Text.RichText
            text: '<a href="#">Already have a license key?</a>'
            onLinkActivated: {
                root.close()
                root.licenseKeyEntryRequested()
            }

            MouseArea {
                anchors.fill: parent
                acceptedButtons: Qt.NoButton
                cursorShape: parent.hoveredLink ? Qt.PointingHandCursor : Qt.ArrowCursor
            }
        }
    }
}
