import AppKit
import SwiftUI

/// 仅缩写显示文本。访达定位、选择和执行始终使用引擎返回的原始路径。
func displayPath(_ path: String) -> String {
    let home = NSHomeDirectory()
    if path == home { return "~" }
    return path.replacingOccurrences(of: home + "/", with: "~/")
}

private struct OrbitWindowStyle: ViewModifier {
    @ObservedObject var state: AppState
    @Environment(\.colorScheme) private var scheme

    func body(content: Content) -> some View {
        content
            .preferredColorScheme(state.appearance.scheme)
            .tint(state.theme.selectionFill)
            .onChange(of: state.appearance == .system ? scheme : nil, initial: true) { _, value in
                if let value, state.systemScheme != value { state.systemScheme = value }
            }
    }
}

struct MainWindowView: View {
    @ObservedObject var state: AppState
    @State private var showFinder = false
    @State private var showHUD = false

    var body: some View {
        let t = state.theme
        NavigationSplitView {
            OrbitSidebar(state: state)
                .navigationSplitViewColumnWidth(min: 176, ideal: 196, max: 228)
        } detail: {
            VStack(spacing: 0) {
                if let gate = state.gateStatus, gate.locked {
                    banner("lock.fill", gate.reason ?? "修改通道占用中。待当前操作结束后可重新检查。", t.attention, t.attentionSurface, "重新检查") {
                        state.refreshGateStatus()
                    }
                }
                if let error = state.bannerError {
                    banner("exclamationmark.square.fill", error, t.danger, t.dangerSurface, "关闭") {
                        state.bannerError = nil
                    }
                }
                if let notice = state.noticeMessage {
                    banner("info.circle", notice, t.textPrimary, t.sunken, "关闭") { state.noticeMessage = nil }
                }
                if let message = state.toastMessage {
                    banner("checkmark.circle", message, t.success, t.successSurface, "好") {
                        state.toastMessage = nil
                    }
                }
                Group {
                    switch state.selectedPage {
                    case .cockpit: OverviewView(state: state)
                    case .ai: AiEcosystemView(state: state, store: state.aiEcosystem)
                    case .insights: InsightsView(state: state)
                    case .monitor: MonitorView(state: state)
                    case .clean: CleanView(state: state)
                    case .disk: DiskView(state: state)
                    case .apps: AppsView(state: state)
                    case .settings: SettingsView(state: state)
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                if let activity = state.activity {
                    if activity.operation != .aiClean || state.selectedPage != .ai ||
                        state.aiEcosystem.phase.value == nil || state.aiEcosystem.summary.appCount == 0 {
                        MutationProgressBar(activity: activity, theme: t, onCancel: state.cancelActiveMutation)
                    }
                } else if let message = state.preparingAction ?? state.settingsActivity {
                    HStack(spacing: OrbitSpace.s8) {
                        ProgressView().controlSize(.small)
                        Text(message).font(.callout)
                    }
                    .talosCard(t, padding: OrbitSpace.s12).padding(.bottom, OrbitSpace.s8)
                }
            }
            .navigationTitle(state.selectedPage.sidebarItem.title)
            .background(Color(nsColor: .controlBackgroundColor).ignoresSafeArea())
            .toolbar {
                if state.selectedPage == .cockpit {
                    ToolbarItem(placement: .primaryAction) {
                        Button { state.runSmartCheckup() } label: {
                            Label("重新体检", systemImage: "arrow.clockwise")
                        }
                        .disabled(state.isScanningClean || state.isAuditingAi || state.isScanningArtifacts || state.isLoadingPorts || state.isExecutingMutation)
                        .help("重新检查缓存、AI 资产、构建产物和端口")
                    }
                }
                ToolbarItem(placement: .primaryAction) {
                    Menu {
                        Picker("外观", selection: $state.appearance) {
                            ForEach(OrbitAppearance.allCases) { Text($0.label).tag($0) }
                        }.pickerStyle(.inline)
                        Divider()
                        Button("菜单栏速览") { showHUD = true }
                        Button("设置…") { state.selectedPage = .settings }
                    } label: {
                        Label("外观与设置", systemImage: "ellipsis.circle")
                    }
                    .menuIndicator(.hidden)
                    .popover(isPresented: $showHUD) { MenuBarHUDView(state: state, embedded: true) }
                }
                ToolbarItem(placement: .primaryAction) {
                    Button { showFinder.toggle() } label: {
                        Label("搜索功能", systemImage: "magnifyingglass")
                    }
                    .keyboardShortcut("f", modifiers: .command)
                    .popover(isPresented: $showFinder) { PageFinder(state: state, visible: $showFinder) }
                }
            }
        }
        .navigationSplitViewStyle(.balanced)
        .sheet(item: $state.pendingConfirmPlan, onDismiss: {
            if state.pendingConfirmPlan == nil { state.pendingConfirmIds = [] }
        }) { plan in
            PlanConfirmationSheet(
                plan: plan, selectedIds: state.pendingConfirmIds, theme: t, operation: state.pendingOperation,
                blocked: state.gateStatus?.locked == true || state.isExecutingMutation,
                onCancel: { state.pendingConfirmPlan = nil },
                onConfirm: { state.confirmAndExecutePendingPlan() }
            )
        }
        .sheet(item: $state.latestExecutionSummary) { summary in
            ExecutionResultSheet(summary: summary, theme: t, activity: state.resultActivity, onClose: { state.latestExecutionSummary = nil })
        }
        .modifier(OrbitWindowStyle(state: state))
    }

    private func banner(_ symbol: String, _ message: String, _ color: Color, _ surface: Color, _ button: String, action: @escaping () -> Void) -> some View {
        HStack(spacing: OrbitSpace.s12) {
            Image(systemName: symbol).foregroundStyle(color)
            Text(displayPath(message)).font(.callout).fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: 460, alignment: .leading).textSelection(.enabled)
            Button(button, action: action).buttonStyle(.borderless).foregroundStyle(color).fixedSize()
        }
        .padding(OrbitSpace.s12)
        .background(surface, in: RoundedRectangle(cornerRadius: TalosTheme.radiusControl))
        .padding(.horizontal, OrbitSpace.s16).padding(.vertical, OrbitSpace.s4)
    }

}

/// 获准的 TALOS「环」v5 明暗原件。保持与 Dock 自选图标分离。
private struct OrbitBrand: View {
    let dark: Bool
    var size: CGFloat = 32
    private static let lightMark = mark("TALOS-A-symbol.svg")
    private static let darkMark = mark("TALOS-A-symbol-reverse.svg")

