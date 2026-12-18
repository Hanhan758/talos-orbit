import AppKit
import SwiftUI

struct CleanView: View {
    @ObservedObject var state: AppState
    @State private var filter: CacheGroup = .all

    var body: some View {
        let t = state.theme
        VStack(alignment: .leading, spacing: 16) {
            if state.isScanningClean {
                StoragePlaceholder(title: "正在扫描缓存与日志…", scanning: true, theme: t)
            } else if let plan = state.cleanPlan {
                StoragePlanView(plan: plan, selection: $state.selectedCleanIds, filter: $filter, theme: t,
                                readOnly: state.isExecutingMutation || state.gateStatus?.locked == true,
                                scanningDisabled: state.isExecutingMutation, onScan: state.scanClean,
                                onConfirm: state.openCleanConfirm)
            } else {
                OrbitPageHeader(title: SidebarPage.clean.title, subtitle: "按来源查看占用，逐项核对后再清理。", theme: t) {
                    Button("扫描缓存") { state.scanClean() }.buttonStyle(OrbitPrimaryButton(theme: t))
                        .disabled(state.isExecutingMutation)
                }
                StoragePlaceholder(title: "点击「扫描缓存」查看可清理的项目", theme: t)
            }
        }
        .padding(state.cleanPlan == nil ? 24 : 0)
    }
}

