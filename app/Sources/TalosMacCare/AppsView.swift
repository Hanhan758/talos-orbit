import SwiftUI

struct AppsView: View {
    private enum AppDisplay: Hashable { case list, grid, bubbles }

    private struct StopRequest: Equatable {
        let pid: UInt32
        let name: String
        let endpoints: [String]
        let stopToken: String
        let childCount: Int

        // 停止操作针对整个进程，核对范围必须覆盖搜索结果外的监听项。
        init?(pid: UInt32, entries: [DevPortEntry]) {
            guard let group = PortProcess.groups(entries).first(where: { $0.id == pid }),
                  group.manageable, let token = group.first.stopToken else { return nil }
            self.pid = pid
            name = group.first.processName
            stopToken = token
            endpoints = group.endpoints
            childCount = group.childCount
        }

        func matchesIdentity(of other: Self?) -> Bool {
            guard let other else { return false }
            return pid == other.pid
                && name == other.name
                && endpoints == other.endpoints
                && stopToken == other.stopToken
        }
    }

    @ObservedObject var state: AppState
    @State private var showAppGrid = true
    @State private var portSearch = ""
    @State private var updateSearch = ""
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
            toolbar.padding(.horizontal, OrbitSpace.s24).padding(.vertical, OrbitSpace.s12)
            if isLoading {
                TalosBallLoadingView(title: loadingTitle, isDark: state.isDarkMode, ballSize: 156, theme: t)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                switch state.appsSubTab {
                case .uninstall: uninstallPane
                case .orphans: orphanPane(state.orphansPlan, selection: $state.selectedOrphanIds)
                case .devTools: devToolsPane
                case .ports: portsPane
                case .startup: startupPane
                case .updates:
                    if let plan = state.updatesPlan, let report = state.updateReport {
                        UpdateCenter(report: report, warnings: plan.warnings, search: updateSearch,
                                     selection: $state.selectedUpdateIds, readOnly: readOnly, theme: t,
                                     confirm: state.openUpdatesConfirm, individual: state.openIndividualUpdate)
                            .id(plan.planId)
                    } else {
                        emptyView("尚无更新结果", note: "使用右上角的按钮联网检查系统、应用和开发工具。")
                    }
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
            if request.childCount > 0 {
                Button("仅停止主进程") {
                    confirmAndStop(request, includeChildren: false)
                }
                Button("停止主进程及从属子进程（\(request.childCount) 个）", role: .destructive) {
                    confirmAndStop(request, includeChildren: true)
                }
            } else {
                Button("停止进程", role: .destructive) {
                    confirmAndStop(request, includeChildren: false)
                }
            }
        } message: { request in
            let ports = request.endpoints.joined(separator: "、")
            if request.childCount > 0 {
                Text("将向 \(request.name)（PID \(String(request.pid))）发送 SIGTERM。\n\n该进程下挂有 \(request.childCount) 个当前用户的从属子进程，可选择仅停止主进程，或按父子拓扑自底向上一并停止从属子进程。\n\n当前监听 \(ports)。进程退出会中断所有连接，未保存的工作可能丢失。")
            } else {
                Text("将向 \(request.name)（PID \(String(request.pid))）发送 SIGTERM。\n\n该进程当前监听 \(ports)。进程退出会中断所有连接，未保存的工作可能丢失。")
            }
        }
    }