    private static func mark(_ file: String) -> NSImage? {
        AppIconVariant.locateIconURL(fileName: file).flatMap { NSImage(contentsOf: $0) }
    }

    var body: some View {
        HStack(spacing: 10) {
            if let image = dark ? Self.darkMark : Self.lightMark {
                Image(nsImage: image).resizable().interpolation(.high)
                    .scaledToFit().frame(width: size, height: size)
            }
            Text("Orbit").font(.system(size: size * 0.75, weight: .semibold))
        }
        .accessibilityElement(children: .ignore).accessibilityLabel("TALOS Orbit")
    }
}

private struct OrbitSidebar: View {
    @ObservedObject var state: AppState

    private let pages: [SidebarPage] = [.cockpit, .apps(.updates), .apps(.uninstall),
                                        .ai, .clean, .disk(.sunburst), .insights,
                                        .apps(.devTools), .disk(.artifacts), .apps(.ports), .monitor]
    @FocusState private var focused: SidebarPage?

    var body: some View {
        VStack(alignment: .leading, spacing: OrbitSpace.s12) {
            OrbitBrand(dark: state.isDarkMode, size: 24)
                .padding(.leading, OrbitSpace.s12).padding(.top, OrbitSpace.s12)
            // 系统 List 的蓝色高亮会与自绘选中态叠加。导航只使用一个选择源。
            ScrollViewReader { proxy in
                ScrollView {
                    VStack(alignment: .leading, spacing: OrbitSpace.s4) {
                        ForEach(pages, id: \.self) { page in
                            if page == .ai { heading("空间与清理") }
                            if page == .apps(.devTools) { heading("开发与系统") }
                            row(page).id(page)
                        }
                    }
                    .padding(.horizontal, OrbitSpace.s4)
                }
                .onMoveCommand { direction in
                    guard let index = pages.firstIndex(of: focused ?? state.selectedPage.sidebarItem),
                          direction == .up || direction == .down else { return }
                    let next = index + (direction == .up ? -1 : 1)
                    guard pages.indices.contains(next) else { return }
                    focused = pages[next]
                    state.selectedPage = pages[next]
                    proxy.scrollTo(pages[next])
                }
                .onChange(of: state.selectedPage.sidebarItem) { _, page in
                    if pages.contains(page) { proxy.scrollTo(page) }
                }
            }
            row(.settings).keyboardShortcut(",", modifiers: .command)
                .padding(.horizontal, OrbitSpace.s4)
                .padding(.bottom, OrbitSpace.s12)
        }
        .padding(.horizontal, OrbitSpace.s12)
    }

    private func heading(_ title: String) -> some View {
        Text(title).font(.caption.weight(.medium)).foregroundStyle(state.theme.textSecondary)
            .padding(.leading, OrbitSpace.s12).padding(.top, OrbitSpace.s12)
            .accessibilityAddTraits(.isHeader)
    }

    private func row(_ page: SidebarPage) -> some View {
        let active = state.selectedPage.sidebarItem == page
        return Button { state.selectedPage = page } label: {
            HStack(spacing: OrbitSpace.s8) {
                Image(systemName: page.symbolName).frame(width: 20)
                    .foregroundStyle(active ? state.theme.selectionInk : state.theme.textSecondary)
                Text(page.title).fontWeight(active ? .semibold : .regular).lineLimit(1)
                Spacer(minLength: 0)
                if page == .apps(.updates) {
                    if state.isScanningUpdates {
                        ProgressView().controlSize(.mini).accessibilityLabel("正在检查更新")
                    } else if let count = state.updateReport?.availableCount, count > 0 {
                        Text(String(count)).monospacedDigit().font(.caption.weight(.medium))
                            .padding(.horizontal, 6).padding(.vertical, 2)
                            .background((active ? state.theme.selectionInk : state.theme.selectionFill).opacity(0.12),
                                        in: Capsule())
                    }
                }
                if page == .settings { Text("⌘,").font(.caption).opacity(0.75) }
            }
            .font(.system(size: TalosTheme.typeBodyMd))
            .padding(.horizontal, OrbitSpace.s12)
            .frame(maxWidth: .infinity, minHeight: TalosTheme.controlSm, alignment: .leading)
            .foregroundStyle(active ? state.theme.selectionInk : state.theme.textPrimary)
            .background(active ? state.theme.selectionFill : .clear,
                        in: RoundedRectangle(cornerRadius: TalosTheme.radiusControl))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .focused($focused, equals: page)
        .accessibilityLabel(page.title)
        .accessibilityValue(page == .apps(.updates) ? state.updateReport.map { "\($0.availableCount) 项可更新" } ?? "" : "")
        .help(page == .apps(.updates) ? "首次打开会联网检查版本，不会自动安装" : page.title)
        .accessibilityAddTraits(active ? .isSelected : [])
    }
}

private struct PageFinder: View {
    @ObservedObject var state: AppState
    @Binding var visible: Bool
    @State private var text = ""
    @FocusState private var focused: Bool
    private let pages: [SidebarPage] = [.cockpit, .monitor, .clean, .disk(.sunburst), .insights, .ai, .disk(.artifacts)]
        + AppsSubTab.allCases.map(SidebarPage.apps) + [.settings]

