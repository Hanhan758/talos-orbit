import SwiftUI

struct AppsView: View {
    private enum AppDisplay: Hashable { case list, grid, bubbles }

    private struct StopRequest: Equatable {
        let pid: UInt32
        let name: String
        let endpoints: [String]
        let stopToken: String

        // 停止操作针对整个进程，核对范围必须覆盖搜索结果外的监听项。
        init?(pid: UInt32, entries: [DevPortEntry]) {
            guard let group = PortProcess.groups(entries).first(where: { $0.id == pid }),
                  group.manageable, let token = group.first.stopToken else { return nil }
            self.pid = pid
            name = group.first.processName
            stopToken = token
            endpoints = group.endpoints
        }
    }

    @ObservedObject var state: AppState
    @State private var showAppGrid = false
    @State private var portSearch = ""
    @State private var applicationStatus: AppInventoryStatus?
    @State private var startupStatus: AppInventoryStatus?
    @State private var portStatus: AppInventoryStatus?
    @State private var pendingStop: StopRequest?

    private var t: TalosTheme { state.theme }
    private let caption = Font.system(size: TalosTheme.typeBodySm)
    private var readOnly: Bool { state.isExecutingMutation || state.gateStatus?.locked == true }

    private var appDisplay: Binding<AppDisplay> {
        Binding(get: {
            state.appsBubbleMode ? .bubbles : (showAppGrid ? .grid : .list)
        }, set: { mode in
            state.appsBubbleMode = mode == .bubbles
            showAppGrid = mode == .grid
        })
    }

    var body: some View {
        VStack(spacing: 0) {
            toolbar.padding(.horizontal, 20).padding(.vertical, 14)
            if isLoading {
                TalosBallLoadingView(title: loadingTitle, isDark: state.isDarkMode, ballSize: 156, theme: t)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                switch state.appsSubTab {
                case .uninstall: uninstallPane
                case .orphans: planPane(state.orphansPlan, selection: $state.selectedOrphanIds, updates: false)
                case .devTools: devToolsPane
                case .ports: portsPane
                case .startup: startupPane
                case .updates: planPane(state.updatesPlan, selection: $state.selectedUpdateIds, updates: true)
                }
            }
        }
        .font(.system(size: TalosTheme.typeBodyMd))
        .foregroundStyle(t.textPrimary)
        .onChange(of: state.appsSubTab, initial: true) { _, tab in
            // 侧栏直达和在应用页之间切换共用一次加载。端口会随进程变化，每次进入都刷新。
            switch tab {
            case .uninstall where state.installedApps.isEmpty,
                 .orphans where state.orphansPlan == nil,
                 .devTools where state.devTools.isEmpty,
                 .startup where state.startupEntries.isEmpty,
                 .updates where state.updatesPlan == nil, .ports:
                if !isLoading { refresh() }
            default: break
            }
        }
        .onChange(of: state.isLoadingApps, initial: true) { _, loading in
            guard !loading, !state.selectedAppPaths.isEmpty else { return }
            let selectable = state.installedApps.filter { !$0.protected && !$0.running }
            state.selectedAppPaths.formIntersection(selectable.map(\.path))
        }
        .alert("停止进程？", isPresented: Binding(
            get: { pendingStop != nil },
            set: { if !$0 { pendingStop = nil } }
        ), presenting: pendingStop) { request in
            Button("取消", role: .cancel) {}
            Button("停止进程", role: .destructive) {
                guard !readOnly, !state.isLoadingPorts,
                      StopRequest(pid: request.pid, entries: state.devPorts) == request else {
                    state.bannerError = "进程、监听端口或管理权限已变化，请刷新后重新核对。"
                    return
                }
                state.stopDevProcess(pid: request.pid, stopToken: request.stopToken)
            }
        } message: { request in
            let ports = request.endpoints.joined(separator: "、")
            Text("将向 \(request.name)（PID \(String(request.pid))）发送 SIGTERM。\n\n该进程当前监听 \(ports)。进程退出会中断所有连接，未保存的工作可能丢失。")
        }
    }