func storageIcon(_ symbol: String, _ color: Color) -> some View {
    Image(systemName: symbol)
        .font(.system(size: 18, weight: .medium)).foregroundStyle(color)
        .frame(width: 38, height: 38)
        .background(color.opacity(0.13), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .accessibilityHidden(true)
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
                HStack(spacing: 0) {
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
                    if showInspector && !bubbles && !visible.isEmpty {
                        Divider()
                        if let item = visible.first(where: { $0.id == inspectedID }) ?? visible.first {
                            CleanupInspector(item: item, selection: $selection, readOnly: readOnly, theme: theme, artifact: identities[item.id])
                                .frame(width: min(252, max(210, proxy.size.width * 0.28)))
                        }
                    }
                }
            } else {
                ZStack(alignment: .bottom) {
                    VStack(spacing: 0) {
                        filters(source: source, sourceCount: sourceCount)
                        Divider()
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

                    if !plan.items.isEmpty {
                        OrbitFloatingOrbButton(
                            title: "清理",
                            bytes: selectedBytes,
                            count: selected.count,
                            isDark: theme.isDark,
                            isExecuting: readOnly && scanningDisabled,
                            disabled: selected.isEmpty || readOnly,
                            theme: theme,
                            action: onConfirm
                        )
                        .padding(.bottom, OrbitSpace.s20)
                        .help(selected.isEmpty ? "请先勾选要清理的缓存磁贴" : "核对所选 \(selected.count) 项并移入废纸篓")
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
        case .download: return "当前分类没有标注为需下载的项目"
        case .all: return isArtifacts ? "没有匹配的构建产物" : "未发现\(filter.rawValue)缓存"
        }
    }

    private func filters(source: [PlanItem], sourceCount: Int) -> some View {
        HStack(spacing: 10) {
            Picker("显示", selection: $scope) {
                Text("全部 \(source.count)").tag(Scope.all)
                if isArtifacts {
                    Text("可清理").tag(Scope.eligible)
                    Text("受保护").tag(Scope.locked)
                }
                Text("已选 \(sourceCount)").tag(Scope.selected)
                Text("需下载").tag(Scope.download)
            }
            .pickerStyle(.segmented).labelsHidden().fixedSize()
            if !isArtifacts {
                let groups = CacheGroup.allCases.filter { $0 != .all }
                let amounts = Dictionary(grouping: plan.items.filter { !$0.protected }, by: CacheGroup.init)
                    .mapValues { $0.reduce(UInt64(0)) { $0 + $1.bytes } }
                OrbitMiniRing(segments: groups.map { ($0.color, amounts[$0] ?? 0) }, size: 22)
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
                .menuStyle(.borderlessButton).fixedSize().help("按缓存来源筛选")
            }
            Spacer(minLength: 0)
            if isArtifacts {
                if let stackFilter {
                    Button { self.stackFilter = nil } label: {
                        Label(stackFilter, systemImage: "xmark.circle.fill")
                    }.buttonStyle(.plain).lineLimit(1).help("清除类型筛选")
                }
            } else {
                Text(formatBytes(source.filter { !$0.protected }.reduce(UInt64(0)) { $0 + $1.bytes }))
                    .font(.callout.monospacedDigit()).foregroundStyle(.secondary)
                    .multilineTextAlignment(.trailing)
            }
        }
        .padding(.horizontal, isArtifacts ? 8 : 16).padding(.vertical, isArtifacts ? 6 : 12)
    }

    private func footer(selected: [PlanItem], hidden: Int, limited: Bool) -> some View {
        let defaults = plan.items.filter { !$0.protected && $0.selectedByDefault }.map(\.id)
        return VStack(alignment: .leading, spacing: 8) {
            if hidden > 0 || limited {
                Button(hidden > 0 ? "已选项目中有 \(hidden) 项未显示，查看全部" : "查看全部 \(plan.items.count) 项") {
                    filter = .all
                    stackFilter = nil
                    scope = .all
                    bubbles = false
                }.buttonStyle(.link).font(.callout)
            }
            HStack(spacing: 12) {
                Label("已选 \(selected.count) 项", systemImage: "checklist").foregroundStyle(.secondary)
                Text(formatBytes(selected.reduce(0) { $0 + $1.bytes })).fontWeight(.semibold).monospacedDigit()
                Spacer(minLength: 0)
                Button(selected.isEmpty ? "选择默认项" : "清空选择") {
                    selection = selected.isEmpty ? Set(defaults) : []
                }.buttonStyle(.link).disabled(readOnly || (selected.isEmpty && defaults.isEmpty))
                Button("核对所选…", action: onConfirm)
                    .buttonStyle(OrbitPrimaryButton(theme: theme)).disabled(readOnly || selected.isEmpty)
                    .help("核对后再次确认才会移入废纸篓")
            }
        }
        .padding(16).background(.regularMaterial)
    }

    private func bubble(_ item: PlanItem) -> BubbleNode {
        let tip = [item.title, item.category, formatBytes(item.bytes), CleanupImpact(item).rawValue, item.reason]
            .compactMap { $0 }.joined(separator: "\n")
        return BubbleNode(id: item.id, title: isArtifacts ? ArtifactIdentity(item).project : item.title, subtitle: item.category, bytes: item.bytes,
                          color: theme.seriesColor(item.category), selected: !item.protected && selection.contains(item.id),
                          protected: item.protected, helpText: tip, iconPath: nil)
    }
}

struct OrbitPageHeader<Actions: View>: View {
    let title: String
    let subtitle: String
    let theme: TalosTheme
    @ViewBuilder let actions: () -> Actions

    var body: some View {
        HStack(spacing: 16) {
            Text(subtitle).font(.body).foregroundStyle(theme.textSecondary)
            Spacer(minLength: 0)
            HStack(spacing: 12) { actions() }
                .controlSize(.large)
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
        HStack(spacing: 16) {
            VStack(alignment: .leading, spacing: 4) {
                Text("全部已选 \(count) 项").font(.system(size: 13)).foregroundStyle(theme.textSecondary)
                Text(formatBytes(bytes)).font(.system(size: 24, weight: .semibold).monospacedDigit())
                    .foregroundStyle(theme.textPrimary)
            }
            Spacer()
            if count == 0 {
                Button("选择默认项") { onReset?() }.buttonStyle(.borderless).disabled(readOnly || onReset == nil)
            } else {
                Button("清空选择", action: onClear).buttonStyle(.borderless).disabled(count == 0 || readOnly)
            }
            Button(action: onConfirm) { Label("核对所选项目", systemImage: "checklist") }
                .buttonStyle(OrbitPrimaryButton(theme: theme))
                .disabled(count == 0 || readOnly)
        }
        .font(.system(size: 14))
        .padding(.horizontal, 20).padding(.vertical, 14)
        .talosCard(theme, padding: 0)
    }
}
