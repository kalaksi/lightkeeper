/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

import QtQuick
import QtQuick.Layouts
import QtQuick.Controls

import Lightkeeper 1.0

import "../Text"
import "../js/Utils.js" as Utils

ColumnLayout {
    id: root
    property bool coreWritable: true
    property string _savedKey: ""
    readonly property string _expiryDate: new Date(LK.metrics.licenseExpiry * 1000).toISOString().slice(0, 10)
    readonly property int _labelWidth: Math.max(statusLabel.implicitWidth, licenseKeyLabel.implicitWidth)
    readonly property int _labelGap: Theme.spacingLoose * 3

    spacing: Theme.spacingLoose

    RowLayout {
        Layout.fillWidth: true
        spacing: root._labelGap

        Label {
            id: statusLabel
            text: "Status"
            Layout.preferredWidth: root._labelWidth
        }

        NormalText {
            text: {
                switch (LK.metrics.licenseStatus) {
                    case "valid":
                        if (LK.metrics.licenseExpiry === 0) {
                            return "Active, no expiry"
                        }
                        return "Active until " + root._expiryDate +
                               " (" + Utils.licenseDaysLeft(LK.metrics.licenseExpiry) + " days left)"
                    case "expired":
                        return "Expired"
                    case "revoked":
                        return "Revoked"
                    case "invalid":
                        return "Invalid license key"
                    default:
                        return root._savedKey !== "" ? "Not checked yet" : "Not activated"
                }
            }
        }
    }

    RowLayout {
        Layout.fillWidth: true
        spacing: root._labelGap

        Label {
            id: licenseKeyLabel
            text: "License key"
            Layout.preferredWidth: root._labelWidth
        }

        TextField {
            id: licenseKeyField
            enabled: root.coreWritable
            placeholderText: "LKP1-..."
            onAccepted: activateButton.clicked()

            Layout.fillWidth: true
        }

        Button {
            id: activateButton
            text: "Activate"
            // Empty field clears a saved key; otherwise set/replace the key.
            enabled: root.coreWritable && (licenseKeyField.text.trim() !== "" || root._savedKey !== "")
            Layout.preferredHeight: licenseKeyField.implicitHeight
            Layout.alignment: Qt.AlignVCenter
            onClicked: {
                if (!root.coreWritable) {
                    return
                }
                let key = licenseKeyField.text.trim()
                if (key !== "") {
                    LK.config.showCharts = true
                }
                LK.config.setLicenseKey(key)
                LK.reload()
                root.loadFromConfig()
            }
        }
    }

    ProLicenseInfo {
        Layout.fillWidth: true
        Layout.fillHeight: true
        Layout.topMargin: Theme.spacingLoose
    }

    function loadFromConfig() {
        root._savedKey = LK.config.getPreferences().licenseKey
        licenseKeyField.text = root._savedKey
    }
}