    private var results: [SidebarPage] {
        pages.filter { text.isEmpty || $0.title.localizedCaseInsensitiveContains(text) ||
            ($0 == .monitor && ["CPU", "GPU", "内存", "网络", "电池"].contains { $0.localizedCaseInsensitiveContains(text) }) }
    }

    var body: some View {
        VStack(spacing: 8) {
            TextField("搜索功能", text: $text).textFieldStyle(.roundedBorder).focused($focused)
                .onSubmit { if let page = results.first { open(page) } }
            if results.isEmpty {
                Text("没有匹配的功能").foregroundStyle(.secondary).padding()
            } else {
                ForEach(results, id: \.self) { page in
                    Button { open(page) } label: {
                        Label(page.title, systemImage: page.symbolName).frame(maxWidth: .infinity, minHeight: 24, alignment: .leading)
                            .contentShape(Rectangle())
                    }.buttonStyle(.plain)
                }
            }
        }
        .padding(14).frame(width: 248).onAppear { focused = true }
    }

    private func open(_ page: SidebarPage) {
        if page == .monitor {
            if text == "内存" { state.monitorMetric = .memory }
            else if text == "网络" { state.monitorMetric = .network }
            else if text.lowercased() == "cpu" { state.monitorMetric = .cpu }
        }
        state.selectedPage = page
        visible = false
    }
}

private struct AppearanceSample: View {
    let style: OrbitAppearance

    var body: some View {
        ZStack {
            miniature(dark: style == .dark)
            if style == .system {
                miniature(dark: true).mask(alignment: .trailing) { Rectangle().frame(width: 36) }
            }
        }
        .frame(width: 72, height: 48)
        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        .accessibilityHidden(true)
    }