    private func confirmAndStop(_ request: StopRequest, includeChildren: Bool) {
        guard !readOnly, !state.isLoadingPorts,
              request.matchesIdentity(of: StopRequest(pid: request.pid, entries: state.devPorts)) else {
            state.bannerError = "进程、监听端口或管理权限已变化，请刷新后重新核对。"
            return
        }
        state.stopDevProcess(pid: request.pid, stopToken: request.stopToken, includeChildren: includeChildren)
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
        case .updates: "正在联网核对系统、应用和开发工具版本…"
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
                TextField("搜索端口、进程、宿主或孤儿", text: $portSearch)
                    .textFieldStyle(.roundedBorder).frame(width: 220)
            } else if state.appsSubTab == .updates {
                if let report = state.updateReport {
                    Text("\(report.availableCount) 项可更新").font(.title3.weight(.semibold)).monospacedDigit()
                    let total = report.sections.values.reduce(0) { $0 + $1.count }
                    Text("已检查 \(total) 项").font(.callout).foregroundStyle(t.textSecondary)
                } else {
                    Text("系统、应用与工具").font(.headline)
                }
                Spacer()
                TextField("搜索软件或来源", text: $updateSearch)
                    .textFieldStyle(.roundedBorder).frame(width: 204)
            } else if state.appsSubTab == .devTools {
                Text("\(state.devTools.count) 个工具").font(.title3.weight(.semibold))
                Spacer()
                Button("联网检查更新", systemImage: "arrow.down.circle") {
                    if state.updatesPlan != nil { state.scanAppUpdates() }
                    state.appsSubTab = .updates
                }.disabled(state.isScanningUpdates)
                .help("向系统、厂商和公开软件源查询可用版本，不会自动安装。")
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
                    AppFileIconView(path: app.path, size: OrbitArtworkSize.tile)
                    VStack(alignment: .leading, spacing: 4) {
                        Text(app.name).fontWeight(.semibold).lineLimit(1).truncationMode(.middle)
                        HStack(spacing: 6) {
                            if app.running {
                                Label("运行中", systemImage: "play.fill").foregroundStyle(t.success)
                            }
                            Text(VersionDisplay.short(app.version)).help(app.version).accessibilityLabel(app.version)
                        }.font(caption).foregroundStyle(t.textSecondary).lineLimit(1)
                    }
                    Spacer()
                    Text(formatBytes(app.bytes)).monospacedDigit()
                    chooseButton(selected: state.selectedAppPaths.contains(app.path), locked: app.running || app.protected) {
                        toggleApp(path: app.path)
                    }
                }
                .help("\(app.name) · \(app.bundleId) · \(app.version)\n\(app.protectedReason ?? displayPath(app.path))")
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
            .padding(.horizontal, OrbitSpace.s24).padding(.vertical, OrbitSpace.s8)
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
                AppFileIconView(path: app.path, size: OrbitArtworkSize.gallery)
                    .frame(maxWidth: .infinity)
                    .overlay(alignment: .topTrailing) {
                        if !locked {
                            OrbitCheckmark(checked: selected, theme: t)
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
            .orbitTile(t, selected: selected)
        }
        .buttonStyle(.plain)
        .disabled(locked || readOnly)
        .accessibilityAddTraits(selected ? .isSelected : [])
        .help("\(app.name) · \(app.bundleId) · \(app.version)\n\(app.protectedReason ?? "选择后可核对卸载项目")")
    }

    // MARK: - 卸载残留

    @ViewBuilder private func orphanPane(_ plan: PlanPayload?, selection: Binding<Set<String>>) -> some View {
        if let plan {
            if !plan.warnings.isEmpty {
                Label(displayPath(plan.warnings.joined(separator: "\n")), systemImage: "exclamationmark.triangle")
                    .font(caption).foregroundStyle(t.attention)
                    .frame(maxWidth: 520, alignment: .leading)
                    .padding(OrbitSpace.s12).background(t.attentionSurface, in: RoundedRectangle(cornerRadius: TalosTheme.radiusControl))
                    .padding(.horizontal, OrbitSpace.s24).padding(.bottom, OrbitSpace.s12)
            }
            if plan.items.isEmpty {
                emptyView("未发现疑似残留", note: "系统组件、已安装应用和受保护目录已排除。")
            } else {
                let selectable = plan.items.filter { !$0.protected }
                let chosen = selectable.filter { selection.wrappedValue.contains($0.id) }
                let total = chosen.reduce(UInt64(0)) { $0 + $1.bytes }
                OrbitTileCollection(items: plan.items, minimum: 252) { item in
                    orphanRow(item, selection: selection)
                }
                HStack(spacing: 16) {
                    Text("已选 \(chosen.count) 项 · \(formatBytes(total))")
                        .monospacedDigit()
                    Spacer()
                    Button("全选") { selection.wrappedValue = Set(selectable.map(\.id)) }
                        .buttonStyle(.borderless).disabled(chosen.count == selectable.count || readOnly)
                    Button("清空选择") { selection.wrappedValue.removeAll() }
                        .buttonStyle(.borderless).disabled(chosen.isEmpty)
                    Button("核对清理项目") { state.openOrphansConfirm() }
                    .buttonStyle(OrbitPrimaryButton(theme: t)).disabled(chosen.isEmpty || readOnly)
                }
                .padding(.horizontal, OrbitSpace.s24).padding(.vertical, OrbitSpace.s8)
            }
        } else {
            emptyView("尚无扫描结果", note: "请使用右上角的按钮重试。")
        }
    }

