/*
 * SPDX-FileCopyrightText: Copyright (C) 2025 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts

import Lightkeeper 1.0
import Lighthouse.LazyTabStack 1.0

import ".."
import "../ChartsView"


Item {
    id: root
    required property string hostId
    property bool enableShortcuts: root.visible
    property bool showCharts: LK.config.showCharts
    property var _tabStacks: ({})
    property var _tabIndexByHost: ({})
    // Oldest host id first; touched hosts move to the end.
    property var _hostStackOrder: []
    property int _maxCachedHostStacks: 5
    property string _previousHostId: ""
    property bool _refreshingHost: false

    // Updated from the active LazyTabStack; not derived from _tabStacks (not reactive).
    property Item currentTabContent: null


    signal closeClicked()
    signal maximizeClicked()
    signal minimizeClicked()
    signal customCommandsDialogOpened()
    signal categoryConfigDialogOpened(string categoryName)
    signal proLicenseDialogOpened()


    onHostIdChanged: {
        if (root._previousHostId !== "" && root._previousHostId in root._tabStacks) {
            root._tabStacks[root._previousHostId].deactivateAll()
        }

        if (root.hostId === "") {
            root._previousHostId = ""
            return
        }

        // Cached stacks stay mounted and already receive monitor updates; only rebuild content on first create.
        let refreshContent = !(root.hostId in root._tabStacks)
        if (refreshContent) {
            root._createHostStack(root.hostId)
        }

        root.refresh(refreshContent)
        root._touchHostStackOrder(root.hostId)
        root._previousHostId = root.hostId
    }

    onShowChartsChanged: {
        // Tab layout depends on showCharts (e.g. after connecting to a remote core).
        let hostIds = root._hostStackOrder.slice()
        for (let hostId of hostIds) {
            root._destroyHostStack(hostId)
        }
        root._previousHostId = ""
        if (root.hostId !== "") {
            root.hostIdChanged()
        }
    }

    Connections {
        target: LK.command

        function onTextViewOpened(title, commandId, commandParams) {
            let tabHostId = root.hostId
            let stack = root._tabStacks[tabHostId]
            stack.addLazyTab(root.uniqueTabTitle(stack, title), function(shell) {
                let component = textView.createObject(shell, {
                    hostId: tabHostId,
                    commandId: commandId,
                    commandParams: commandParams,
                })
                component.anchors.fill = shell
                return component
            })
        }

        function onLogsViewOpened(showTimeControls, title, commandId, commandParams) {
            let tabHostId = root.hostId
            let stack = root._tabStacks[tabHostId]
            stack.addLazyTab(root.uniqueTabTitle(stack, title), function(shell) {
                let component = logView.createObject(shell, {
                    hostId: tabHostId,
                    commandId: commandId,
                    commandParams: commandParams,
                    showTimeControls: showTimeControls,
                })
                component.anchors.fill = shell
                return component
            })
        }

        // For integrated text editor (not external).
        function onTextEditorViewOpened(headerText, commandId, remoteFilePath) {
            let tabHostId = root.hostId
            let stack = root._tabStacks[tabHostId]
            stack.addLazyTab(root.uniqueTabTitle(stack, headerText), function(shell) {
                let editorComponent = textEditorView.createObject(shell, {
                    hostId: tabHostId,
                    commandId: commandId,
                    remoteFilePath: remoteFilePath,
                })
                editorComponent.anchors.fill = shell
                editorComponent.closeTabRequested.connect(function() {
                    if (tabHostId in root._tabStacks) {
                        root._tabStacks[tabHostId].closeTabByContent(editorComponent)
                    }
                })
                return editorComponent
            })
        }

        // For integrated terminal.
        function onTerminalViewOpened(title, command) {
            let commandCopy = command.slice()
            let stack = root._tabStacks[root.hostId]
            stack.addLazyTab(root.uniqueTabTitle(stack, title), function(shell) {
                let component = terminalView.createObject(shell, {})
                component.anchors.fill = shell
                component.open(commandCopy)
                return component
            })
        }

        // For file browser.
        function onFileBrowserOpened(directory) {
            let tabHostId = root.hostId
            let stack = root._tabStacks[tabHostId]
            stack.addLazyTab(root.uniqueTabTitle(stack, "File browser"), function(shell) {
                let component = fileBrowserView.createObject(shell, {
                    hostId: tabHostId,
                    initialPath: directory,
                })
                component.anchors.fill = shell
                return component
            })
        }

        function onCommandOutputViewOpened(invocationId, title, text, errorText, progress) {
            let stack = root._tabStacks[root.hostId]
            stack.addLazyTab(root.uniqueTabTitle(stack, title), function(shell) {
                let component = commandOutputView.createObject(shell, {
                    pendingInvocation: invocationId,
                    text: text,
                    errorText: errorText,
                    progress: progress,
                })
                component.anchors.fill = shell
                return component
            })
        }
    }

    Connections {
        target: LK.hosts

        function onUpdateReceived(hostId) {
            if (hostId === root.hostId) {
                let inProgress = LK.hosts.getPendingMonitorCount(hostId) > 0
                if (inProgress && !root._refreshingHost) {
                    root._refreshingHost = true
                } else if (!inProgress && root._refreshingHost) {
                    root._refreshingHost = false

                    // Refresh charts tab after all monitoring data is received.
                    // Skip if its content hasn't been created (deferred) yet.
                    let chartsTabIndex = 0
                    let stack = root._tabStacks[root.hostId]
                    let chartsContent = stack.contentAt(chartsTabIndex)
                    if (root.showCharts && mainViewHeader.tabIndex === chartsTabIndex &&
                        chartsContent !== null) {
                        chartsContent.refreshContent()
                    }
                }
            }
        }
    }

    Rectangle {
        anchors.fill: parent
        color: Theme.backgroundColor
    }

    Header {
        id: mainViewHeader
        showMinimizeButton: true
        showMaximizeButton: true
        showRefreshButton: {
            const content = root.currentTabContent
            return content !== null && content.refreshContent !== undefined
        }
        showCharts: root.showCharts
        hostId: root.hostId

        onRefreshClicked: {
            const content = root.currentTabContent
            if (content !== null && content.refreshContent !== undefined) {
                content.refreshContent()
            }
        }
        onMaximizeClicked: root.maximizeClicked()
        onMinimizeClicked: root.minimizeClicked()
        onCloseClicked: root.close()

        onTabClosed: function(tabIndex) {
            root.closeTab(tabIndex)
        }

        onTabChanged: function(oldIndex, newIndex) {
            if (!(root.hostId in root._tabStacks)) {
                return
            }
            let stack = root._tabStacks[root.hostId]
            if (newIndex < 0 || newIndex >= stack.tabTitles.length) {
                return
            }
            stack.selectTab(newIndex)
            root._tabIndexByHost[root.hostId] = newIndex
        }
    }

    StackLayout {
        id: tabStackContainer
        anchors.top: mainViewHeader.bottom
        anchors.bottom: root.bottom
        anchors.left: root.left
        anchors.right: root.right
        anchors.topMargin: Theme.spacingNormal
        anchors.leftMargin: Theme.spacingNormal
        anchors.rightMargin: Theme.spacingTight
        anchors.bottomMargin: 1
    }

    Component {
        id: workingSpriteIndicator

        WorkingSprite {
            scale: 1.5
        }
    }

    Component {
        id: hostTabStackComponent

        LazyTabStack {
            property int parentStackIndex: -1
            loadingIndicator: workingSpriteIndicator

            onCurrentIndexChanged: {
                if (root.hostId in root._tabStacks && root._tabStacks[root.hostId] === this) {
                    mainViewHeader.selectTab(currentIndex)
                }
            }

            onCurrentContentChanged: {
                if (root.hostId in root._tabStacks && root._tabStacks[root.hostId] === this) {
                    root.currentTabContent = currentContent
                }
            }

            onTabTitlesChanged: {
                if (root.hostId in root._tabStacks && root._tabStacks[root.hostId] === this) {
                    mainViewHeader.setTabs(tabTitles, currentIndex)
                }
            }

            onContentActivated: function(content) {
                if (content.activate !== undefined) {
                    content.activate()
                }
            }
            onContentDeactivated: function(content) {
                if (content.deactivate !== undefined) {
                    content.deactivate()
                }
            }
            onContentClosing: function(content) {
                if (content.close !== undefined) {
                    content.close()
                }
            }
        }
    }

    Component {
        id: detailsMainView

        HostDetailsMainView {
            onCustomCommandsDialogOpened: {
                root.customCommandsDialogOpened()
            }
            onCategoryConfigDialogOpened: function(categoryName) {
                root.categoryConfigDialogOpened(categoryName)
            }
        }
    }

    Component {
        id: textView

        HostDetailsTextView {
        }
    }

    Component {
        id: logView

        HostDetailsLogView {
        }
    }

    Component {
        id: textEditorView

        HostDetailsCodeEditorView {
            onSaved: function(commandId, remoteFilePath, content) {
                pendingInvocation = LK.command.saveAndUploadFile(
                    root.hostId, commandId, remoteFilePath, content, false)
            }
            onClosed: function(remoteFilePath) {
                LK.command.removeCachedFile(root.hostId, remoteFilePath)
            }
        }
    }

    Component {
        id: terminalView

        HostDetailsTerminalView {
        }
    }

    Component {
        id: fileBrowserView

        HostDetailsFileBrowserView {
        }
    }

    Component {
        id: chartsView

        ChartsView {
        }
    }

    Component {
        id: commandOutputView

        HostDetailsCommandOutputView {
        }
    }

    Shortcut {
        // Only the host details tab. Other tabs (editor, terminal, etc.) need Escape themselves.
        enabled: root.enableShortcuts &&
                 mainViewHeader.tabIndex === (root.showCharts ? 1 : 0)
        sequences: [StandardKey.Cancel]
        onActivated: root.close()
    }

    Shortcut {
        // Disabled in terminal so Ctrl+W reaches the shell (delete-word).
        // Check a content flag; instanceof fails under ComponentBehavior Bound.
        enabled: root.enableShortcuts &&
                 !(root.currentTabContent && root.currentTabContent.disableCloseShortcut === true)
        sequences: [StandardKey.Close]
        // Close current tab.
        onActivated: root.closeTab(mainViewHeader.tabIndex)
    }

    Shortcut {
        enabled: root.enableShortcuts
        sequences: ["Alt+1", "Ctrl+1"]
        onActivated: mainViewHeader.selectTab(0)
    }

    Shortcut {
        enabled: root.enableShortcuts
        sequences: ["Alt+2", "Ctrl+2"]
        onActivated: mainViewHeader.selectTab(1)
    }

    Shortcut {
        enabled: root.enableShortcuts
        sequences: ["Alt+3", "Ctrl+3"]
        onActivated: mainViewHeader.selectTab(2)
    }

    Shortcut {
        enabled: root.enableShortcuts
        sequences: ["Alt+4", "Ctrl+4"]
        onActivated: mainViewHeader.selectTab(3)
    }

    Shortcut {
        enabled: root.enableShortcuts
        sequences: ["Alt+5", "Ctrl+5"]
        onActivated: mainViewHeader.selectTab(4)
    }

    Shortcut {
        enabled: root.enableShortcuts
        sequences: ["Alt+6", "Ctrl+6"]
        onActivated: mainViewHeader.selectTab(5)
    }

    Shortcut {
        enabled: root.enableShortcuts
        sequences: ["Alt+7", "Ctrl+7"]
        onActivated: mainViewHeader.selectTab(6)
    }

    Shortcut {
        enabled: root.enableShortcuts
        sequences: ["Alt+8", "Ctrl+8"]
        onActivated: mainViewHeader.selectTab(7)
    }

    Shortcut {
        enabled: root.enableShortcuts
        sequences: ["Alt+9", "Ctrl+9"]
        onActivated: mainViewHeader.selectTab(8)
    }

    Shortcut {
        enabled: root.enableShortcuts && mainViewHeader.tabs.length > 1
        sequences: [StandardKey.NextChild]
        onActivated: mainViewHeader.selectTab((mainViewHeader.tabIndex + 1) % mainViewHeader.tabs.length)
    }

    Shortcut {
        enabled: root.enableShortcuts && mainViewHeader.tabs.length > 1
        sequences: [StandardKey.PreviousChild]
        onActivated: {
            let tabCount = mainViewHeader.tabs.length
            mainViewHeader.selectTab((mainViewHeader.tabIndex + tabCount - 1) % tabCount)
        }
    }

    Shortcut {
        enabled: root.enableShortcuts &&
                 !(root.currentTabContent && root.currentTabContent.disableRefreshShortcut === true)
        sequences: [StandardKey.Refresh, "Ctrl+R"]
        onActivated: {
            let content = root.currentTabContent
            if (content !== null && content.refreshContent !== undefined) {
                content.refreshContent()
            }
        }
    }

    Shortcut {
        enabled: root.enableShortcuts
        sequence: "Ctrl+T"
        onActivated: LK.command.executeConfirmed("", root.hostId, "linux-shell", {})
    }

    Shortcut {
        enabled: root.enableShortcuts &&
                 !(root.currentTabContent && root.currentTabContent.disableFileBrowserShortcut === true)
        sequence: "Ctrl+Y"
        onActivated: LK.command.executeConfirmed("", root.hostId, "_internal-filebrowser-ls", ["/"])
    }


    function refresh(refreshContent) {
        if (refreshContent === undefined) {
            refreshContent = true
        }
        if (!(root.hostId in root._tabStacks)) {
            return
        }
        let stack = root._tabStacks[root.hostId]
        let hostTabIndex = root.showCharts ? 1 : 0
        let hostContent = stack.contentAt(hostTabIndex)
        if (refreshContent && hostContent !== null) {
            hostContent.refresh()
        }
        else if (hostContent !== null) {
            hostContent.refreshCustomCommands()
        }

        let savedIdx = getLastTabIndex()
        tabStackContainer.currentIndex = stack.parentStackIndex
        mainViewHeader.setTabs(stack.tabTitles, savedIdx)
        stack.selectTab(savedIdx)
        root.currentTabContent = stack.currentContent
        root._tabIndexByHost[root.hostId] = savedIdx
    }

    function getLastTabIndex() {
        let defaultTabIndex = root.showCharts ? 1 : 0
        let stack = root._tabStacks[root.hostId]
        let tabCount = stack.tabTitles.length
        let lastTabIndex = root._tabIndexByHost[root.hostId]
        let result = (lastTabIndex !== undefined && lastTabIndex >= 0 && lastTabIndex < tabCount) ? lastTabIndex : defaultTabIndex
        return result
    }

    function closeTab(tabIndex) {
        if (root.hostId in root._tabStacks) {
            root._tabStacks[root.hostId].closeTab(tabIndex)
        }
    }

    function uniqueTabTitle(stack, title) {
        const similarTabs = stack.tabTitles.filter(tabTitle => tabTitle.startsWith(title)).length
        if (similarTabs > 0) {
            return `${title} (${similarTabs + 1})`
        }
        return title
    }

    function close() {
        if (root.hostId in root._tabStacks) {
            root._tabStacks[root.hostId].deactivateAll()
        }

        root.closeClicked()
    }

    function _touchHostStackOrder(hostId) {
        root._hostStackOrder = root._hostStackOrder.filter(id => id !== hostId)
        root._hostStackOrder.push(hostId)
    }

    function _reindexHostStacks() {
        for (let i = 0; i < tabStackContainer.children.length; i++) {
            tabStackContainer.children[i].parentStackIndex = i
        }
    }

    // True if any loaded tab content opted out of host-stack cache eviction.
    function _hostStackBlocksCacheEviction(hostId) {
        let stack = root._tabStacks[hostId]
        for (let i = 0; i < stack.tabTitles.length; i++) {
            let content = stack.contentAt(i)
            if (content !== null && content.blocksCacheEviction === true) {
                return true
            }
        }
        return false
    }

    function _createHostStack(hostId) {
        // Evict before create so peak cache size stays at _maxCachedHostStacks.
        // Tabs with blocksCacheEviction (terminal, file browser, etc.) keep the host cached.
        while (root._hostStackOrder.length >= root._maxCachedHostStacks) {
            let evictHostId = ""
            for (let candidateHostId of root._hostStackOrder) {
                if (!root._hostStackBlocksCacheEviction(candidateHostId)) {
                    evictHostId = candidateHostId
                    break
                }
            }
            if (evictHostId === "") {
                break
            }
            root._destroyHostStack(evictHostId)
        }

        let stack = hostTabStackComponent.createObject(tabStackContainer, {
            parentStackIndex: tabStackContainer.children.length,
        })
        root._tabStacks[hostId] = stack

        if (root.showCharts) {
            stack.addLazyTab("qrc:/main/images/button/charts", function(shell) {
                let component = chartsView.createObject(shell, {
                    hostId: hostId,
                })
                component.anchors.fill = shell
                component.proLicenseDialogOpened.connect(root.proLicenseDialogOpened)
                return component
            }, {
                select: false,
                canClose: false,
            })
        }

        stack.addTab(hostId, detailsMainView.createObject(null, {
            hostId: hostId,
        }), {
            select: false,
            canClose: false,
        })
    }

    function _destroyHostStack(hostId) {
        if (!(hostId in root._tabStacks)) {
            return
        }
        let stack = root._tabStacks[hostId]
        stack.deactivateAll()
        stack.parent = null
        delete root._tabStacks[hostId]
        delete root._tabIndexByHost[hostId]
        root._hostStackOrder = root._hostStackOrder.filter(id => id !== hostId)
        stack.destroy()
        root._reindexHostStacks()
    }
}