    private func miniature(dark: Bool) -> some View {
        HStack(spacing: 0) {
            VStack(spacing: 5) {
                HStack(spacing: 2) {
                    ForEach(0..<3, id: \.self) { _ in Circle().fill(.gray.opacity(0.58)).frame(width: 3,height: 3) }
                }
                RoundedRectangle(cornerRadius: 2).fill(dark ? Color.white : Color.black).frame(width: 17, height: 5)
                Spacer(minLength: 2)
            }
            .padding(.top, 8).frame(width: 20)
            .background(dark ? Color(white: 0.23) : Color(white: 0.91))
            OrbitMiniRing(segments: [(.blue,5),(.mint,3),(.purple,2)], size: 26)
                .frame(maxWidth: .infinity)
        }
        .background(dark ? Color(white: 0.13) : .white)
    }
}

struct SettingsView: View {
    @ObservedObject var state: AppState
    @State private var clearGrowth = false
    @State private var shorterPeriod: Int?
    @State private var showPrivacyWhitepaper = false
    private var t: TalosTheme { state.theme }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: OrbitSpace.s16) {
                ViewThatFits(in: .horizontal) {
                    HStack(alignment: .top, spacing: OrbitSpace.s12) {
                        appearancePicker.frame(width: 272)
                        dockIcons.frame(minWidth: 408)
                    }
                    VStack(spacing: OrbitSpace.s12) {
                        appearancePicker
                        dockIcons
                    }
                }
                section("实时监测", icon: "waveform.path.ecg") {
                    optionGrid(columns: 3) {
                        row("后台监测", "暂停后，概览保留最近一次采样。") {
                            Toggle("后台监测", isOn: Binding(
                                get: { state.isWatchingStatus },
                                set: { $0 ? state.startLiveMonitor() : state.stopLiveMonitor() }
                            )).toggleStyle(.switch).labelsHidden()
                        }

                        row("采样间隔", "采样越频繁，后台能耗越高。") {
                            Picker("采样间隔", selection: Binding(
                                get: { state.monitorIntervalMs }, set: state.updateMonitorInterval
                            )) {
                                Text("1 秒").tag(1000)
                                Text("2.5 秒").tag(2500)
                                Text("5 秒").tag(5000)
                            }.labelsHidden().pickerStyle(.segmented).frame(width: 172)
                        }

                        row("重新扫描", "刷新缓存、应用、工具与端口。") {
                            let busy = state.isLoadingApps || state.isLoadingDevTools || state.isLoadingPorts || state.isScanningClean
                            Button(busy ? "刷新中…" : "立即刷新") {
                                state.loadInstalledApps()
                                state.loadDevTools()
                                state.loadDevPorts()
                                state.scanClean()
                            }.disabled(busy || state.isExecutingMutation)
                        }
                    }
                }
                safetySection
                permissionBoundarySection
                DisclosureGroup {
                    Text("通过 Homebrew 安装后，可在终端使用 orbit。").padding(.top, 8)
                    Text("brew tap Hanhan758/talos-orbit https://github.com/Hanhan758/talos-orbit && brew install --cask talos-orbit")
                        .font(.system(size: 13, design: .monospaced)).textSelection(.enabled)
                        .padding(12).frame(maxWidth: .infinity, alignment: .leading)
                        .background(t.sunken, in: RoundedRectangle(cornerRadius: TalosTheme.radiusControl))
                    Text("orbit status  ·  orbit clean --dry-run  ·  orbit orphans --dry-run  ·  orbit ai-audit  ·  orbit ports")
                        .font(.system(size: 13, design: .monospaced)).foregroundStyle(t.textSecondary).textSelection(.enabled)
                } label: {
                    Label("终端命令",systemImage: "terminal").font(.headline)
                }.talosCard(t, padding: OrbitSpace.s16)
                HStack(spacing: 12) {
                    OrbitBrand(dark: state.isDarkMode, size: 24)
                    if let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String {
                        Text(version).foregroundStyle(t.textSecondary)
                    }
                    Spacer()
                    if let build = Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String {
                        Text("构建 \(build)").font(.callout).foregroundStyle(t.textSecondary)
                    }
                }
            }
            .padding(OrbitSpace.s16).frame(maxWidth: 1040)
        }
        .sheet(isPresented: $showPrivacyWhitepaper) {
            PrivacyWhitepaperSheet(theme: t)
        }
    }

    private var appearancePicker: some View {
        VStack(alignment: .leading, spacing: OrbitSpace.s12) {
            Text("外观").font(.headline).frame(height: 24)
            HStack(spacing: OrbitSpace.s8) {
                ForEach(OrbitAppearance.allCases) { style in
                    let selected = state.appearance == style
                    Button { state.appearance = style } label: {
                        VStack(spacing: OrbitSpace.s8) {
                            AppearanceSample(style: style)
                                .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous)
                                    .strokeBorder(selected ? t.selectionFill : t.borderDefault,
                                                  lineWidth: selected ? 1.75 : 1))
                            Text(style.label).font(.callout)
                                .fontWeight(selected ? .semibold : .regular)
                        }
                        .frame(maxWidth: .infinity)
                    }.buttonStyle(.plain).accessibilityLabel(style.label)
                        .accessibilityAddTraits(selected ? .isSelected : [])
                }
            }
            .accessibilityElement(children: .contain).accessibilityLabel("界面主题")
        }
        .frame(minHeight: 116, alignment: .topLeading)
        .talosCard(t, padding: OrbitSpace.s12)
    }

    private var dockIcons: some View {
        VStack(alignment: .leading, spacing: OrbitSpace.s12) {
            HStack {
                Text("Dock 图标").font(.headline)
                Spacer()
                Toggle("同步到菜单栏", isOn: $state.useTalosBallMenuBarIcon)
                    .toggleStyle(.switch).controlSize(.small).font(.callout)
            }
            .frame(height: 24)
            HStack(spacing: OrbitSpace.s4) {
                ForEach(AppIconVariant.allCases) { variant in
                    let selected = state.selectedIconVariant == variant
                    Button {
                        state.selectedIconVariant = variant
                    } label: {
                        VStack(spacing: 4) {
                            if let img = variant.appIconImage {
                                Image(nsImage: img).resizable().interpolation(.high).frame(width: 40, height: 40)
                            }
                            Text(variant == .ring ? "环" : variant.title).font(.system(size: 12, weight: selected ? .semibold : .regular))
                                .lineLimit(1).minimumScaleFactor(0.9)
                        }
                        .frame(maxWidth: .infinity).padding(.vertical, 8)
                        .background(selected ? t.selectionWash : .clear, in: RoundedRectangle(cornerRadius: TalosTheme.radiusControl))
                        .overlay(alignment: .topTrailing) {
                            if selected {
                                RoundedRectangle(cornerRadius: TalosTheme.radiusControl)
                                    .strokeBorder(t.selectionFill, lineWidth: 1.25)
                            }
                        }.contentShape(Rectangle())
                    }
                    .buttonStyle(.plain).help(variant.subtitle).accessibilityLabel(variant.title)
                    .accessibilityAddTraits(selected ? .isSelected : [])
                }
            }
        }
        .frame(minHeight: 116, alignment: .topLeading)
        .talosCard(t, padding: OrbitSpace.s12)
    }

    private var safetySection: some View {
        section("保护与操作记录", icon: "lock.shield") {
            optionGrid(columns: state.growthPreferences == nil ? 3 : 2) {
                row("修改权限", "每份操作计划都需要签名校验，30 分钟内有效。") {
                    if let gate = state.gateStatus {
                        Label(gate.locked ? "只读" : "空闲", systemImage: gate.locked ? "lock.fill" : "checkmark.circle")
                            .foregroundStyle(gate.locked ? t.attention : t.success)
                    } else {
                        Button("检查状态") { state.refreshGateStatus() }
                    }
                }
                if let prefs = state.growthPreferences {
                    row("容量历史", prefs.recording ? "自选目录的项目名用本机密钥生成代号。按自然日保留，过期记录在维护时清除。" : "自动记录已暂停，手动采样不保存。") {
                        HStack(spacing: 10) {
                            Toggle("记录容量", isOn: Binding(get: { prefs.recording }, set: { state.changeGrowth(recording: $0) }))
                                .labelsHidden().toggleStyle(.switch)
                            Picker("保留期限",selection: Binding(get: { prefs.keepDays }, set: { days in
                                if days < prefs.keepDays { shorterPeriod = days } else { state.changeGrowth(keepDays: days) }
                            })) {
                                ForEach([7,30,91],id: \.self) { days in Text("\(days) 天").tag(days) }
                            }.labelsHidden().frame(width: 92)
                            Button("清除历史…") { clearGrowth = true }
                        }.disabled(state.isUpdatingHistory || state.isExecutingMutation || state.insights.activeTab == .growth)
                    }
                    .alert("清除 Orbit 容量历史？", isPresented: $clearGrowth) {
                        Button("取消",role:.cancel) {}
                        Button("清除历史",role:.destructive) { state.changeGrowth(clear:true) }
                    } message: { Text("清除所有范围的容量采样，不会移除源文件或会话。此操作无法撤销。") }
                    .alert("缩短历史保留时间？",isPresented:Binding(get:{shorterPeriod != nil},set:{if !$0 {shorterPeriod=nil}}),presenting:shorterPeriod) { days in
                        Button("取消", role:.cancel) {}
                        Button("保留最近 \(days) 天", role:.destructive) { state.changeGrowth(keepDays:days) }
                    } message: { _ in Text("较早的容量采样将清除，原文件不受影响。") }
                }
                row("保护目录", "跳过记忆库、对话、配置、凭据和模型权重。最近 7 天活跃的项目默认不勾选。") {
                    Button("添加目录") { state.addCustomProtectedPath() }
                }
                row("审计日志", "在访达中查看操作记录。") {
                    Button("打开日志目录") {
                        let url = FileManager.default.homeDirectoryForCurrentUser
                            .appendingPathComponent("Library/Application Support/TALOS Orbit/private/journals")
                        do {
                            try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
                            if !NSWorkspace.shared.open(url) { state.bannerError = "访达未能打开日志目录。" }
                        } catch { state.bannerError = error.localizedDescription }
                    }
                }
                row("联动 TALOS Halo 桌宠提醒", "检测到脱离宿主的孤儿监听端口、超过 5 GB 可安全释放缓存或维护操作完成时，经同 UID 本机 Unix Socket 单向通知 Halo 桌宠（零网络通信）。") {
                    Toggle("联动 TALOS Halo 桌宠提醒", isOn: $state.haloPulseEnabled)
                        .toggleStyle(.switch)
                        .labelsHidden()
                }
            }
            ForEach(state.customProtectedPaths, id: \.self) { path in
                HStack(spacing: 8) {
                    Image(systemName: "folder.badge.gearshape").foregroundStyle(t.accent)
                    Text(displayPath(path)).font(.system(size: 13, design: .monospaced)).textSelection(.enabled)
                    Spacer()
                    Button("移除保护") { state.removeCustomProtectedPath(path) }
                        .help("此目录将不再受自定义保护，文件仍保留在原处。")
                }
            }

        }
    }

    private var permissionBoundarySection: some View {
        section("权限与安全降级边界", icon: "hand.raised.shield") {
            HStack(alignment: .center, spacing: OrbitSpace.s12) {
                Text("Orbit 不安装后台特权守护进程，也不会在启动或打开设置页时被动探测 ~/Documents。未开启以下扩展权限时，概览、AI 生态管家、常规缓存清理、端口雷达与 orbit mcp 均 100% 照常可用。")
                    .font(.callout)
                    .foregroundStyle(t.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
                HStack(spacing: OrbitSpace.s8) {
                    Button {
                        state.refreshPermissionStatus()
                    } label: {
                        Label("刷新状态", systemImage: "arrow.clockwise")
                    }
                    Button {
                        openPrivacyWhitepaper()
                    } label: {
                        Label("查看隐私与安全白皮书", systemImage: "doc.text.magnifyingglass")
                    }
                }
                .fixedSize()
            }

            VStack(spacing: OrbitSpace.s12) {
                permissionItemCard(
                    title: "完全磁盘访问",
                    statusTitle: state.hasFullDiskAccess ? "已授权" : "按需降级",
                    statusSymbol: state.hasFullDiskAccess ? "checkmark.circle" : "shield.lefthalf.filled",
                    statusPositive: state.hasFullDiskAccess,
                    purpose: "支撑功能：扫描受 macOS TCC 保护的系统容器缓存（如 ~/Library/Safari、~/Library/Mail）与完整磁盘地图。",
                    degradation: "未授权降级：自动跳过受限容器并标注权限缺口数量；概览、AI 生态管家、常规缓存清理、端口雷达与 orbit mcp 100% 照常可用。",
                    buttonTitle: state.hasFullDiskAccess ? "系统设置（闲置可回收）…" : "打开系统设置…",
                    paneAnchor: "Privacy_AllFiles"
                )

                permissionItemCard(
                    title: "文稿目录访问",
                    statusTitle: "按需请求 · 不被动探测",
                    statusSymbol: "folder.badge.questionmark",
                    statusPositive: false,
                    purpose: "支撑功能：仅在「更新中心」核对 ~/Documents 下本地工程版本，或你主动选择文稿目录执行存储体检时使用。",
                    degradation: "未授权降级：仅跳过文稿目录内的本地工程比对；系统、应用与全局工具更新检查，以及概览、AI 生态管家、常规缓存清理、端口雷达与 orbit mcp 100% 照常可用。",
                    buttonTitle: "管理或回收权限…",
                    paneAnchor: "Privacy_FilesAndFolders"
                )

                permissionItemCard(
                    title: "应用管理 / 单次管理员授权",
                    statusTitle: "按需授权 · 闲置可回收",
                    statusSymbol: "app.badge.checkmark",
                    statusPositive: false,
                    purpose: "支撑功能：确认卸载或替换 /Applications 下受保护应用包，或更新系统级全局 npm 包（缺少写入权限时支持在访达显示已核验候选包手动替换）。",
                    degradation: "未授权降级：所有只读体检、用户级缓存清理、AI 生态管家、端口雷达与 orbit mcp 100% 照常可用；完成升级后可随时在系统设置关闭授权。",
                    buttonTitle: "管理或回收权限…",
                    paneAnchor: "Privacy_AppBundles"
                )
            }
        }
    }

    private func permissionItemCard(
        title: String,
        statusTitle: String,
        statusSymbol: String,
        statusPositive: Bool,
        purpose: String,
        degradation: String,
        buttonTitle: String,
        paneAnchor: String
    ) -> some View {
        VStack(alignment: .leading, spacing: OrbitSpace.s8) {
            HStack(spacing: OrbitSpace.s8) {
                Text(title).fontWeight(.semibold)
                Label(statusTitle, systemImage: statusSymbol)
                    .font(.system(size: TalosTheme.typeLabelSm, weight: .medium))
                    .foregroundStyle(statusPositive ? t.success : t.textSecondary)
                    .padding(.horizontal, OrbitSpace.s8)
                    .padding(.vertical, OrbitSpace.s4)
                    .background(statusPositive ? t.successSurface : t.sunken, in: Capsule())
                Spacer(minLength: 0)
                Button(buttonTitle) {
                    state.openSystemPrivacyPane(paneAnchor)
                }
                .controlSize(.small)
            }
            Text(purpose)
                .font(.callout)
                .foregroundStyle(t.textPrimary)
                .fixedSize(horizontal: false, vertical: true)
            Text(degradation)
                .font(.callout)
                .foregroundStyle(t.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(OrbitSpace.s12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(t.well.opacity(0.55), in: RoundedRectangle(cornerRadius: TalosTheme.radiusControl, style: .continuous))
    }

    private func openPrivacyWhitepaper() {
        if let url = OrbitPermissionBoundary.locatePrivacyWhitepaperURL(),
           NSWorkspace.shared.open(url) {
            return
        }
        showPrivacyWhitepaper = true
    }

    private func section<Content: View>(_ title: String, icon: String, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 16) {
            Label(title, systemImage: icon).font(.system(size: 16, weight: .semibold))
            content()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .talosCard(t, padding: OrbitSpace.s16)
    }

    private func optionGrid<Content: View>(columns: Int = 2, @ViewBuilder content: () -> Content) -> some View {
        LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: OrbitSpace.s12, alignment: .topLeading), count: columns),
                  alignment: .leading, spacing: OrbitSpace.s12) {
            content()
        }
    }

    private func row<Control: View>(_ title: String, _ detail: String, @ViewBuilder control: () -> Control) -> some View {
        VStack(alignment: .leading, spacing: OrbitSpace.s4) {
            HStack(spacing: OrbitSpace.s8) {
                Text(title).fontWeight(.medium)
                Spacer()
                OrbitInfoButton(title: title, detail: detail, theme: t)
            }
            control().fixedSize().frame(minHeight: TalosTheme.controlSm)
        }
        .padding(.horizontal, OrbitSpace.s12).padding(.vertical, OrbitSpace.s8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(t.well.opacity(0.55), in: RoundedRectangle(cornerRadius: TalosTheme.radiusControl))
        .accessibilityElement(children: .contain).accessibilityHint(detail)
    }
}

private struct OrbitInfoButton: View {
    let title: String
    let detail: String
    let theme: TalosTheme
    @State private var visible = false

    var body: some View {
        Button { visible = true } label: {
            Image(systemName: "info.circle").foregroundStyle(theme.textSecondary)
                .frame(width: 24, height: 24).contentShape(Rectangle())
        }
        .buttonStyle(.borderless)
        .help(detail).accessibilityLabel("\(title)说明")
        .popover(isPresented: $visible) {
            Text(detail).font(.callout).fixedSize(horizontal: false, vertical: true)
                .padding(OrbitSpace.s16).frame(width: 272, alignment: .leading)
        }
    }
}

private struct PrivacyWhitepaperSheet: View {
    let theme: TalosTheme
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: OrbitSpace.s16) {
            HStack {
                Label("TALOS Orbit 隐私与安全白皮书摘要", systemImage: "hand.raised.shield")
                    .font(.system(size: TalosTheme.typeTitleLg, weight: .semibold))
                Spacer()
                Button("关闭") { dismiss() }
            }
            ScrollView {
                VStack(alignment: .leading, spacing: OrbitSpace.s12) {
                    summaryBlock(
                        "1. 零账号、零遥测、零会话正文外传",
                        "无需登录账号，无统计埋点或崩溃上报；AI 对话正文、提示词、环境变量与本机绝对路径清单绝不外传。"
                    )
                    summaryBlock(
                        "2. 最小化本地采集与进程隐私边界",
                        "AI 目录按三态规则硬保护记忆库、凭据与模型权重；ai-depth 仅本地统计媒体占比不导出正文；端口雷达仅读取定长 PROC_PIDTASKALLINFO 与可执行文件基名，绝不调用 KERN_PROCARGS2 读取命令行参数或环境变量；容量历史目录名经本机密钥代号化保存。"
                    )
                    summaryBlock(
                        "3. 唯一可见联网边界",
                        "仅在主动打开「更新中心」或运行 orbit updates 查询固定公开源版本及确认下载经摘要与签名核验的安装包时联网；orbit mcp 与其余全部诊断清理功能全程离线。"
                    )
                    summaryBlock(
                        "4. 优雅降级与本地私有状态",
                        "未授予完全磁盘访问、文稿目录或应用管理权限时，概览、AI 生态管家、常规缓存清理、端口雷达与 orbit mcp 100% 照常可用。本地私有状态仅存于 ~/Library/Application Support/TALOS Orbit/private（权限 0700）。"
                    )
                }
            }
        }
        .padding(OrbitSpace.s24)
        .frame(width: 560, height: 460)
        .foregroundStyle(theme.textPrimary)
    }

    private func summaryBlock(_ heading: String, _ bodyText: String) -> some View {
        VStack(alignment: .leading, spacing: OrbitSpace.s4) {
            Text(heading).fontWeight(.semibold)
            Text(bodyText)
                .font(.callout)
                .foregroundStyle(theme.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(OrbitSpace.s12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(theme.sunken, in: RoundedRectangle(cornerRadius: TalosTheme.radiusControl, style: .continuous))
    }
}

struct MenuBarHUDView: View {
    @ObservedObject var state: AppState
    var embedded = false
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        let t = state.theme
        VStack(spacing: 16) {
            HStack {
                OrbitBrand(dark: state.isDarkMode, size: 24)
                Spacer()
                if !state.isWatchingStatus {
                    Button("恢复监测") { state.startLiveMonitor() }
                } else if let snap = state.status {
                    Label(formatRate(snap.network.rxBytesPerSec), systemImage: "arrow.down")
                        .monospacedDigit().foregroundStyle(t.textSecondary)
                }
            }
            if let snap = state.status {
                HStack {
                    meter("CPU", snap.cpu.usagePercent, .blue)
                    meter("内存", snap.memory.usagePercent, .purple)
                    meter("磁盘", snap.disk.usagePercent, t.viz(4))
                }
                if !state.isWatchingStatus {
                        Label("已暂停 · 上次采样", systemImage: "pause.circle").foregroundStyle(t.textSecondary)
                }
            } else if state.isWatchingStatus {
                ProgressView("正在连接…").controlSize(.small)
            } else {
                Text("暂时没有监测数据").foregroundStyle(t.textSecondary)
            }
            Divider()
            MenuBarAiCompactSection(state: state, store: state.aiEcosystem, showMain: showMain)
            Divider()
            HStack(spacing: 8) {
                Button(embedded ? "系统监测" : "打开主窗口") {
                    if embedded { state.selectedPage = .monitor }
                    showMain()
                }.buttonStyle(OrbitPrimaryButton(theme: t))
                Button("查端口") {
                    if state.selectedPage == .apps(.ports) { state.loadDevPorts() }
                    state.selectedPage = .apps(.ports)
                    showMain()
                }
                Spacer()
                if embedded {
                    Button("关闭") { dismiss() }.buttonStyle(.borderless)
                } else {
                    Button("退出") { state.shutdown(); NSApp.terminate(nil) }.buttonStyle(.borderless)
                }
            }
        }
        .padding(18).frame(width: 316).orbitGlass(t, radius: 22)
        .modifier(OrbitWindowStyle(state: state))
    }

    private func meter(_ name: String, _ value: Double, _ color: Color) -> some View {
        VStack(spacing: 8) {
            CircularGaugeRing(value: value / 100, primaryColor: color, lineWidth: 4,
                              centerTitle: String(format: "%.0f%%", value), theme: state.theme)
                .frame(width: 56, height: 56)
            Text(name).foregroundStyle(state.theme.textSecondary)
        }.frame(maxWidth: .infinity).accessibilityElement(children: .combine)
    }

    private func showMain() {
        if embedded { dismiss(); return }
        NSApp.activate(ignoringOtherApps: true)
        openWindow(id: "main-window")
    }
}

/// 单独观察嵌套的 AiEcosystemStore，确保菜单栏 HUD 随 AI 扫描结果实时刷新。
private struct MenuBarAiCompactSection: View {
    @ObservedObject var state: AppState
    @ObservedObject var store: AiEcosystemStore
    let showMain: () -> Void

    var body: some View {
        let t = state.theme
        let summary = store.summary
        let topCleanable = store.allProfiles.filter { $0.safeCacheBytes > 0 }.prefix(3)
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                HStack(spacing: 6) {
                    if case .loaded = store.phase {
                        Circle()
                            .fill(summary.safeCacheBytes > 0 ? t.success : t.textTertiary)
                            .frame(width: 6.5, height: 6.5)
                    }
                    Text("AI 生态缓存").font(.callout.weight(.semibold))
                }
                Spacer()
                switch store.phase {
                case .loaded:
                    Text(formatBytes(summary.safeCacheBytes)).font(.callout.weight(.semibold)).monospacedDigit()
                case .idle:
                    Text("未检查").font(.callout).foregroundStyle(t.textSecondary)
                case .scanning:
                    ProgressView().controlSize(.small)
                    Text("扫描中…").font(.callout).foregroundStyle(t.textSecondary)
                case .failed(let reason):
                    Label("扫描失败", systemImage: "exclamationmark.triangle")
                        .foregroundStyle(t.danger).help(displayPath(reason))
                }
            }
            if case .loaded = store.phase, !topCleanable.isEmpty {
                VStack(spacing: 5) {
                    ForEach(Array(topCleanable)) { profile in
                        Button {
                            store.selectedAppId = profile.id
                            state.selectedPage = .ai
                            showMain()
                        } label: {
                            HStack(spacing: 8) {
                                AiAppIconView(profile: profile, dark: state.isDarkMode, size: 18)
                                Text(profile.displayName)
                                    .font(.caption)
                                    .lineLimit(1)
                                    .truncationMode(.tail)
                                Spacer()
                                Text(formatBytes(profile.safeCacheBytes))
                                    .font(.caption.monospacedDigit())
                                    .foregroundStyle(t.textSecondary)
                            }
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                    }
                }
            }
            HStack(spacing: 8) {
                Button("AI 生态管家") {
                    state.selectedPage = .ai
                    showMain()
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                Spacer()
                if case .loaded = store.phase, summary.safeCacheBytes > 0 {
                    Button("一键减负…") {
                        state.selectedPage = .ai
                        showMain()
                        state.openSafeAiCleanupConfirm()
                    }
                    .buttonStyle(OrbitPrimaryButton(theme: t))
                    .controlSize(.small)
                    .disabled(state.isExecutingMutation || state.gateStatus?.locked == true)
                }
            }
        }
    }
}

private struct PlanConfirmationSheet: View {
    let plan: PlanPayload
    let selectedIds: [String]
    let theme: TalosTheme
    let operation: OperationKind
    let blocked: Bool
    let onCancel: () -> Void
    let onConfirm: () -> Void

    private var action: String { operation.action }

    var body: some View {
        let selected = Set(selectedIds)
        let items = plan.items.filter { selected.contains($0.id) && !$0.protected }
        let commonReason = operation == .update && items.count > 1 &&
            items.allSatisfy { $0.reason == items.first?.reason } ? items.first?.reason : nil
        let bytes = items.reduce(UInt64(0)) { $0 + $1.bytes }
        VStack(alignment: .leading, spacing: 16) {
            Label(operation == .update ? "核对更新" : "确认\(action)", systemImage: operation.symbol)
                .font(.system(size: TalosTheme.typeTitleLg, weight: .semibold))
            Text(plan.effectSummary).font(.callout).foregroundStyle(theme.textSecondary)
            HStack {
                Text("共 \(items.count) 项\(bytes > 0 ? " · \(formatBytes(bytes))" : "")").fontWeight(.semibold)
                Spacer()
                Image(systemName: "doc.badge.clock").foregroundStyle(theme.textSecondary)
                    .accessibilityLabel("计划 \(plan.planId)").help("计划 \(plan.planId)")
            }
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 12) {
                    ForEach(plan.warnings, id: \.self) { warning in
                        Label(displayPath(warning), systemImage: "exclamationmark.triangle").foregroundStyle(theme.attention)
                    }
                    if let commonReason {
                        Text(displayPath(commonReason)).font(.callout).foregroundStyle(theme.textSecondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    ForEach(items) { item in
                        Divider()
                        HStack {
                            OperationIcon(image: InstalledArtwork.planItem(item, operation: operation, dark: theme.isDark),
                                          fallback: operation.symbol, size: OrbitArtworkSize.tile, theme: theme)
                            Text(displayPath(item.title))
                            Spacer()
                            if plan.kind == "clean" || plan.kind == "build-artifacts" {
                                Text(CleanupImpact(item).rawValue).font(.callout).foregroundStyle(.secondary)
                            }
                            if item.requiresAdmin { Label("需要授权", systemImage: "lock") }
                            if item.bytes > 0 { Text(formatBytes(item.bytes)).monospacedDigit() }
                        }
                        if operation == .update, commonReason == nil, let reason = item.reason {
                            Text(displayPath(reason)).font(.callout).foregroundStyle(theme.textSecondary)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        if plan.kind == "deduplicate", let source = item.metadata?.sourcePath {
                            Text("保留来源  " + displayPath(source)).font(.callout).foregroundStyle(theme.textSecondary).textSelection(.enabled)
                        }
                        if let path = item.path {
                            Text(displayPath(path)).font(.system(size: 13)).foregroundStyle(theme.textSecondary)
                                .textSelection(.enabled)
                        }
                    }
                }
            }.frame(height: 224)
            if blocked {
                Label("当前只读。请先关闭此窗口，待其他操作结束后重新检查。", systemImage: "lock.fill")
                    .foregroundStyle(theme.attention)
            }
            HStack {
                Spacer()
                Button("取消", action: onCancel).keyboardShortcut(.cancelAction)
                Button(action, action: onConfirm).buttonStyle(OrbitPrimaryButton(theme: theme, destructive: plan.effect == "trash"))
                    .disabled(blocked || items.isEmpty || items.count != selected.count)
            }
        }
        .padding(24).frame(width: 540).foregroundStyle(theme.textPrimary).background(.regularMaterial)
    }
}

private struct ExecutionResultSheet: View {
    let summary: ExecutionSummary
    let theme: TalosTheme
    let activity: MutationActivity?
    let onClose: () -> Void

    private var operation: OperationKind {
        activity?.operation ?? OperationKind(kind: summary.kind, effect: "")
    }

    var body: some View {
        let byID = Dictionary((activity?.items ?? []).map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        VStack(alignment: .leading, spacing: 16) {
            Label(operation.result, systemImage: operation.symbol)
                .font(.system(size: TalosTheme.typeTitleLg, weight: .semibold))
            HStack(spacing: 12) {
                Text("完成 \(summary.succeeded)")
                let pending = summary.results.filter { $0.status == "handoff" }.count
                if pending > 0 { Text("待确认 \(pending)") }
                if summary.skipped > 0 { Text("跳过 \(summary.skipped)") }
                if summary.failed > 0 { Text("失败 \(summary.failed)") }
                if summary.partial > 0 { Text("部分完成 \(summary.partial)") }
                if summary.cancelled > 0 { Text("已停止 \(summary.cancelled)") }
            }
            if summary.reclaimedBytes > 0 { Text("已处理 \(formatBytes(summary.reclaimedBytes))").fontWeight(.semibold) }
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 8) {
                    ForEach(summary.results) { item in
                        Divider()
                        HStack {
                            let selected = byID[item.id]
                            OperationIcon(image: InstalledArtwork.planItem(selected, operation: operation, dark: theme.isDark),
                                          fallback: operation.symbol, size: OrbitArtworkSize.tile, theme: theme)
                            Text(displayPath(item.title)).fontWeight(.semibold)
                            Spacer()
                            Label(item.statusLabel, systemImage: item.status == "success" ? "checkmark.circle" : "exclamationmark.square")
                                .foregroundStyle(item.status == "success" ? theme.success : item.status == "failed" ? theme.danger : theme.attention)
                        }
                        Text(displayPath(item.message)).font(.system(size: 13)).foregroundStyle(theme.textSecondary)
                            .textSelection(.enabled)
                    }
                }
            }.frame(height: 240)
            HStack {
                Button("查看日志", systemImage: "doc.text") {
                    NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: summary.journalPath)])
                }
                .buttonStyle(.borderless)
                .help(displayPath(summary.journalPath))
                Spacer()
                Button("完成", action: onClose).buttonStyle(OrbitPrimaryButton(theme: theme)).keyboardShortcut(.defaultAction)
            }
        }
        .padding(24).frame(width: 560).foregroundStyle(theme.textPrimary).background(.regularMaterial)
    }
}