    private func orphanRow(_ item: PlanItem, selection: Binding<Set<String>>) -> some View {
        let selected = !item.protected && selection.wrappedValue.contains(item.id)
        let path = item.path.map { displayPath($0) } ?? item.category
        return VStack(alignment: .leading, spacing: OrbitSpace.s8) {
            HStack(spacing: OrbitSpace.s8) {
                rowSymbol("folder", slot: 4)
                Text(formatBytes(item.bytes)).fontWeight(.semibold).monospacedDigit()
                Spacer(minLength: 0)
                OrbitSelectionCell(canSelect: !item.protected, checked: selected, theme: t) {
                    if selected { selection.wrappedValue.remove(item.id) }
                    else { selection.wrappedValue.insert(item.id) }
                }
                .disabled(readOnly)
                .accessibilityLabel("选择 \(displayPath(item.title))")
            }
            Text(displayPath(item.title)).fontWeight(.semibold).lineLimit(2).truncationMode(.middle)
            Text(path).font(caption).foregroundStyle(t.textSecondary).lineLimit(1).truncationMode(.middle)
        }
        .orbitTile(t, selected: selected)
        .help([displayPath(item.title), path, displayPath(item.reason ?? "")].joined(separator: "\n"))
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
            OrbitTileCollection(items: state.devTools) { tool in
                HStack(spacing: 12) {
                    DevToolLogoView(toolId: tool.id, fallbackSymbol: "terminal", fallbackColor: t.viz(1), theme: t)
                    VStack(alignment: .leading, spacing: 4) {
                        Text(tool.name).fontWeight(.semibold).lineLimit(1)
                        Text(tool.manager).font(caption).foregroundStyle(t.textSecondary).lineLimit(1)
                    }
                    .layoutPriority(1)
                    Spacer(minLength: 0)
                    VStack(alignment: .trailing, spacing: 4) {
                        Text(tool.version.isEmpty ? "未知版本" : VersionDisplay.short(tool.version))
                            .font(caption.monospacedDigit()).lineLimit(1).truncationMode(.middle)
                            .padding(.horizontal, 8).padding(.vertical, 4)
                            .background(t.subtle, in: Capsule())
                        if tool.hasUpdate, let latest = tool.latestVersion {
                            Button("查看 \(VersionDisplay.short(latest))") { state.appsSubTab = .updates }.help(latest)
                                .buttonStyle(.borderless).font(caption)
                        }
                    }
                }
                .orbitTile(t)
                .help("\(tool.name) · \(tool.version) · \(tool.category)\n\(displayPath(tool.path)) · \(tool.manager)")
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
            OrbitTileCollection(items: groups, minimum: 272) { process in
                let item = process.first
                VStack(alignment: .leading, spacing: OrbitSpace.s8) {
                    HStack(spacing: OrbitSpace.s8) {
                        if let image = InstalledArtwork.processIcon(pid: item.pid, name: item.processName) {
                            OperationIcon(image: image, fallback: "network", size: OrbitArtworkSize.tile, theme: t)
                        } else {
                            OrbitRowBadge(icon: process.status.icon, color: process.status.tint)
                        }
                        VStack(alignment: .leading, spacing: OrbitSpace.s4) {
                            HStack(spacing: OrbitSpace.s8) {
                                Text(item.processName).fontWeight(.semibold).lineLimit(1).truncationMode(.middle)
                                if process.isOrphan {
                                    Label("孤儿节点", systemImage: "exclamationmark.triangle")
                                        .font(.system(size: TalosTheme.typeLabelSm, weight: .medium))
                                        .foregroundStyle(t.attention)
                                        .padding(.horizontal, OrbitSpace.s8)
                                        .padding(.vertical, 2)
                                        .background(t.attentionSurface, in: Capsule())
                                        .fixedSize()
                                }
                            }
                            Text("PID \(String(item.pid)) · \(formatBytes(item.memoryBytes))")
                                .font(caption.monospacedDigit()).foregroundStyle(t.textSecondary)
                        }
                        .help("\(item.processName) · \(item.category)")
                        Spacer(minLength: 0)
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
                                Label("停止…", systemImage: "stop.circle").labelStyle(.iconOnly)
                            }
                            .buttonStyle(.bordered).disabled(readOnly)
                            .accessibilityLabel("停止 \(item.processName) 前核对端口")
                            .help("核对该进程的全部监听端口")
                        } else {
                            Image(systemName: "lock.fill").font(caption).foregroundStyle(t.textSecondary)
                                .accessibilityLabel("已保护").help(item.reason)
                        }
                    }
                    if process.attributionSummary != nil || process.childCount > 0 {
                        VStack(alignment: .leading, spacing: OrbitSpace.s4) {
                            if let attribution = process.attributionSummary {
                                Label(attribution, systemImage: process.isOrphan ? "exclamationmark.triangle" : "arrow.turn.down.right")
                                    .font(caption)
                                    .foregroundStyle(process.isOrphan ? t.attention : t.textSecondary)
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                            }
                            if process.childCount > 0 {
                                Label("从属子进程 \(process.childCount)", systemImage: "square.stack.3d.down.right")
                                    .font(caption.monospacedDigit())
                                    .foregroundStyle(t.textSecondary)
                            }
                        }
                        .padding(.horizontal, OrbitSpace.s8)
                        .padding(.vertical, OrbitSpace.s4)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(t.sunken, in: RoundedRectangle(cornerRadius: OrbitSpace.s8, style: .continuous))
                    }
                    ForEach(process.listeners) { listener in
                        HStack(spacing: OrbitSpace.s8) {
                            Text(listener.addressTitle).lineLimit(1).truncationMode(.middle).foregroundStyle(t.textSecondary)
                            Spacer(minLength: 0)
                            Text(String(listener.port)).fontWeight(.medium).fixedSize()
                                .foregroundStyle(t.viz(3)).padding(.horizontal, OrbitSpace.s8).padding(.vertical, OrbitSpace.s4)
                                .background(t.viz(3).opacity(0.09), in: Capsule())
                        }
                        .font(.system(size: TalosTheme.typeBodySm, design: .monospaced))
                        .help("\(listener.endpointTitle)\n\(listener.reason)")
                    }
                }
                .orbitTile(t)
            }
        }
    }

    @ViewBuilder private var startupPane: some View {
        let entries = state.startupEntries.filter { startupStatus == nil || startupStatus == AppInventoryStatus.startup($0) }
        if entries.isEmpty {
            emptyView(state.startupEntries.isEmpty ? "没有检测到启动项" : "没有匹配的启动项",
                      note: state.startupEntries.isEmpty ? "仅列出当前用户的 LaunchAgent。" : "调整状态筛选。")
        } else {
            OrbitTileCollection(items: entries) { entry in
                HStack(spacing: 12) {
                    if let app = InstalledArtwork.startupApp(entry, apps: state.installedApps) {
                        OperationIcon(image: app.image, fallback: "power", size: OrbitArtworkSize.tile, theme: t)
                        VStack(alignment: .leading, spacing: 4) {
                            Text(app.name).fontWeight(.semibold).lineLimit(1)
                            if entry.label != app.name {
                                Text(entry.label).font(caption).foregroundStyle(t.textSecondary)
                                    .lineLimit(1).truncationMode(.middle)
                            }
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
                    .fixedSize()
                }
                .orbitTile(t)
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
