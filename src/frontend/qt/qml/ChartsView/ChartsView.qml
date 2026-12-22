/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

import Lightkeeper 1.0

import ".."
import "../Button"
import "../Dialog"
import "../Misc"
import "../Text"
import "../js/TextTransform.js" as TextTransform
import "../StyleOverride"


Item {
    id: root
    property string hostId: ""
    property int chartHeight: 180
    property int columnSpacing: Theme.spacingNormal
    property bool enableShortcuts: false
    property var _categories: []
    // Monitor payloads keyed by category. Rebuilt on refresh so charts appear after
    // host monitoring data arrives (common on first remote-core connect).
    property var _monitorsByCategory: ({})
    property bool _showEmptyCategories: true
    property bool _metricsUnavailable: false

    property int _periodSeconds: 3 * 24 * 60 * 60
    // Requested / toolbar range. Charts keep the previous window until series data arrives.
    property int _chartStartTimeSec: 0
    property int _chartEndTimeSec: 0
    property int _displayStartTimeSec: 0
    property int _displayEndTimeSec: 0
    // 0 = live window ending at now; higher = that many periods back.
    property int _periodOffset: 0
    readonly property string _chartRangeText: {
        if (root._chartEndTimeSec <= 0) {
            return ""
        }
        // Prefer Locale.toString over Qt.formatDateTime(..., Locale.ShortFormat):
        // ShortFormat == 1 == Qt.ISODate, so formatDateTime treats it as ISO.
        let locale = Qt.locale()
        let start = locale.toString(new Date(root._chartStartTimeSec * 1000), Locale.ShortFormat)
        let end = locale.toString(new Date(root._chartEndTimeSec * 1000), Locale.ShortFormat)
        return start + " - " + end
    }
    readonly property bool _proActive: LK.metrics.licenseStatus === "valid"
    // Free view is the last 7 days from now and Pro covers everything stored (90 days); do not page into older history.
    readonly property int _viewMaxSeconds: (root._proActive ? 90 : 7) * 24 * 60 * 60
    readonly property bool _canGoPrevious: {
        let nowSec = Math.floor(Date.now() / 1000)
        let earliest = nowSec - root._viewMaxSeconds
        let nextStart = root._chartStartTimeSec - root._periodSeconds
        return root._chartStartTimeSec > 0 && nextStart >= earliest
    }
    readonly property bool _canGoNext: root._periodOffset > 0

    signal refreshRequested()
    signal proLicenseDialogOpened()

    Component.onCompleted: {
        if (root.hostId !== "") {
            // TODO: enable more categories later after better support.
            // root._categories = LK.metrics.getCategories(root.hostId)
            root._categories = ["host", "storage"]
        }
        root.rebuildMonitors()
    }

    // ScrollView doesn't have boundsBehavior so this is the workaround.
    Binding {
        target: rootScrollView.contentItem
        property: "boundsBehavior"
        value: Flickable.StopAtBounds
    }

    WorkingSprite {
        visible: root._categories.length === 0
        scale: 1.5
        text: "Loading..."
    }

    NormalText {
        visible: root._metricsUnavailable && root._categories.length > 0
        text: "Light Metrics Server is not ready"
        color: Theme.textColorDark
        anchors.centerIn: parent
        anchors.verticalCenterOffset: -0.2 * parent.height
        z: 1
    }

    ToolBar {
        id: chartsToolBar
        anchors.top: parent.top
        anchors.left: parent.left
        anchors.right: parent.right
        height: 36

        background: BorderRectangle {
            backgroundColor: Theme.backgroundColor
            borderColor: Theme.borderColor
            borderBottom: 1
        }

        SmallText {
            anchors.right: chartRangeRow.left
            anchors.rightMargin: Theme.spacingNormal
            anchors.verticalCenter: parent.verticalCenter
            visible: chartRangeRow.visible && !root._canGoPrevious && !root._proActive
            z: 1
            text: '<a href="#">Get Pro</a>'
            textFormat: Text.RichText
            onLinkActivated: root.proLicenseDialogOpened()

            MouseArea {
                anchors.fill: parent
                acceptedButtons: Qt.NoButton
                cursorShape: parent.hoveredLink ? Qt.PointingHandCursor : Qt.ArrowCursor
            }
        }

        Row {
            id: chartRangeRow
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.verticalCenter: parent.verticalCenter
            spacing: Theme.spacingTight
            visible: root._chartRangeText !== ""
            z: 1

            ImageButton {
                anchors.verticalCenter: parent.verticalCenter
                size: 22
                flatButton: true
                imageSource: "qrc:/main/images/button/go-previous"
                enabled: root._canGoPrevious
                tooltip: "Previous period"
                onClicked: root.shiftChartRange(-1)
            }

            Text {
                anchors.verticalCenter: parent.verticalCenter
                text: root._chartRangeText
                color: Theme.textColor
                font.pointSize: Theme.fontSize
            }

            ImageButton {
                anchors.verticalCenter: parent.verticalCenter
                size: 22
                flatButton: true
                imageSource: "qrc:/main/images/button/go-next"
                enabled: root._canGoNext
                tooltip: "Next period"
                onClicked: root.shiftChartRange(1)
            }
        }

        RowLayout {
            width: parent.width
            height: parent.height
            anchors.top: parent.top
            spacing: Theme.spacingNormal

            Row {
                spacing: Theme.spacingNormal
                Layout.alignment: Qt.AlignVCenter

                Text {
                    text: "Threshold lines"
                    color: Theme.textColor
                    font.pointSize: Theme.fontSize
                    anchors.verticalCenter: parent.verticalCenter
                }

                Switch {
                    id: thresholdLinesSwitch
                    enabled: LK.coreWritable
                    checked: LK.config.showChartThresholdLines
                    onCheckedChanged: {
                        if (LK.coreWritable) {
                            LK.config.showChartThresholdLines = thresholdLinesSwitch.checked
                        }
                    }
                }
            }

            Item {
                Layout.fillWidth: true
            }

            Text {
                text: "Time period"
                color: Theme.textColor
                font.pointSize: Theme.fontSize
                Layout.alignment: Qt.AlignVCenter
            }

            ComboBox {
                id: periodComboBox
                model: ["24 hours", "3 days", "7 days"]
                property var _periodSecondsList: [
                    24 * 60 * 60,
                    3 * 24 * 60 * 60,
                    7 * 24 * 60 * 60,
                ]
                currentIndex: 1
                onCurrentIndexChanged: {
                    root._periodSeconds = _periodSecondsList[currentIndex]
                    if (root.hostId !== "") {
                        root.refreshContent()
                    }
                }
                Component.onCompleted: {
                    root._periodSeconds = _periodSecondsList[currentIndex]
                }
                font.pointSize: Theme.fontSize
                Layout.preferredWidth: 120
                Layout.alignment: Qt.AlignVCenter
            }
        }
    }

    ScrollView {
        id: rootScrollView
        visible: !root._metricsUnavailable
        anchors.top: chartsToolBar.bottom
        anchors.topMargin: Theme.spacingNormal
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        contentWidth: availableWidth
        clip: true

        GridLayout {
            id: grid
            // columns: Math.floor(parent.width / root.columnMinimumWidth)
            columns: 1
            columnSpacing: root.columnSpacing
            width: parent.width

            Repeater {
                model: root._categories

                GroupBox {
                    id: groupBox
                    required property var modelData
                    property alias categoryName: groupBox.modelData
                    property var _invocationIdToButton: ({})

                    leftPadding: Theme.spacingTight
                    rightPadding: Theme.spacingTight
                    Layout.fillWidth: true
                    Layout.preferredHeight: chartColumn.height
                    Layout.alignment: Qt.AlignTop

                    background: Rectangle {
                        color: Theme.categoryBackgroundColor
                    }

                    label: GroupBoxLabel {
                        id: groupBoxLabel
                        anchors.left: groupBox.left
                        anchors.right: groupBox.right

                        text: TextTransform.capitalize(groupBox.categoryName)
                        icon: Theme.categoryIcon(groupBox.categoryName)
                        color: Theme.categoryColor(groupBox.categoryName)
                    }

                    Grid {
                        id: chartColumn
                        anchors.left: parent.left
                        anchors.right: parent.right
                        anchors.top: parent.top
                        spacing: 0
                        columns: 2

                        Repeater {
                            model: root._monitorsByCategory[groupBox.categoryName] || []

                            Item {
                                id: chart
                                required property var modelData
                                property var monitoringData: modelData
                                property int invocationId: -1
                                // Array of chart data.
                                // Single array for single value charts, multiple arrays for multivalue charts.
                                property var chartDatas: []

                                width: chart.monitoringData.display_options.use_multivalue ? chartColumn.width : chartColumn.width / 2
                                height: chartGrid.height

                                Connections {
                                    target: root

                                    function onRefreshRequested() {
                                        chart.invocationId = LK.metrics.refreshCharts(
                                            root.hostId,
                                            chart.monitoringData.monitor_id,
                                            root._chartStartTimeSec,
                                            root._chartEndTimeSec)
                                        if (chart.invocationId === 0) {
                                            root._metricsUnavailable = true
                                        }
                                    }
                                }

                                Connections {
                                    target: LK.metrics

                                    function onDataReceived(invocationId, chartDataJson) {
                                        if (invocationId === chart.invocationId) {
                                            root._metricsUnavailable = false
                                            let chartData = JSON.parse(chartDataJson)[chart.monitoringData.monitor_id]
                                            if (chartData === undefined || chartData.length === 0) {
                                                return
                                            }

                                            let nextDatas = []
                                            if (chart.monitoringData.display_options.use_multivalue) {
                                                let labeledData = {};
                                                let validData = chartData.filter(item => item.label !== "")

                                                for (const data of validData) {
                                                    if (labeledData[data.label] === undefined) {
                                                        labeledData[data.label] = [];
                                                    }
                                                    labeledData[data.label].push({"t": data.time * 1000, "y": data.value});
                                                }

                                                nextDatas = Object.keys(labeledData).map(label => {
                                                    return {
                                                        label: chart.monitoringData.display_options.display_text + ": " + label,
                                                        data: labeledData[label]
                                                    }
                                                });
                                            }
                                            else {
                                                let newValues = chartData.map(item => { return {"t": item.time * 1000, "y": item.value} })
                                                nextDatas = [{
                                                    label: chart.monitoringData.display_options.display_text,
                                                    data: newValues
                                                }]
                                            }

                                            chart.applySeriesData(nextDatas)

                                            // console.log("Chart data for " + chart.monitoringData.display_options.display_text + ":" + JSON.stringify(chart.chartDatas))
                                        }
                                    }
                                }

                                Grid {
                                    id: chartGrid
                                    width: parent.width
                                    height: (root.chartHeight + Theme.spacingNormal) * rowCount
                                    columns: 2
                                    columnSpacing: Theme.spacingNormal

                                    property int rowCount: Math.ceil(chart.chartDatas.length / 2)

                                    Repeater {
                                        id: seriesRepeater
                                        model: chart.chartDatas

                                        LineChart {
                                            required property var modelData
                                            required property int index

                                            chartData: modelData.data
                                            title: modelData.label
                                            width: chartColumn.width / 2.05
                                            height: root.chartHeight
                                            yLabel: chart.monitoringData.display_options.unit
                                            yMin: chart.monitoringData.display_options.value_min
                                            yMax: chart.monitoringData.display_options.value_max
                                            showThresholdLines: LK.config.showChartThresholdLines
                                            warningLevel: chart.monitoringData.charts_warning_value
                                            criticalLevel: chart.monitoringData.charts_critical_value
                                            timeMin: root._displayStartTimeSec * 1000
                                            timeMax: root._displayEndTimeSec * 1000
                                        }
                                    }
                                }

                                // Keep LineChart delegates alive on refresh so Chart create animation
                                // only runs on first paint (or when series count changes), and to avoid
                                // the cost of destroying/recreating Chart.js canvases.
                                function applySeriesData(nextDatas) {
                                    let timeMin = root._chartStartTimeSec * 1000
                                    let timeMax = root._chartEndTimeSec * 1000
                                    if (chart.chartDatas.length === nextDatas.length && nextDatas.length > 0) {
                                        // Update each chart atomically so bound display times are not
                                        // applied while the previous series is still attached.
                                        for (let i = 0; i < nextDatas.length; i++) {
                                            let lineChart = seriesRepeater.itemAt(i)
                                            if (lineChart !== null) {
                                                lineChart.title = nextDatas[i].label
                                                lineChart.applyData(nextDatas[i].data, timeMin, timeMax)
                                            }
                                        }
                                        root._displayStartTimeSec = root._chartStartTimeSec
                                        root._displayEndTimeSec = root._chartEndTimeSec
                                    } else {
                                        root._displayStartTimeSec = root._chartStartTimeSec
                                        root._displayEndTimeSec = root._chartEndTimeSec
                                        chart.chartDatas = nextDatas
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    function rebuildMonitors() {
        let monitorsByCategory = {}
        for (const categoryName of root._categories) {
            monitorsByCategory[categoryName] = LK.metrics.getCategoryMonitorIds(root.hostId, categoryName)
                .map(monitorId => JSON.parse(LK.hosts.getMonitoringDataJson(root.hostId, monitorId)))
                .filter(monitor => monitor.display_options.use_with_charts)
        }

        let changed = root._categories.some(categoryName => {
            let nextIds = (monitorsByCategory[categoryName] || []).map(monitor => monitor.monitor_id).join(",")
            let previousIds = (root._monitorsByCategory[categoryName] || []).map(monitor => monitor.monitor_id).join(",")
            return nextIds !== previousIds
        })
        if (changed) {
            root._monitorsByCategory = monitorsByCategory
        }
    }

    function applyChartRange() {
        let nowSec = Math.floor(Date.now() / 1000)
        let endSec = nowSec - root._periodOffset * root._periodSeconds
        let startSec = endSec - root._periodSeconds
        if (startSec < 0) {
            startSec = 0
            endSec = Math.min(root._periodSeconds, nowSec)
            root._periodOffset = Math.max(0, Math.floor((nowSec - endSec) / root._periodSeconds))
        }
        root._chartEndTimeSec = endSec
        root._chartStartTimeSec = startSec
    }

    function shiftChartRange(direction) {
        // direction: -1 older, +1 newer
        let newOffset = root._periodOffset - direction
        if (newOffset < 0) {
            return
        }
        let nowSec = Math.floor(Date.now() / 1000)
        let endSec = nowSec - newOffset * root._periodSeconds
        let startSec = endSec - root._periodSeconds
        if (startSec < nowSec - root._viewMaxSeconds) {
            return
        }
        root._periodOffset = newOffset
        root.applyChartRange()
        root._metricsUnavailable = false
        root.refreshRequested()
    }

    function refreshContent() {
        root._periodOffset = 0
        root.applyChartRange()
        console.log("Refreshing charts for host: " + root.hostId)
        root.rebuildMonitors()
        root._metricsUnavailable = false
        root.refreshRequested()
    }

    function activate() {
        root.enableShortcuts = true
        // Series were dropped on deactivate; refetch on the next tick.
        Qt.callLater(root.refreshContent)
    }

    function deactivate() {
        root.enableShortcuts = false
        // Free Chart.js canvases while the tab shell stays open. activate() refetches.
        root._monitorsByCategory = ({})
    }
}