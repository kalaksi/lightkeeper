/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

import Lightkeeper 1.0

import "../Text"
import "../StyleOverride"


LightkeeperDialog {
    id: root
    modal: true
    title: "Keyboard shortcuts"
    implicitWidth: 600
    implicitHeight: 700
    standardButtons: Dialog.Close

    Shortcut {
        id: nextTabShortcut
        enabled: false
        sequences: [StandardKey.NextChild]
    }

    Shortcut {
        id: previousTabShortcut
        enabled: false
        sequences: [StandardKey.PreviousChild]
    }

    // ScrollView doesn't have boundsBehavior so this is the workaround.
    Binding {
        target: scrollView.contentItem
        property: "boundsBehavior"
        value: Flickable.StopAtBounds
    }

    contentItem: ScrollView {
        id: scrollView
        anchors.margins: Theme.marginDialog
        anchors.topMargin: Theme.marginDialogTop
        anchors.bottomMargin: Theme.marginDialogBottom
        anchors.fill: parent
        ScrollBar.vertical.policy: ScrollBar.AlwaysOn

        ColumnLayout {
            id: rootColumn
            anchors.fill: parent
            anchors.rightMargin: Theme.marginScrollbar
            spacing: Theme.spacingTight

            BigText {
                text: "Details view"

                Layout.alignment: Qt.AlignHCenter
                Layout.bottomMargin: Theme.spacingNormal
            }

            Repeater {
                model: [
                    ["F5, Ctrl + R", "Refresh (not in terminal)"],
                    ["Ctrl or Alt + 1, 2, 3...", "Switch tabs"],
                    [nextTabShortcut.nativeText.replace(/\+/g, " + "), "Next tab"],
                    [previousTabShortcut.nativeText.replace(/\+/g, " + "), "Previous tab"],
                    ["Ctrl + Tab", "Switch between last two hosts"],
                    ["Ctrl + W", "Close tab (not in terminal)"],
                    ["Ctrl + T", "Open host shell in new tab\n(if linux-shell module is in use)"],
                    ["Ctrl + Y", "Open file browser in new tab"]
                ]

                Row {
                    NormalText {
                        width: root.implicitWidth * 0.5
                        text: modelData[0]
                    }

                    NormalText {
                        text: modelData[1]
                    }
                }
            }

            BigText {
                text: "File browser"

                Layout.alignment: Qt.AlignHCenter
                Layout.topMargin: Theme.spacingLoose
                Layout.bottomMargin: Theme.spacingNormal
            }

            Repeater {
                model: [
                    ["Ctrl + C", "Copy selected files"],
                    ["Ctrl + X", "Cut selected files"],
                    ["Ctrl + V", "Paste"],
                    ["Ctrl + F", "Filter file list"],
                ]

                Row {
                    NormalText {
                        width: root.implicitWidth * 0.5
                        text: modelData[0]
                    }

                    NormalText {
                        text: modelData[1]
                    }
                }
            }

            BigText {
                text: "Log viewer"

                Layout.alignment: Qt.AlignHCenter
                Layout.topMargin: Theme.spacingLoose
                Layout.bottomMargin: Theme.spacingNormal
            }

            Repeater {
                model: [
                    ["Down, J", "Next line"],
                    ["Up, K", "Previous line"],
                    ["Shift + Up/Down/J/K", "Extend line selection"],
                    ["Page down", "Jump multiple lines down"],
                    ["Page up ", "Jump multiple lines up"],
                    ["Ctrl + C, Y", "Copy selected lines"],
                    ["Ctrl + F, /", "Focus on search line"],
                    ["F3, N", "Next match"],
                    ["Shift + F3, Shift + N", "Previous match"],
                    ["G", "Go to top"],
                    ["Shift + G", "Go to bottom"]
                ]

                Row {
                    NormalText {
                        width: root.implicitWidth * 0.5
                        text: modelData[0]
                    }

                    NormalText {
                        text: modelData[1]
                    }
                }
            }

            BigText {
                text: "Terminal"

                Layout.alignment: Qt.AlignHCenter
                Layout.topMargin: Theme.spacingLoose
                Layout.bottomMargin: Theme.spacingNormal
            }

            Repeater {
                model: [
                    ["Ctrl + F, Ctrl + Shift + F", "Search terminal buffer"],
                    ["F3", "Next match"],
                    ["Shift + F3", "Previous match"],
                    ["Ctrl + Shift + C", "Copy selection to clipboard"],
                    ["Ctrl + Shift + V", "Paste from clipboard"],
                ]

                Row {
                    NormalText {
                        width: root.implicitWidth * 0.5
                        text: modelData[0]
                    }

                    NormalText {
                        text: modelData[1]
                    }
                }
            }

        }
    }
}