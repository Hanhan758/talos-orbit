import AppKit
import SwiftUI

struct CleanView: View {
    @ObservedObject var state: AppState
    @State private var filter: CacheGroup = .all

    var body: some View {
        let t = state.theme
        VStack(alignment: .leading, spacing: OrbitSpace.s12) {
            if state.isScanningClean {
                StoragePlaceholder(title: "正在扫描缓存与日志…", scanning: true, theme: t)
            } else if let plan = state.cleanPlan {
                StoragePlanView(plan: plan, selection: $state.selectedCleanIds, filter: $filter, theme: t,
                                readOnly: state.isExecutingMutation || state.gateStatus?.locked == true,
                                scanningDisabled: state.isExecutingMutation, isCleaning: state.activity?.operation == .clean, onScan: state.scanClean,
                                onConfirm: state.openCleanConfirm)
            } else {
                OrbitPageHeader(title: SidebarPage.clean.title, subtitle: "按来源查看缓存", theme: t) {
                    Button("扫描缓存") { state.scanClean() }.buttonStyle(OrbitPrimaryButton(theme: t))
                        .disabled(state.isExecutingMutation)
                }
                StoragePlaceholder(title: "扫描后查看清理项", theme: t)
            }
        }
        .padding(state.cleanPlan == nil ? OrbitSpace.s16 : 0)
    }
}

// MARK: - 缓存与构建产物共用选择和确认流程

enum CacheGroup: String, CaseIterable {
    case all = "全部", developer = "开发工具", agent = "智能体", app = "应用"

    var color: Color {
        switch self {
        case .all: .secondary
        case .developer: .blue
        case .agent: .purple
        case .app: .teal
        }
    }

    init(_ item: PlanItem) {
        switch item.group {
        case "智能体开发缓存": self = .agent
        case "开发者工具缓存": self = .developer
        default: self = .app
        }
    }
}

struct StoragePlanView: View {
    let plan: PlanPayload
    @Binding var selection: Set<String>
    @Binding var filter: CacheGroup
    let theme: TalosTheme
    let readOnly: Bool
    let scanningDisabled: Bool
    let isCleaning: Bool
    let onScan: () -> Void
    let onConfirm: () -> Void
    @State private var bubbles = false
    @State private var inspectorOverride: Bool?
    @State private var stackFilter: String?
    private var showInspector: Bool {
        get { inspectorOverride ?? !isArtifacts }
        nonmutating set { inspectorOverride = newValue }
    }
    @State private var inspectedID: String?
    @State private var inspectedCleanItem: PlanItem?
    @State private var scope: Scope = .all
    private var isArtifacts: Bool { plan.kind == "build-artifacts" }

    private enum Scope { case all, selected, download, eligible, locked }