    private var isLoading: Bool {
        switch state.appsSubTab {
        case .uninstall: state.isLoadingApps
        case .orphans: state.isScanningOrphans
        case .devTools: state.isLoadingDevTools
        case .ports: state.isLoadingPorts
        case .startup: state.isLoadingStartup
        case .updates: state.isScanningUpdates
        }
    }

    private var loadingTitle: String {
        switch state.appsSubTab {
        case .uninstall: "正在读取应用和占用空间…"
        case .orphans: "正在比对资源库与已安装应用…"
        case .devTools: "正在检测开发工具版本…"
        case .ports: "正在读取监听端口…"
        case .startup: "正在检查当前用户的启动项…"
        case .updates: "正在检查 Homebrew 更新…"
        }
    }

    private func refresh() {
        switch state.appsSubTab {
        case .uninstall: state.loadInstalledApps()
        case .orphans: state.scanOrphans()
        case .devTools: state.loadDevTools()
        case .ports: state.loadDevPorts()
        case .startup: state.loadStartupItems()
        case .updates: state.scanAppUpdates()
        }
    }

    private var toolbar: some View {
        HStack(spacing: 10) {
            if state.appsSubTab == .ports {
                let processes = PortProcess.groups(state.devPorts)
                AppStatusPicker(unit: "个进程", statuses: processes.map(\.status),
                                options: [.manageable, .locked], selection: $portStatus)
                Label("\(state.devPorts.count) 个监听项", systemImage: "network")
                    .font(caption.monospacedDigit()).foregroundStyle(t.textSecondary)
                Spacer()
                TextField("搜索端口、进程或 PID", text: $portSearch)
                    .textFieldStyle(.roundedBorder).frame(width: 204)
            } else if state.selectedPage.sidebarItem == .apps(.devTools) {
                Picker("开发工具", selection: $state.appsSubTab) {
                    Text("工具 \(state.devTools.count)").tag(AppsSubTab.devTools)
                    Text(state.updatesPlan.map { "更新 \($0.items.count)" } ?? "更新").tag(AppsSubTab.updates)
                }.labelsHidden().pickerStyle(.segmented).fixedSize()
                Spacer()
                if state.appsSubTab == .devTools {
                    Button("检查更新", systemImage: "arrow.down.circle") {
                        if state.updatesPlan != nil { state.scanAppUpdates() }
                        state.appsSubTab = .updates
                    }.disabled(state.isScanningUpdates)
                }
            } else {
                Picker("应用管理", selection: $state.appsSubTab) {
                    Text("应用").tag(AppsSubTab.uninstall)
                    Text("卸载残留").tag(AppsSubTab.orphans)
                    Text("启动项").tag(AppsSubTab.startup)
                }.labelsHidden().pickerStyle(.segmented).fixedSize()
                if state.appsSubTab == .uninstall {
                    AppStatusPicker(unit: "个应用", statuses: state.installedApps.map(AppInventoryStatus.app),
                                    options: [.available, .running, .locked], selection: $applicationStatus)
                    Spacer(minLength: 0)
                    TextField("搜索名称或 Bundle ID", text: $state.appSearchText)
                        .textFieldStyle(.roundedBorder).frame(minWidth: 115, idealWidth: 170, maxWidth: 188)
                    Picker("应用视图", selection: appDisplay) {
                        Label("列表", systemImage: "list.bullet").tag(AppDisplay.list)
                        Label("图标", systemImage: "square.grid.2x2").tag(AppDisplay.grid)
                        Label("气泡", systemImage: "bubbles.and.sparkles").tag(AppDisplay.bubbles)
                    }.labelsHidden().labelStyle(.iconOnly).pickerStyle(.segmented).frame(width: 114)
                } else {
                    Spacer()
                    if state.appsSubTab == .startup {
                        AppStatusPicker(unit: "个启动项", statuses: state.startupEntries.map(AppInventoryStatus.startup),
                                        options: [.enabled,.disabled,.missing], selection: $startupStatus)
                    } else if let plan = state.orphansPlan, !plan.items.isEmpty {
                        Label("\(plan.items.count) 处 · \(formatBytes(plan.totalBytes))", systemImage: "archivebox")
                            .font(caption.monospacedDigit()).foregroundStyle(t.textSecondary)
                    }
                }
            }
            Button(action: refresh) {
                Label(state.appsSubTab == .updates ? "检查更新" : "刷新", systemImage: "arrow.clockwise")
                    .labelStyle(.iconOnly)
            }.disabled(isLoading).help("刷新\(state.appsSubTab.title)")
        }.controlSize(.regular)
    }

