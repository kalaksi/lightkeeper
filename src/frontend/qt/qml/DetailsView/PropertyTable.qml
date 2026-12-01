/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

import QtQuick
import QtQuick.Controls
import Qt.labs.qmlmodels

import Lightkeeper 1.0

import "../Text"
import "../js/ValueUnit.js" as ValueUnit
import "../StyleOverride"


// Table for displaying monitoring data and command buttons.
TableView {
    id: root 
    property string category: ""
    // MonitoringDatas as QVariants.
    property var monitoring_datas: []
    // CommandDatas as QVariants.
    property var command_datas: []

    // Number of the row that has command row menu expanded.
    // Only one menu can be open at a time.
    property int expandedCommandRow: -1
    property int selectedRow: -1

    // TODO: use selectionBehavior etc. after upgrading to Qt >= 6.4
    boundsBehavior: Flickable.StopAtBounds
    onWidthChanged: forceLayout()
    onHeightChanged: forceLayout()
    clip: true
    topMargin: Theme.spacingTight
    bottomMargin: Theme.spacingTight

    rowHeightProvider: root.model.getRowHeight

    model: PropertyTableModel {
        monitoring_datas: root.monitoring_datas
        command_datas: root.command_datas
        display_options: Theme.getDisplayOptions()
    }


    signal buttonClicked(string buttonId, string commandId, var params)
    signal buttonProgressUpdated(string buttonId, int progress)


    ScrollBar.vertical: ScrollBar {
        id: scrollBar
        policy: ScrollBar.AsNeeded
    }

    delegate: DelegateChooser {
        id: delegateChooser

        // First delegate is used for labels and descriptions.
        DelegateChoice {
            column: 0
            delegate: PropertyTableCell {
                firstItem: true
                selected: root.selectedRow === row && !isSeparator
                rowAcknowledged: !isSeparator && root.model.get_row_acknowledged(row)
                onClicked: toggleRow(row)
                implicitWidth: root.width * root.model.get_column_width(row, column)

                property string separatorLabel: root.model.get_separator_label(row)
                property bool isSeparator: separatorLabel !== ""
                property var labelAndDescription: JSON.parse(model.value)
                // Gradient blocks part of the effective display width so compensate here for scrolling detection.
                property int scrollableWidth: implicitWidth - 20


                // Header text for multivalues.
                Label {
                    visible: parent.isSeparator
                    anchors.bottom: parent.bottom
                    bottomPadding: 8
                    width: root.width
                    
                    horizontalAlignment: Text.AlignHCenter
                    text: parent.separatorLabel

                    background: Rectangle {
                        width: parent.width
                        height: 2
                        anchors.bottom: parent.bottom
                        gradient: Gradient {
                            orientation: Gradient.Horizontal
                            GradientStop { position: 0.0; color: Theme.categoryBackgroundColor }
                            GradientStop { position: 0.5; color: "#606060" }
                            GradientStop { position: 1.0; color: Theme.categoryBackgroundColor }
                        }
                    }
                }

                Column {
                    visible: !parent.isSeparator
                    anchors.verticalCenter: parent.verticalCenter
                    spacing: -3
                    padding: 0
                    leftPadding: parent.radius
                    z: 0

                    ScrollableNormalText {
                        id: labelComponent
                        width: parent.parent.scrollableWidth
                        text: parent.parent.labelAndDescription.label
                        scrollAnimation: root.selectedRow === row
                    }

                    ScrollableSmallerText {
                        visible: parent.parent.labelAndDescription.description !== ""
                        opacity: 0.7
                        width: parent.parent.scrollableWidth
                        text: parent.parent.labelAndDescription.description
                        scrollAnimation: root.selectedRow === row
                    }
                }
            }
        }

        // Second delegate is used for values and tags.
        DelegateChoice {
            column: 1
            delegate: PropertyTableCell {
                id: valueCell
                gradient: true
                selected: root.selectedRow === row && !isSeparator
                rowAcknowledged: !isSeparator && root.model.get_row_acknowledged(row)
                onClicked: toggleRow(row)

                property bool isSeparator: root.model.get_separator_label(row) !== ""
                property var styledValue: JSON.parse(model.value)

                visible: !isSeparator
                implicitWidth: root.width * root.model.get_column_width(row, column)

                Row {
                    width: parent.width
                    anchors.verticalCenter: parent.verticalCenter
                    spacing: Theme.spacingTight
                    z: 2

                    Loader {
                        anchors.verticalCenter: parent.verticalCenter
                        sourceComponent: {
                            switch (valueCell.styledValue.display_options.display_style) {
                                case "ProgressBar": return progressBarComponent
                                case "Text": return textComponent
                                case "CriticalityLevel": return criticalityComponent
                                default: return null
                            }
                        }
                    }

                    Repeater {
                        model: styledValue.data_point.tags

                        PillText {
                            anchors.verticalCenter: parent.verticalCenter
                            text: modelData
                            pillColor: Theme.colorForCriticality("Info")
                        }
                    }
                }

                Component {
                    id: progressBarComponent

                    Row {
                        spacing: Theme.spacingNormal

                        ProgressBar {
                            id: progressBar
                            anchors.verticalCenter: parent.verticalCenter
                            width: valueCell.width * 0.6
                            height: 6
                            value: valueCell.styledValue.data_point.value_float / 100.0

                            // The color can be wrong on some platforms and progress bar invisible, so force color.
                            // This can also later be used to set color according to criticality level.
                            contentItem: Rectangle {
                                implicitHeight: progressBar.height
                                implicitWidth: progressBar.width
                                color: "#202020"
                                radius: 4

                                Rectangle {
                                    height: parent.height
                                    width: progressBar.visualPosition * parent.width
                                    color: palette.highlight
                                    radius: parent.radius
                                }
                            }
                        }

                        SmallerText {
                            text: valueCell.styledValue.data_point.value
                            anchors.verticalCenter: parent.verticalCenter
                            lineHeight: 0.9
                        }
                    }
                }

                Component {
                    id: textComponent

                    SmallText {
                        text: ValueUnit.AsText(valueCell.styledValue.data_point.value, valueCell.styledValue.display_options.unit)
                        lineHeight: 0.9
                    }
                }

                Component {
                    id: criticalityComponent

                    PillText {
                        text: ValueUnit.AsText(valueCell.styledValue.data_point.value, valueCell.styledValue.display_options.unit)
                        pillColor: Theme.colorForCriticality(valueCell.styledValue.data_point.criticality)
                    }
                }
            }
        }

        DelegateChoice {
            column: 2
            delegate: PropertyTableCell {
                id: commandCell
                selected: root.selectedRow === row && !isSeparator
                onClicked: toggleRow(row)
                lastItem: true

                property bool isSeparator: root.model.get_separator_label(row) !== ""
                property var parsedCommands: JSON.parse(model.value)
                property real _marginRight: scrollBar.width + 8

                visible: !isSeparator
                implicitWidth: root.width * root.model.get_column_width(row, column)

                // Row-level command buttons, aligned to the right.
                Loader {
                    active: parsedCommands.length > 0
                    anchors.verticalCenter: parent.verticalCenter
                    anchors.right: parent.right
                    // TODO: how to account for scrollbar so margin is not used when scrollbar is not visible?
                    // For scrollbar.
                    anchors.rightMargin: _marginRight
                    z: 2
                    sourceComponent: commandButtonRowComponent
                }

                Component {
                    id: commandButtonRowComponent

                    CommandButtonRow {
                        id: commandButtonRow
                        size: Math.min(commandCell.height, 28)
                        collapsible: true
                        menuTooltip: "More commands..."
                        commands: commandCell.parsedCommands
                        forceCollapse: root.expandedCommandRow !== row
                        onExpanded: {
                            root.expandedCommandRow = row
                        }

                        onClicked: function(buttonId, commandId, params) {
                            root.buttonClicked(buttonId, commandId, params)
                        }

                        Connections {
                            target: root

                            function onButtonProgressUpdated(buttonId, progress) {
                                commandButtonRow.updateProgress(buttonId, progress)
                            }
                        }
                    }
                }
            }
        }
    }

    function updateProgress(buttonId, progress) {
        root.buttonProgressUpdated(buttonId, progress)
    }

    function toggleRow(row) {
        if (selectedRow === row) {
            selectedRow = -1
        } else {
            selectedRow = row
        }
    }
}