    var body: some View {
        let identities = isArtifacts ? Dictionary(plan.items.map { ($0.id, ArtifactIdentity($0)) }, uniquingKeysWith: { first, _ in first }) : [:]
        let source = plan.items.filter { item in
            if isArtifacts { return stackFilter == nil || identities[item.id]?.stack == stackFilter }
            return filter == .all || CacheGroup(item) == filter
        }
        let sourceCount = source.lazy.filter { !$0.protected && selection.contains($0.id) }.count
        let filtered = source.filter { item in
            switch scope {
            case .eligible: !item.protected
            case .locked: item.protected
            case .all: true
            case .selected: !item.protected && selection.contains(item.id)
            case .download: CleanupImpact(item).needsNetwork
            }
        }
        // 核对始终基于完整清单。分类、表格高亮、气泡数量上限都不会改变勾选。
        let visible = bubbles ? Array(filtered.prefix(InteractiveBubbleMapView.limit)) : filtered
        let selected = plan.items.filter { !$0.protected && selection.contains($0.id) }
        let selectedBytes = selected.reduce(UInt64(0)) { $0 + $1.bytes }
        let hidden = selected.count - visible.lazy.filter { !$0.protected && selection.contains($0.id) }.count
        if isArtifacts && !plan.items.isEmpty {
            ArtifactSummary(totals: ArtifactTotals(plan: plan, identities: identities), theme: theme,
                            selection: Binding(get: { stackFilter }, set: { key in
                                stackFilter = key
                                scope = .all
                            }), activeScope: scope == .eligible ? "可清理" : scope == .locked ? "受保护" : nil) { locked in
                stackFilter = nil
                let target: Scope = locked ? .locked : .eligible
                scope = (scope == target) ? .all : target
            }
        }
        GeometryReader { proxy in
            if isArtifacts {
                let narrow = proxy.size.width < 860
                let inspected = visible.first(where: { $0.id == inspectedID }) ?? visible.first
                HStack(spacing: OrbitSpace.s12) {
                    VStack(spacing: 0) {
                        filters(source: source, sourceCount: sourceCount)
                        if visible.isEmpty {
                            StoragePlaceholder(title: emptyLabel, theme: theme)
                        } else if bubbles {
                            InteractiveBubbleMapView(nodes: visible.map(bubble), onTap: { node in
                                guard !node.protected && !readOnly else { return }
                                if !selection.insert(node.id).inserted { selection.remove(node.id) }
                            }, theme: theme)
                            .disabled(readOnly).padding(12)
                        } else {
                            ArtifactTable(items: visible, identities: identities, inspectedID: $inspectedID,
                                          selection: $selection, readOnly: readOnly, theme: theme) { id in
                                if showInspector && inspectedID == id {
                                    showInspector = false
                                } else {
                                    inspectedID = id
                                    showInspector = true
                                }
                            }
                        }
                        if !plan.items.isEmpty {
                            footer(selected: selected, hidden: hidden, limited: visible.count < filtered.count)
                        }
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    if showInspector && !bubbles && !narrow {
                        if let item = inspected {
                            CleanupInspector(item: item, selection: $selection, readOnly: readOnly, theme: theme, artifact: identities[item.id])
                                .frame(width: min(252, max(208, proxy.size.width * 0.28)))
                        }
                    }
                }
                .sheet(isPresented: Binding(
                    get: { narrow && showInspector && !bubbles && inspected != nil },
                    set: { if !$0 && narrow { showInspector = false } }
                )) {
                    if let item = inspected {
                        VStack(alignment: .trailing, spacing: OrbitSpace.s12) {
                            CleanupInspector(item: item, selection: $selection, readOnly: readOnly,
                                             theme: theme, artifact: identities[item.id])
                            Button("完成") { showInspector = false }.keyboardShortcut(.cancelAction)
                        }
                        .padding(OrbitSpace.s16).frame(width: 400, height: 376)
                    }
                }
            } else {
                VStack(spacing: 0) {
                    if !plan.items.isEmpty {
                        cleanupSummary(selected: selected, bytes: selectedBytes)
                            .padding(.horizontal, proxy.size.width < 720 ? OrbitSpace.s12 : OrbitSpace.s20)
                            .padding(.top, OrbitSpace.s12).padding(.bottom, OrbitSpace.s4)
                    }
                    filters(source: source, sourceCount: sourceCount,
                            hidden: hidden, limited: visible.count < filtered.count)
                    if visible.isEmpty {
                        StoragePlaceholder(title: emptyLabel, theme: theme)
                    } else if bubbles {
                        InteractiveBubbleMapView(nodes: visible.map(bubble), onTap: { node in
                            guard !node.protected && !readOnly else { return }
                            if !selection.insert(node.id).inserted { selection.remove(node.id) }
                        }, theme: theme)
                        .disabled(readOnly).padding(12)
                    } else {
                        CleanBentoGridView(
                            items: visible,
                            selection: $selection,
                            readOnly: readOnly,
                            isDark: theme.isDark,
                            width: proxy.size.width,
                            theme: theme
                        ) { item in
                            inspectedCleanItem = item
                        }
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .sheet(item: $inspectedCleanItem) { item in
            CleanItemDetailSheet(
                item: item,
                selection: $selection,
                readOnly: readOnly,
                isDark: theme.isDark,
                theme: theme
            ) {
                inspectedCleanItem = nil
            }
        }
        .toolbar {
            ToolbarItemGroup(placement: .primaryAction) {
                Button(action: onScan) { Label("重新扫描", systemImage: "arrow.clockwise") }
                    .help("重新扫描").disabled(scanningDisabled)
                if isArtifacts {
                    Button { bubbles.toggle() } label: {
                        Label(bubbles ? "显示列表" : "显示气泡", systemImage: bubbles ? "list.bullet" : "bubbles.and.sparkles")
                    }.help(bubbles ? "显示列表" : "显示气泡")
                    Button {
                        if bubbles { bubbles = false; showInspector = true } else { showInspector.toggle() }
                    } label: {
                        Label(showInspector && !bubbles ? "隐藏检查器" : "显示检查器", systemImage: "sidebar.right")
                    }.help(showInspector && !bubbles ? "隐藏检查器" : "显示检查器")
                } else {
                    Button { bubbles.toggle() } label: {
                        Label(bubbles ? "显示磁贴" : "显示气泡", systemImage: bubbles ? "square.grid.2x2" : "bubbles.and.sparkles")
                    }.help(bubbles ? "切换磁贴视图" : "切换气泡视图")
                }
            }
        }
    }

    private var emptyLabel: String {
        if plan.items.isEmpty { return isArtifacts ? "未发现符合条件的构建产物" : "未发现可清理的缓存" }
        switch scope {
        case .eligible: return "没有可清理的项目"
        case .locked: return "没有受保护的项目"
        case .selected: return "当前分类没有已选项目"
        case .download: return "此分类没有需下载的项目"
        case .all: return isArtifacts ? "没有匹配的构建产物" : "未发现\(filter.rawValue)缓存"
        }
    }

    private func cleanupSummary(selected: [PlanItem], bytes: UInt64) -> some View {
        let eligible = plan.items.filter { !$0.protected }
        let defaults = eligible.filter(\.selectedByDefault).map(\.id)
        let downloads = selected.filter { CleanupImpact($0).needsNetwork }.count
        return OrbitCleanupSummary(theme: theme, count: selected.count, bytes: bytes, restoringAllowed: !defaults.isEmpty,
                                   disabled: readOnly, busy: isCleaning,
                                   changePreset: { selection = selected.isEmpty ? Set(defaults) : [] }, review: onConfirm) {
            HStack(spacing: OrbitSpace.s8) {
                metric("全部可清", value: formatBytes(eligible.reduce(0) { $0 + $1.bytes }), icon: "internaldrive")
                metric("可能重新下载", value: "\(downloads) 项", icon: "arrow.down.circle")
                    .help("清理后可能需要重新下载缓存或安装依赖")
            }
        }
    }

    private func metric(_ title: String, value: String, icon: String) -> some View {
        VStack(alignment: .leading, spacing: OrbitSpace.s8) {
            Label(title, systemImage: icon).font(.callout).foregroundStyle(theme.textSecondary)
            Text(value).font(.system(size: TalosTheme.typeTitleMd, weight: .semibold, design: .rounded))
                .monospacedDigit().lineLimit(1).minimumScaleFactor(0.8)
        }
        .padding(OrbitSpace.s12).frame(maxWidth: .infinity, alignment: .leading)
        .background(theme.well.opacity(0.65), in: RoundedRectangle(cornerRadius: TalosTheme.radiusControl))
    }

    private func filters(source: [PlanItem], sourceCount: Int, hidden: Int = 0, limited: Bool = false) -> some View {
        HStack(spacing: OrbitSpace.s12) {
            Picker("显示", selection: $scope) {
                Text("全部 \(source.count)").tag(Scope.all)
                if isArtifacts {
                    Text("可清理").tag(Scope.eligible)
                    Text("受保护").tag(Scope.locked)
                }
                Text("已选 \(sourceCount)").tag(Scope.selected)
                Text("需下载").tag(Scope.download)
            }
            .pickerStyle(.segmented).labelsHidden().fixedSize().tint(theme.selectionFill)
            if !isArtifacts {
                let groups = CacheGroup.allCases.filter { $0 != .all }
                let amounts = Dictionary(grouping: plan.items.filter { !$0.protected }, by: CacheGroup.init)
                    .mapValues { $0.reduce(UInt64(0)) { $0 + $1.bytes } }
                OrbitMiniRing(segments: groups.map { ($0.color, amounts[$0] ?? 0) }, size: 24)
                    .help(groups.map { $0.rawValue + " " + formatBytes(amounts[$0] ?? 0) }.joined(separator: " · "))
                Menu {
                    Picker("来源", selection: $filter) {
                        ForEach(CacheGroup.allCases, id: \.self) { value in
                            let bytes = value == .all ? plan.totalBytes : amounts[value] ?? 0
                            Text(value.rawValue + "  " + formatBytes(bytes)).tag(value)
                        }
                    }
                } label: {
                    Text(filter == .all ? "来源" : filter.rawValue)
                }
                .menuStyle(.borderlessButton).fixedSize().tint(theme.selectionFill).help("按缓存来源筛选")
            }
            Spacer(minLength: 0)
            if isArtifacts {
                if let stackFilter {
                    Button { self.stackFilter = nil } label: {
                        Label(stackFilter, systemImage: "xmark.circle.fill")
                    }.buttonStyle(.plain).lineLimit(1).help("清除类型筛选")
                }
            } else if hidden > 0 || limited {
                revealAll(hidden: hidden)
            } else if filter != .all {
                let total = source.filter { !$0.protected }.reduce(UInt64(0)) { $0 + $1.bytes }
                Text("本类可清理 \(formatBytes(total))")
                    .font(.callout.monospacedDigit()).foregroundStyle(theme.textSecondary)
                    .lineLimit(1).help("当前来源全部可清理项目的占用")
            }
        }
        .padding(.horizontal, isArtifacts ? OrbitSpace.s8 : OrbitSpace.s20)
        .padding(.vertical, OrbitSpace.s8)
    }

    private func revealAll(hidden: Int) -> some View {
        Button(hidden > 0 ? "另有 \(hidden) 项已选 · 查看全部" : "查看全部 \(plan.items.count) 项") {
            filter = .all
            stackFilter = nil
            scope = .all
            bubbles = false
        }
        .buttonStyle(.link).font(.callout)
        .help("展开完整清单，保留当前勾选")
    }

    private func footer(selected: [PlanItem], hidden: Int, limited: Bool) -> some View {
        let defaults = plan.items.filter { !$0.protected && $0.selectedByDefault }.map(\.id)
        return VStack(alignment: .leading, spacing: OrbitSpace.s8) {
            if hidden > 0 || limited {
                revealAll(hidden: hidden)
            }
            HStack(spacing: OrbitSpace.s12) {
                Label("已选 \(selected.count) 项", systemImage: "checklist").foregroundStyle(theme.textSecondary)
                Text(formatBytes(selected.reduce(0) { $0 + $1.bytes })).fontWeight(.semibold).monospacedDigit()
                Spacer(minLength: 0)
                Button(selected.isEmpty ? "选择默认项" : "清空选择") {
                    selection = selected.isEmpty ? Set(defaults) : []
                }.buttonStyle(.link).disabled(readOnly || (selected.isEmpty && defaults.isEmpty))
                Button("核对所选…", action: onConfirm)
                    .buttonStyle(OrbitPrimaryButton(theme: theme)).disabled(readOnly || selected.isEmpty)
                    .help("确认后移入废纸篓")
            }
        }
        .padding(.horizontal, OrbitSpace.s8)
        .padding(.top, OrbitSpace.s12)
    }

    private func bubble(_ item: PlanItem) -> BubbleNode {
        let tip = [item.title, item.category, formatBytes(item.bytes), CleanupImpact(item).rawValue, item.reason, item.path]
            .compactMap { $0 }.map(displayPath).joined(separator: "\n")
        return BubbleNode(id: item.id, title: isArtifacts ? ArtifactIdentity(item).project : item.title, subtitle: item.category, bytes: item.bytes,
                          color: theme.seriesColor(item.category), selected: !item.protected && selection.contains(item.id),
                          protected: item.protected, helpText: tip, iconPath: InstalledArtwork.enclosingBundle(item.path))
    }
}

struct OrbitPageHeader<Actions: View>: View {
    let title: String
    let subtitle: String
    let theme: TalosTheme
    @ViewBuilder let actions: () -> Actions

    var body: some View {
        HStack(spacing: OrbitSpace.s12) {
            Text(subtitle).font(.body).foregroundStyle(theme.textSecondary)
            Spacer(minLength: 0)
            HStack(spacing: OrbitSpace.s8) { actions() }
                .controlSize(.regular)
                .fixedSize()
        }
    }
}

struct StoragePlaceholder: View {
    let title: String
    var scanning = false
    let theme: TalosTheme

    var body: some View {
        TalosBallLoadingView(title: title, isDark: theme.isDark, emotion: scanning ? "40" : "02",
                             ballSize: 144, theme: theme)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

struct StorageSelectionBar: View {
    let count: Int
    let bytes: UInt64
    let readOnly: Bool
    let theme: TalosTheme
    let onClear: () -> Void
    let onConfirm: () -> Void
    var onReset: (() -> Void)? = nil

    var body: some View {
        HStack(spacing: OrbitSpace.s12) {
            Label("已选 \(count) 项", systemImage: "checklist").foregroundStyle(theme.textSecondary)
            Text("独占 \(formatBytes(bytes))").fontWeight(.semibold).monospacedDigit()
                .foregroundStyle(theme.textPrimary).help("只统计勾选项目的独占空间")
            Spacer()
            if count == 0 {
                Button("选择默认项") { onReset?() }.buttonStyle(.borderless).disabled(readOnly || onReset == nil)
            } else {
                Button("清空选择", action: onClear).buttonStyle(.borderless).disabled(count == 0 || readOnly)
            }
            Button("核对所选…", action: onConfirm)
                .buttonStyle(OrbitPrimaryButton(theme: theme))
                .disabled(count == 0 || readOnly)
                .help("确认后移入废纸篓")
        }
        .font(.system(size: TalosTheme.typeBodyMd))
        .padding(.horizontal, OrbitSpace.s8)
    }
}
