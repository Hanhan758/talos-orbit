import AppKit
import SwiftUI

struct CleanView: View {
    @ObservedObject var state: AppState
    @State private var filter: CacheGroup = .all

    var body: some View {
        let t = state.theme
        VStack(alignment: .leading, spacing: 16) {
            if state.selectedPage == .ai {
                OrbitPageHeader(title: SidebarPage.ai.title, subtitle: "区分需要保留的模型、对话记录和可重建缓存。", theme: t) {
                    Button("分析会话与快照") { state.openInsight(.ai) }
                    Button { state.auditAiAssets() } label: { Label("重新体检", systemImage: "arrow.clockwise") }
                        .disabled(state.isAuditingAi)
                }
                if state.isAuditingAi {
                    StoragePlaceholder(title: "正在统计 AI 资产占用…", scanning: true, theme: t)
                } else if let report = state.aiAudit {
                    AssetReportView(report: report, theme: t) {
                        filter = .agent
                        state.selectedPage = .clean
                    }
                } else {
                    StoragePlaceholder(title: "未获得体检结果，请重新体检", theme: t)
                }
            } else if state.isScanningClean {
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
        .padding(state.selectedPage == .ai || state.cleanPlan == nil ? 24 : 0)
        .onChange(of: state.selectedPage, initial: true) { _, page in
            guard page == .ai else { return }
            filter = .all
            if state.aiAudit == nil && !state.isAuditingAi { state.auditAiAssets() }
        }
    }
}

func storageIcon(_ symbol: String, _ color: Color) -> some View {
    Image(systemName: symbol)
        .font(.system(size: 18, weight: .medium)).foregroundStyle(color)
        .frame(width: 38, height: 38)
        .background(color.opacity(0.13), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .accessibilityHidden(true)
}

private struct AssetReportView: View {
    let report: AiAssetAuditReport
    let theme: TalosTheme
    let showCaches: () -> Void

    var body: some View {
        let mint = theme.viz(2)
        let protected = Dictionary(grouping: report.items.filter(\.protected), by: \.category)
        let categories = protected.keys.sorted()
        let caches = report.items.filter { !$0.protected }
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                HStack(spacing: 16) {
                    VStack(alignment: .leading, spacing: 8) {
                        Label("清理时自动跳过", systemImage: "lock.fill")
                            .font(.system(size: 14, weight: .medium)).foregroundStyle(mint)
                        Text(formatBytes(report.protectedBytes))
                            .font(.system(size: 44, weight: .semibold, design: .rounded).monospacedDigit())
                            .foregroundStyle(theme.textPrimary)
                    }
                    Spacer()
                    Image(systemName: "checkmark.shield").font(.system(size: 60)).foregroundStyle(mint)
                        .accessibilityHidden(true)
                }
                .padding(.horizontal, 24).padding(.vertical, 20)
                .background(LinearGradient(colors: [.clear, mint.opacity(0.14)],
                                           startPoint: .topLeading, endPoint: .bottomTrailing))
                .talosCard(theme, padding: 0)

                if protected.isEmpty {
                    Text("本次体检未发现受保护的 AI 资产。").foregroundStyle(theme.textSecondary)
                } else {
                    VStack(spacing: 0) {
                        ForEach(categories, id: \.self) { key in
                            let items = protected[key] ?? []
                            let icon = key.contains("记忆") ? "bubble.left.and.bubble.right" : (key.contains("配置") ? "key" : "shippingbox")
                            if key != categories.first { Divider() }
                            DisclosureGroup {
                                assetDetails(items)
                            } label: {
                                HStack(spacing: 12) {
                                    storageIcon(icon, mint)
                                    VStack(alignment: .leading, spacing: 4) {
                                        Text(key).fontWeight(.semibold)
                                        Text(items.map(\.name).joined(separator: " · "))
                                            .font(.system(size: 13)).foregroundStyle(theme.textSecondary)
                                            .lineLimit(1).truncationMode(.tail)
                                    }
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                    Text(formatBytes(items.reduce(0) { $0 + $1.bytes })).monospacedDigit().fixedSize()
                                    Image(systemName: "lock").foregroundStyle(mint).accessibilityLabel("受保护")
                                }
                                .padding(.vertical, 12)
                            }
                        }
                    }
                    .padding(.horizontal, 20).padding(.vertical, 4)
                    .talosCard(theme, padding: 0)
                }
                HStack(alignment: .top, spacing: 16) {
                    DisclosureGroup {
                        assetDetails(caches)
                    } label: {
                        VStack(alignment: .leading, spacing: 4) {
                            Text("可清理的智能体缓存").fontWeight(.semibold)
                            Text("\(formatBytes(report.cleanableBytes)) · 可选项目以缓存扫描结果为准")
                                .font(.system(size: 13)).foregroundStyle(theme.textSecondary)
                        }
                    }
                    .disabled(caches.isEmpty)
                    Spacer(minLength: 0)
                    Button(action: showCaches) { Label("查看缓存", systemImage: "arrow.right") }
                        .controlSize(.large)
                }
                .talosCard(theme)
                Text("本次只读体检共统计 \(report.items.count) 项，占用 \(formatBytes(report.totalBytes))。")
                    .font(.system(size: 13)).foregroundStyle(theme.textSecondary)
            }
            .font(.system(size: 14)).foregroundStyle(theme.textPrimary)
            .padding(1)
        }
    }

    private func assetDetails(_ items: [AiAssetEntry]) -> some View {
        ForEach(items) { item in
            Divider()
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 4) {
                    Text(item.name).fontWeight(.medium)
                    Text(item.note.replacingOccurrences(of: "空间气泡", with: SidebarPage.clean.title))
                        .foregroundStyle(theme.textSecondary)
                    Text(displayPath(item.path)).foregroundStyle(theme.textTertiary)
                        .lineLimit(1).truncationMode(.middle)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                Text(formatBytes(item.bytes)).monospacedDigit().fixedSize()
                Button("定位") {
                    NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: item.path)])
                }
                .help("在访达中显示\(item.name)")
            }
            .font(.system(size: 13)).padding(.vertical, 8)
        }
    }
}