    // MARK: - 应用卸载

    @ViewBuilder private var uninstallPane: some View {
        let query = state.appSearchText.trimmingCharacters(in: .whitespacesAndNewlines)
        let apps = state.installedApps.filter {
            (applicationStatus == nil || applicationStatus == AppInventoryStatus.app($0)) &&
                (query.isEmpty || $0.name.localizedCaseInsensitiveContains(query) || $0.bundleId.localizedCaseInsensitiveContains(query))
        }.sorted { $0.bytes > $1.bytes }
        // 搜索只影响展示。数字和确认计划都覆盖筛选前的完整选择。
        let chosen = state.installedApps.filter { state.selectedAppPaths.contains($0.path) && !$0.protected && !$0.running }
        let total = chosen.reduce(UInt64(0)) { $0 + $1.bytes }
        let visible = state.appsBubbleMode ? Array(apps.prefix(InteractiveBubbleMapView.limit)) : apps
        let hiddenCount = chosen.count - visible.filter { state.selectedAppPaths.contains($0.path) }.count
        if apps.isEmpty {
            emptyView(state.installedApps.isEmpty ? "未读取到应用" : "没有匹配的应用",
                      note: state.installedApps.isEmpty ? "请刷新后重试。" : "调整状态或搜索条件。")
        } else if state.appsBubbleMode {
            VStack(spacing: 12) {
                InteractiveBubbleMapView(nodes: visible.map(appBubble), onTap: { node in
                    guard !node.protected && !readOnly else { return }
                    toggleApp(path: node.id)
                }, theme: t)
                if apps.count > visible.count {
                    Button("气泡显示最大的 \(visible.count) 个应用，切换列表查看全部 \(apps.count) 个") {
                        appDisplay.wrappedValue = .list
                    }
                    .buttonStyle(.link).font(caption)
                }
            }
            .talosCard(t).padding(.horizontal, 24).padding(.bottom, 24)
        } else if showAppGrid {
            ScrollView {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 148), spacing: 12)], spacing: 12) {
                    ForEach(apps, id: \.path) { app in appTile(app) }
                }
                .padding(.horizontal, 24).padding(.bottom, 24)
            }
        } else {
            rows(apps, id: \.path) { app in
                HStack(spacing: 12) {
                    AppFileIconView(path: app.path, size: 40)
                    VStack(alignment: .leading, spacing: 4) {
                        Text(app.name).fontWeight(.semibold).lineLimit(1).truncationMode(.middle)
                        HStack(spacing: 6) {
                            if app.running {
                                Label("运行中", systemImage: "play.fill").foregroundStyle(t.success)
                            }
                            Text(app.version)
                        }.font(caption).foregroundStyle(t.textSecondary).lineLimit(1)
                    }
                    Spacer()
                    Text(formatBytes(app.bytes)).monospacedDigit()
                    chooseButton(selected: state.selectedAppPaths.contains(app.path), locked: app.running || app.protected) {
                        toggleApp(path: app.path)
                    }
                }
                .help("\(app.name) · \(app.bundleId)\n\(app.protectedReason ?? displayPath(app.path))")
            }
        }
        if !chosen.isEmpty {
            HStack(spacing: 16) {
                Text("已选 \(chosen.count) 个应用 · \(formatBytes(total))").monospacedDigit()
                if hiddenCount > 0 {
                    Text("其中 \(hiddenCount) 个未显示").font(caption).foregroundStyle(t.attention)
                }
                Spacer()
                Button("清空选择") { state.selectedAppPaths.removeAll() }.buttonStyle(.borderless)
                Button("核对卸载项目") { state.prepareUninstallConfirm() }
                    .buttonStyle(OrbitPrimaryButton(theme: t)).disabled(readOnly)
            }
            .padding(.horizontal, 24).padding(.vertical, 16).background(.regularMaterial)
        }
    }

    private func appBubble(_ app: InstalledApp) -> BubbleNode {
        BubbleNode(id: app.path, title: app.name, subtitle: app.version,
                   bytes: app.bytes, color: t.seriesColor(app.bundleId),
                   selected: state.selectedAppPaths.contains(app.path),
                   protected: app.protected || app.running,
                   helpText: "\(app.name) · \(formatBytes(app.bytes))\n\(app.protectedReason ?? app.version)",
                   iconPath: app.path)
    }

    private func toggleApp(path: String) {
        if !state.selectedAppPaths.insert(path).inserted { state.selectedAppPaths.remove(path) }
    }

    private func chooseButton(selected: Bool, locked: Bool, action: @escaping () -> Void) -> some View {
        Group {
            if locked {
                Image(systemName: "lock.fill").font(caption).foregroundStyle(t.textSecondary).accessibilityLabel("受保护")
            } else {
                Button(action: action) {
                    Label(selected ? "已选" : "选择", systemImage: selected ? "checkmark" : "plus")
                        .foregroundStyle(selected ? t.accent : t.textPrimary)
                }
                .buttonStyle(.bordered).disabled(readOnly)
                .accessibilityAddTraits(selected ? .isSelected : [])
            }
        }
        .frame(width: 88, alignment: .trailing)
    }

    private func appTile(_ app: InstalledApp) -> some View {
        let locked = app.protected || app.running
        let selected = !locked && state.selectedAppPaths.contains(app.path)
        return Button { toggleApp(path: app.path) } label: {
            VStack(spacing: 8) {
                AppFileIconView(path: app.path, size: 56)
                    .frame(maxWidth: .infinity)
                    .overlay(alignment: .topTrailing) {
                        if !locked {
                            Image(systemName: selected ? "checkmark.circle.fill" : "circle")
                                .foregroundStyle(selected ? t.accent : t.borderStrong)
                        }
                    }
                Text(app.name).fontWeight(.semibold).lineLimit(1).truncationMode(.middle)
                HStack(spacing: 8) {
                    Text(formatBytes(app.bytes)).monospacedDigit()
                    if locked {
                        Image(systemName: app.running ? "play.fill" : "lock.fill")
                            .foregroundStyle(app.running ? t.success : t.textSecondary)
                            .accessibilityLabel(app.running ? "运行中" : "已保护")
                    }
                }
                .font(caption).foregroundStyle(t.textSecondary)
            }
            .talosCard(t, padding: 12, border: selected ? t.borderCurrent : nil, lineWidth: selected ? 2 : 1)
        }
        .buttonStyle(.plain)
        .disabled(locked || readOnly)
        .accessibilityAddTraits(selected ? .isSelected : [])
        .help("\(app.name) · \(app.bundleId) · \(app.version)\n\(app.protectedReason ?? "选择后可核对卸载项目")")
    }

    // MARK: - 共享签名计划选择

    @ViewBuilder private func planPane(_ plan: PlanPayload?, selection: Binding<Set<String>>, updates: Bool) -> some View {
        if let plan {
            if !plan.warnings.isEmpty {
                Label(displayPath(plan.warnings.joined(separator: "\n")), systemImage: "exclamationmark.triangle")
                    .font(caption).foregroundStyle(t.attention)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(16).background(t.attentionSurface).padding(.horizontal, 24).padding(.bottom, 16)
            }
            if plan.items.isEmpty {
                emptyView(updates ? "未列出可用更新" : "未发现疑似残留",
                          note: updates ? "这里只显示通过 Homebrew 检查到的更新。" : "系统组件、已安装应用和受保护目录已排除。")
            } else {
                let selectable = plan.items.filter { !$0.protected }
                let chosen = selectable.filter { selection.wrappedValue.contains($0.id) }
                let total = chosen.reduce(UInt64(0)) { $0 + $1.bytes }
                rows(plan.items) { item in
                    planRow(item, selection: selection, updates: updates)
                }
                HStack(spacing: 16) {
                    Text(updates ? "已选 \(chosen.count) / \(plan.items.count) 项" : "已选 \(chosen.count) 项 · \(formatBytes(total))")
                        .monospacedDigit()
                    Spacer()
                    Button("全选") { selection.wrappedValue = Set(selectable.map(\.id)) }
                        .buttonStyle(.borderless).disabled(chosen.count == selectable.count || readOnly)
                    Button("清空选择") { selection.wrappedValue.removeAll() }
                        .buttonStyle(.borderless).disabled(chosen.isEmpty)
                    Button(updates ? "核对更新项目" : "核对清理项目") {
                        if updates { state.openUpdatesConfirm() } else { state.openOrphansConfirm() }
                    }
                    .buttonStyle(OrbitPrimaryButton(theme: t)).disabled(chosen.isEmpty || readOnly)
                }
                .padding(.horizontal, 24).padding(.vertical, 16).background(.regularMaterial)
            }
        } else {
            emptyView(updates ? "尚无更新结果" : "尚无扫描结果", note: "请使用右上角的按钮重试。")
        }
    }

    private func planRow(_ item: PlanItem, selection: Binding<Set<String>>, updates: Bool) -> some View {
        let selected = !item.protected && selection.wrappedValue.contains(item.id)
        let metadata = updates ? item.metadata : nil
        let versions = [metadata?.currentVersion, metadata?.targetVersion].compactMap { $0 }
        let showVersions = metadata?.token != nil && versions.count == 2
        let title = showVersions ? (metadata?.token ?? item.title) : item.title
        return HStack(spacing: 12) {
            if let token = metadata?.token, let tool = state.devTools.first(where: { $0.brewFormula == token }) {
                DevToolLogoView(toolId: tool.id, fallbackSymbol: "shippingbox", fallbackColor: t.viz(1), theme: t)
            } else {
                rowSymbol(updates ? "shippingbox" : "folder", slot: updates ? 1 : 4)
            }
            VStack(alignment: .leading, spacing: 4) {
                Text(displayPath(title)).fontWeight(.semibold).fixedSize(horizontal: false, vertical: true)
                Text(item.path.map { displayPath($0) } ?? item.category)
                    .font(caption).foregroundStyle(t.textSecondary).lineLimit(1).truncationMode(.middle)
            }
            Spacer()
            if showVersions {
                Text(versions.joined(separator: " → ")).font(caption.monospacedDigit())
            } else if !updates {
                Text(formatBytes(item.bytes)).monospacedDigit()
            }
            chooseButton(selected: selected, locked: item.protected) {
                if selected { selection.wrappedValue.remove(item.id) }
                else { selection.wrappedValue.insert(item.id) }
            }
        }
        .help(displayPath(item.reason ?? item.title))
    }

    private func rowSymbol(_ symbol: String, slot: Int) -> some View {
        Image(systemName: symbol).font(.system(size: TalosTheme.iconDefault))
            .foregroundStyle(t.viz(slot)).frame(width: 40, height: 40)
            .background(t.sunken, in: RoundedRectangle(cornerRadius: TalosTheme.radiusControl))
    }

    // MARK: - 开发工具与服务

    @ViewBuilder private var devToolsPane: some View {
        if state.devTools.isEmpty {
            emptyView("没有检测到开发工具", note: "安装工具后可刷新列表。")
        } else {
            ScrollView {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 268), spacing: 12)], spacing: 12) {
                    ForEach(state.devTools) { tool in
                        HStack(spacing: 12) {
                            DevToolLogoView(toolId: tool.id, fallbackSymbol: "terminal", fallbackColor: t.viz(1), theme: t)
                            VStack(alignment: .leading, spacing: 4) {
                                Text(tool.name).fontWeight(.semibold).lineLimit(1)
                                Text(tool.manager).font(caption).foregroundStyle(t.textSecondary).lineLimit(1)
                            }
                            .layoutPriority(1)
                            Spacer(minLength: 0)
                            VStack(alignment: .trailing, spacing: 4) {
                                Text(tool.version.isEmpty ? "未知版本" : tool.version)
                                    .font(caption.monospacedDigit()).lineLimit(1).truncationMode(.middle)
                                    .padding(.horizontal, 8).padding(.vertical, 4)
                                    .background(t.subtle, in: Capsule())
                                if tool.hasUpdate, let latest = tool.latestVersion {
                                    Button("查看 \(latest)") { state.appsSubTab = .updates }
                                        .buttonStyle(.borderless).font(caption)
                                }
                            }
                        }
                        .talosCard(t)
                        .help("\(tool.name) · \(tool.version) · \(tool.category)\n\(displayPath(tool.path)) · \(tool.manager)")
                    }
                }
                .padding(.horizontal, 24).padding(.bottom, 24)
            }
        }
    }

    @ViewBuilder private var portsPane: some View {
        let query = portSearch.trimmingCharacters(in: .whitespacesAndNewlines)
        let groups = PortProcess.groups(state.devPorts).filter {
            (portStatus == nil || portStatus == $0.status) && $0.matches(query)
        }
        if groups.isEmpty {
            emptyView(state.devPorts.isEmpty ? "未检测到监听端口" : "没有匹配的监听项",
                      note: state.devPorts.isEmpty ? "启动本地服务后可刷新列表。" : "调整状态或搜索条件。")
        } else {
            rows(groups) { process in
                let item = process.first
                HStack(spacing: 12) {
                    if let tool = state.devTools.first(where: { $0.id == "tool:" + item.processName.lowercased() }) {
                        DevToolLogoView(toolId: tool.id, fallbackSymbol: "network", fallbackColor: t.viz(3), theme: t)
                    } else {
                        OrbitRowBadge(icon: process.status.icon, color: process.status.tint)
                    }
                    VStack(alignment: .leading, spacing: 5) {
                        Text(item.processName).fontWeight(.semibold).lineLimit(1).truncationMode(.middle)
                        Text("PID \(String(item.pid)) · \(formatBytes(item.memoryBytes)) · \(item.category)")
                            .font(caption.monospacedDigit()).foregroundStyle(t.textSecondary).lineLimit(1)
                    }
                    Spacer(minLength: 4)
                    VStack(alignment: .trailing, spacing: 3) {
                        ForEach(process.listeners) { listener in
                            HStack(spacing: 6) {
                                Text(listener.addressTitle).lineLimit(1).truncationMode(.middle).foregroundStyle(t.textSecondary)
                                Text(String(listener.port)).fontWeight(.medium)
                                    .foregroundStyle(t.viz(3)).padding(.horizontal, 7).padding(.vertical, 3)
                                    .background(t.viz(3).opacity(0.09), in: Capsule())
                            }
                            .font(.system(size: TalosTheme.typeBodySm, design: .monospaced))
                            .help("\(listener.endpointTitle)\n\(listener.reason)")
                        }
                    }
                    Group {
                        if process.manageable {
                            Button {
                                guard let request = StopRequest(pid: item.pid, entries: state.devPorts),
                                      request.name == item.processName, request.stopToken == item.stopToken,
                                      request.endpoints == process.endpoints else {
                                    state.bannerError = "监听项已变化，请刷新后重新核对。"
                                    return
                                }
                                pendingStop = request
                            } label: {
                                Label("停止…", systemImage: "stop.circle")
                            }
                            .buttonStyle(.bordered).disabled(readOnly)
                            .help("核对该进程的全部监听端口")
                        } else {
                            Image(systemName: "lock.fill").font(caption).foregroundStyle(t.textSecondary)
                                .accessibilityLabel("已保护").help(item.reason)
                        }
                    }.frame(width: 84, alignment: .trailing)
                }
            }
        }
    }

    @ViewBuilder private var startupPane: some View {
        let entries = state.startupEntries.filter { startupStatus == nil || startupStatus == AppInventoryStatus.startup($0) }
        if entries.isEmpty {
            emptyView(state.startupEntries.isEmpty ? "没有检测到启动项" : "没有匹配的启动项",
                      note: state.startupEntries.isEmpty ? "仅列出当前用户的 LaunchAgent。" : "调整状态筛选。")
        } else {
            rows(entries) { entry in
                HStack(spacing: 12) {
                    if let app = state.installedApps.first(where: { entry.label == $0.bundleId || entry.label.hasPrefix($0.bundleId + ".") }) {
                        AppFileIconView(path: app.path, size: 40)
                        VStack(alignment: .leading, spacing: 4) {
                            Text(app.name).fontWeight(.semibold)
                            Text(entry.label).font(caption).foregroundStyle(t.textSecondary)
                                .lineLimit(1).truncationMode(.middle)
                        }
                    } else {
                        rowSymbol("power", slot: 1)
                        Text(entry.label).fontWeight(.semibold).lineLimit(1).truncationMode(.middle)
                    }
                    Spacer()
                    if !entry.programExists {
                        Label("程序缺失", systemImage: "exclamationmark.triangle").font(caption).foregroundStyle(t.attention)
                    }
                    Group {
                        if entry.manageable {
                            Toggle(entry.label, isOn: Binding(
                                get: { entry.enabled },
                                set: { state.prepareStartupToggle(entry: entry, enable: $0) }
                            ))
                            .toggleStyle(.switch).labelsHidden().tint(t.accent).disabled(readOnly)
                        } else {
                            Label(entry.enabled ? "已启用" : "已停用", systemImage: "lock.fill")
                                .font(caption).foregroundStyle(entry.enabled ? t.success : t.textSecondary)
                                .accessibilityLabel(entry.enabled ? "受保护，已启用" : "受保护，已停用")
                        }
                    }
                    .frame(width: 84, alignment: .trailing)
                }
                .help("\(entry.label)\n\(entry.reason)")
            }
        }
    }

    private func rows<Item: Identifiable, Row: View>(_ items: [Item], id: KeyPath<Item, Item.ID> = \Item.id,
                                                    @ViewBuilder row: @escaping (Item) -> Row) -> some View {
        List(items, id: id) { item in
            row(item)
                .frame(maxWidth: .infinity, minHeight: TalosTheme.controlSm, alignment: .leading)
                .padding(.vertical, 6)
                .listRowSeparator(.visible)
        }
        .listStyle(.inset)
        .scrollContentBackground(.hidden)
    }

    private func emptyView(_ title: String, note: String) -> some View {
        VStack(spacing: 12) {
            Image(systemName: state.appsSubTab == .ports ? "network" : "tray")
                .font(.system(size: TalosTheme.typeHeadlineMd)).foregroundStyle(t.textSecondary)
            Text(title).fontWeight(.semibold)
            Text(note).font(caption).foregroundStyle(t.textSecondary)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