// MARK: - 缓存与构建产物共用选择和确认流程

enum CacheGroup: String, CaseIterable {
    case all = "全部", developer = "开发工具", agent = "智能体", app = "应用"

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
    @State private var showInspector = true
    @State private var inspectedID: String?
    @State private var scope: Scope = .all
    private var isArtifacts: Bool { plan.kind == "build-artifacts" }

    private enum Scope { case all, selected, download }

    var body: some View {
        let source = filter == .all ? plan.items : plan.items.filter { CacheGroup($0) == filter }
        let sourceCount = source.lazy.filter { !$0.protected && selection.contains($0.id) }.count
        let filtered = source.filter { item in
            switch scope {
            case .all: true
            case .selected: !item.protected && selection.contains(item.id)
            case .download: CleanupImpact(item).needsNetwork
            }
        }
        // 核对始终基于完整清单。分类、表格高亮、气泡数量上限都不会改变勾选。
        let visible = bubbles ? Array(filtered.prefix(InteractiveBubbleMapView.limit)) : filtered
        let selected = plan.items.filter { !$0.protected && selection.contains($0.id) }
        let hidden = selected.count - visible.lazy.filter { !$0.protected && selection.contains($0.id) }.count
        GeometryReader { proxy in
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
                        CleanupTable(items: visible, inspectedID: $inspectedID, selection: $selection,
                                     readOnly: readOnly, theme: theme)
                    }
                    if !plan.items.isEmpty {
                        footer(selected: selected, hidden: hidden, limited: visible.count < filtered.count)
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                if showInspector && !bubbles && !visible.isEmpty {
                    Divider()
                    if let item = visible.first(where: { $0.id == inspectedID }) ?? visible.first {
                        CleanupInspector(item: item, selection: $selection, readOnly: readOnly, theme: theme)
                            .frame(width: min(252, max(210, proxy.size.width * 0.28)))
                    }
                }
            }
        }
        .toolbar {
            ToolbarItemGroup(placement: .primaryAction) {
                Button(action: onScan) { Label("重新扫描", systemImage: "arrow.clockwise") }
                    .help("重新扫描").disabled(scanningDisabled)
                Button { bubbles.toggle() } label: {
                    Label(bubbles ? "显示列表" : "显示气泡", systemImage: bubbles ? "list.bullet" : "bubbles.and.sparkles")
                }.help(bubbles ? "显示列表" : "显示气泡")
                Button {
                    if bubbles { bubbles = false; showInspector = true } else { showInspector.toggle() }
                } label: {
                    Label(showInspector && !bubbles ? "隐藏检查器" : "显示检查器", systemImage: "sidebar.right")
                }.help(showInspector && !bubbles ? "隐藏检查器" : "显示检查器")
            }
        }
    }

    private var emptyLabel: String {
        if plan.items.isEmpty { return isArtifacts ? "未发现符合条件的构建产物" : "未发现可清理的缓存" }
        switch scope {
        case .selected: return "当前分类没有已选项目"
        case .download: return "当前分类没有标注为需下载的项目"
        case .all: return "未发现\(filter.rawValue)缓存"
        }
    }

    private func filters(source: [PlanItem], sourceCount: Int) -> some View {
        HStack(spacing: 10) {
            Picker("显示", selection: $scope) {
                Text("全部 \(source.count)").tag(Scope.all)
                Text("已选 \(sourceCount)").tag(Scope.selected)
                Text("需下载").tag(Scope.download)
            }
            .pickerStyle(.segmented).labelsHidden().fixedSize()
            if !isArtifacts {
                Menu {
                    Picker("来源", selection: $filter) {
                        ForEach(CacheGroup.allCases, id: \.self) { Text($0.rawValue).tag($0) }
                    }
                } label: {
                    Label(filter == .all ? "来源" : filter.rawValue, systemImage: "line.3.horizontal.decrease.circle")
                }
                .fixedSize().help("按缓存来源筛选")
            }
            Spacer(minLength: 0)
            Text("扫描到 \(formatBytes(plan.totalBytes))")
                .font(.callout.monospacedDigit()).foregroundStyle(.secondary)
                .multilineTextAlignment(.trailing)
        }
        .padding(.horizontal, 16).padding(.vertical, 12)
    }

    private func footer(selected: [PlanItem], hidden: Int, limited: Bool) -> some View {
        let defaults = plan.items.filter { !$0.protected && $0.selectedByDefault }.map(\.id)
        return VStack(alignment: .leading, spacing: 8) {
            if hidden > 0 || limited {
                Button(hidden > 0 ? "已选项目中有 \(hidden) 项未显示，查看全部" : "查看全部 \(plan.items.count) 项") {
                    filter = .all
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
                    .buttonStyle(.borderedProminent).disabled(readOnly || selected.isEmpty)
                    .help("核对后再次确认才会移入废纸篓")
            }
        }
        .padding(16).background(.regularMaterial)
    }

    private func bubble(_ item: PlanItem) -> BubbleNode {
        let tip = [item.title, item.category, formatBytes(item.bytes), CleanupImpact(item).rawValue, item.reason]
            .compactMap { $0 }.joined(separator: "\n")
        return BubbleNode(id: item.id, title: item.title, subtitle: item.category, bytes: item.bytes,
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
