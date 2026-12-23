import AppKit
import SwiftUI

/// 所有深度检查都由用户发起；只有汇总容量自动采样。
struct InsightsView: View {
    @ObservedObject var state: AppState
    @State private var search = ""
    @State private var mediaPath: String?
    @State private var group: ReviewGroup?
    @State private var expandedCopies = Set<String>()
    @State private var growthMatrixMode = true
    private var t: TalosTheme { state.theme }
    private var model: InsightState { state.insights }
    private var tab: InsightTab { model.tab }
    private var busy: Bool { model.job != nil }
    private var blocked: Bool { state.isExecutingMutation || state.gateStatus?.locked == true }
    private var resultColumns: [GridItem] {
        [GridItem(.adaptive(minimum: 288), spacing: OrbitSpace.s12, alignment: .top)]
    }
    private var ready: Bool { !tab.needsFolder || model.folder != nil }
    private var landing: Bool {
        tab != .protection && model.activeTab != tab && model.report == nil
            && (tab != .copies || model.duplicatePlan == nil)
    }
    private var actionTitle: String {
        if !ready { return "选择目录" }
        if tab == .growth { return "立即采样" }
        if tab == .backups && model.folder == nil && landing { return "检查常用位置" }
        return model.report != nil || (tab == .copies && model.duplicatePlan != nil) ? "重新检查" : "开始检查"
    }

    var body: some View {
        VStack(alignment: .leading, spacing: OrbitSpace.s12) {
            HStack(spacing: OrbitSpace.s8) {
                ViewThatFits(in: .horizontal) {
                    tabs.pickerStyle(.segmented).controlSize(.large).fixedSize()
                    tabs.pickerStyle(.menu).frame(maxWidth: 180)
                }
                Spacer(minLength: 0)
                if let report = model.report, !report.notes.isEmpty {
                    OrbitDetailsButton(title: "统计范围与限制", messages: report.notes,
                                       warning: report.items.contains { $0.metrics?.isPartial == true }
                                        || report.notes.contains { $0.contains("不完整") || $0.contains("未完全覆盖") || $0.contains("权限影响") || $0.contains("未扫描的子目录") || $0.contains("范围外关联") })
                } else {
                    OrbitDetailsButton(title: tab.rawValue, messages: [tab.detail, tab.hint])
                }
                if !landing && tab != .protection { action }
            }
            if tab.scoped && ready && !landing { controls }
            if tab == .protection { protection }
            else if busy && model.activeTab == tab {
                StoragePlaceholder(title: tab == .ai ? "正在本机分析媒体编码和快照索引…" : "正在检查" + tab.rawValue + "…", scanning: true, theme: t)
            } else if tab == .copies, let plan = model.duplicatePlan {
                duplicates(plan)
            } else if let report = model.report {
                if tab == .ai { aiResults(report) }
                else { results(report) }
            } else { empty }
        }
        .padding(OrbitSpace.s20)
        .foregroundStyle(t.textPrimary)
        .onAppear {
            if tab == .growth && model.report == nil && !busy { state.runInsight(automatic: model.folder == nil) }
        }
        .onChange(of: model.folder) { _, _ in
            group = nil; search = ""; expandedCopies.removeAll()
        }
        .onChange(of: tab) { _, page in
            group = nil; search = ""; expandedCopies.removeAll()
            if page == .growth && model.report == nil && !busy { state.runInsight(automatic: model.folder == nil) }
        }
    }

    private var tabs: some View {
        Picker("检查类型", selection: Binding(get: { tab }, set: { next in
            if next != tab {
                if model.activeTab == tab { state.stopInsight() }
                state.insights.tab = next
                search = ""
            }
        })) {
            ForEach(InsightTab.allCases) { page in
                Label(page.rawValue, systemImage: page.symbol).tag(page)
            }
        }.labelsHidden().tint(t.selectionFill)
    }

    @ViewBuilder private func aiResults(_ report: InsightReport) -> some View {
        let profiles = state.aiAudit?.resolvedProfiles ?? []
        let sources = report.items.filter { ($0.metrics?.textBytes ?? 0) > 0 }
        let rows = report.items.filter { matches([$0.title, $0.path, $0.category, $0.detail]) }
        HStack(spacing: OrbitSpace.s8) {
            Label("只读 · \(rows.count) 项", systemImage: "lock")
                .font(.system(size: TalosTheme.typeBodySm))
            Spacer()
            searchField
        }.foregroundStyle(t.textSecondary)
        ScrollView {
            VStack(spacing: OrbitSpace.s12) {
                if let chosen = sources.first(where: { $0.path == mediaPath }) ?? sources.first, search.isEmpty {
                    MediaSummary(row: chosen, sources: sources, mediaPath: $mediaPath, theme: t, profiles: profiles)
                        .id(chosen.path)
                }
                if rows.isEmpty {
                    Text(search.isEmpty ? "未发现可分析的数据" : "没有匹配项")
                        .foregroundStyle(t.textSecondary).padding(OrbitSpace.s24)
                }
                LazyVGrid(columns: resultColumns, spacing: OrbitSpace.s12) {
                    ForEach(rows, id: \.path) { row in
                        AIStorageRow(row: row, theme: t, profiles: profiles)
                    }
                }
            }
        }
    }

    @ViewBuilder private var action: some View {
        if tab == .protection {
            Button("添加路径", systemImage: "plus") { state.addCustomProtectedPath() }
                .buttonStyle(OrbitPrimaryButton(theme: t)).disabled(blocked)
        } else if model.activeTab == tab {
            Button("停止检查") { state.stopInsight() }
        } else {
            Button(actionTitle) {
                if !ready { state.chooseInsightFolder(); return }
                if busy { state.stopInsight() }
                search = ""; group = nil; expandedCopies.removeAll()
                state.runInsight()
            }.buttonStyle(OrbitPrimaryButton(theme: t)).disabled(blocked)
        }
    }

    private var controls: some View {
        HStack(spacing: OrbitSpace.s8) {
            Button { state.chooseInsightFolder() } label: {
                Label(model.folder.map(displayPath) ?? (tab.needsFolder ? "选择要检查的目录" : "常用位置"), systemImage: "folder")
                    .lineLimit(1).truncationMode(.middle)
            }.buttonStyle(.plain).help(model.folder.map(displayPath) ?? "选择其他目录")
            if model.folder != nil && !tab.needsFolder {
                Button {
                    state.insights.setFolder(nil)
                    if tab == .growth { state.runInsight(automatic: true) }
                } label: { Image(systemName: "xmark.circle.fill") }
                    .buttonStyle(.plain).accessibilityLabel("返回常用位置").help("返回常用位置")
            }
            Spacer(minLength: 4)
            switch tab {
            case .growth:
                Picker("比较范围", selection: $state.insights.days) {
                    Text("1 天").tag(1); Text("7 天").tag(7); Text("30 天").tag(30)
                }.frame(width: 176).tint(t.selectionFill).onChange(of: model.days) { _, _ in state.runInsight(historyOnly: true) }
            case .copies:
                Picker("文件下限", selection: $state.insights.minimum) {
                    Text("全部").tag(0); Text("1 MiB").tag(1); Text("10 MiB").tag(10); Text("100 MiB").tag(100)
                }.frame(width: 192).tint(t.selectionFill).onChange(of: model.minimum) { _, _ in state.insights.invalidateCopies() }
            case .backups:
                if model.folder != nil {
                    Toggle("校验 SHA-256", isOn: $state.insights.verify)
                        .tint(t.selectionFill)
                        .onChange(of: model.verify) { _, _ in state.insights.reports[.backups] = nil }
                }
            default: EmptyView()
            }
        }.foregroundStyle(t.textSecondary).font(.callout).disabled(model.activeTab == tab)
    }

    private var empty: some View {
        VStack(spacing: OrbitSpace.s12) {
            Image(systemName: tab.symbol).font(.system(size: TalosTheme.controlMd, weight: .regular))
                .foregroundStyle(t.primaryBg).accessibilityHidden(true)
            Text(tab.emptyTitle).font(.system(size: TalosTheme.typeTitleLg, weight: .semibold))
            Text(tab.detail).font(.system(size: TalosTheme.typeBodyMd))
                .multilineTextAlignment(.center).foregroundStyle(t.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
            if tab == .ai {
                Label("仅在本机分析，不展示对话内容", systemImage: "lock")
                    .font(.system(size: TalosTheme.typeBodySm)).foregroundStyle(t.textSecondary)
            }
            if tab.scoped && ready && (tab != .backups || model.folder != nil) {
                controls.padding(.horizontal, OrbitSpace.s12)
                    .frame(minHeight: TalosTheme.controlMd)
                    .background(t.subtle, in: RoundedRectangle(cornerRadius: TalosTheme.radiusControl))
            }
            HStack(spacing: OrbitSpace.s12) {
                if tab == .backups && model.folder == nil {
                    Button("选择其他目录", systemImage: "folder") { state.chooseInsightFolder() }
                        .controlSize(.large)
                }
                action
            }
            .padding(.top, OrbitSpace.s4)
        }
        .frame(maxWidth: 440)
        .padding(OrbitSpace.s24)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private var searchField: some View {
        HStack(spacing: OrbitSpace.s8) {
            Image(systemName: "magnifyingglass").accessibilityHidden(true)
            TextField("筛选名称或路径", text: $search).textFieldStyle(.plain)
            if !search.isEmpty {
                Button { search = "" } label: { Image(systemName: "xmark.circle.fill") }
                    .buttonStyle(.plain).accessibilityLabel("清除筛选")
            }
        }.padding(.horizontal, OrbitSpace.s12).frame(minWidth: 144, idealWidth: 196, maxWidth: 212, minHeight: TalosTheme.controlSm)
         .background(t.subtle.opacity(0.65), in: Capsule()).foregroundStyle(t.textSecondary)
    }

    @ViewBuilder private func results(_ report: InsightReport) -> some View {
        let rows = report.items.filter {
            (group == nil || ReviewGroup($0) == group) && matches([$0.title, $0.path, $0.category, $0.detail])
        }
        if let series = report.series, !series.isEmpty, search.isEmpty {
            GrowthOverview(points: series, items: report.items, theme: t)
        }
        HStack(spacing: OrbitSpace.s8) {
            if tab == .growth {
                Text("\(rows.count) 个位置").font(.callout).foregroundStyle(t.textSecondary)
                Picker("视图", selection: $growthMatrixMode) {
                    Text("热力块").tag(true)
                    Text("列表").tag(false)
                }
                .pickerStyle(.segmented)
                .tint(t.selectionFill)
                .labelsHidden()
                .frame(width: 116)
            } else if !report.items.isEmpty {
                ReviewGroupPicker(items: report.items, theme: t, filter: $group)
            }
            Spacer(minLength: 4)
            searchField
        }.padding(.horizontal, 4)
        if tab == .growth && growthMatrixMode {
            GrowthTreemapView(rows: rows, theme: t)
        } else if tab != .growth {
            ScrollView {
                if rows.isEmpty {
                    Text(report.items.isEmpty ? "没有发现可显示的项目" : "没有匹配项")
                        .foregroundStyle(t.textSecondary).padding(OrbitSpace.s24)
                }
                LazyVGrid(columns: resultColumns, spacing: OrbitSpace.s12) {
                    ForEach(rows, id: \.path) { row in
                        InspectionResultCard(row: row, tab: tab, theme: t)
                    }
                }
            }
        } else {
            ScrollView {
                LazyVStack(spacing: 0) {
                    if rows.isEmpty {
                        Text(report.items.isEmpty ? "没有发现可显示的项目" : "没有匹配项").foregroundStyle(t.textSecondary).padding(24)
                    }
                    ForEach(Array(rows.enumerated()), id: \.element.path) { index, row in
                        if index > 0 { Divider().padding(.leading, 56) }
                        ReportLine(row: row, theme: t)
                    }
                }
            }.talosCard(t, padding: OrbitSpace.s12)
        }
    }

    private func matches(_ parts: [String]) -> Bool {
        search.isEmpty || parts.contains { $0.localizedCaseInsensitiveContains(search) }
    }
    private func reveal(_ path: String) -> some View {
        Button {
            let url = URL(fileURLWithPath: path)
            if FileManager.default.fileExists(atPath: path) { NSWorkspace.shared.activateFileViewerSelecting([url]) }
            else { state.bannerError = "路径已变化，请重新检查。" }
        } label: { Image(systemName: "folder").frame(width: TalosTheme.controlSm, height: TalosTheme.controlSm) }
            .buttonStyle(.plain).foregroundStyle(t.textSecondary).help("在访达中显示")
            .accessibilityLabel("在访达中显示" + URL(fileURLWithPath: path).lastPathComponent)
    }

    @ViewBuilder private func duplicates(_ plan: PlanPayload) -> some View {
        let rows = plan.items.filter { matches([$0.title, $0.path ?? "", $0.metadata?.sourcePath ?? ""]) }
        let selected = model.eligible.filter { model.selected.contains($0.id) }
        VStack(spacing: 0) {
            HStack {
                CircularGaugeRing(value: Double(model.eligible.count) / Double(max(1,plan.items.count)),
                                  primaryColor: t.viz(2), lineWidth: 4, centerTitle: "", theme: t)
                    .frame(width: 28, height: 28).accessibilityHidden(true)
                Text("\(model.eligible.count) / \(plan.items.count) 份可优化").fontWeight(.medium)
                Text(formatBytes(plan.totalBytes)).monospacedDigit().foregroundStyle(t.success)
                Divider().frame(height: 14)
                Text("保留来源").foregroundStyle(t.textSecondary)
                Image(systemName: "arrow.right").font(.caption).foregroundStyle(t.textTertiary)
                Text("副本").foregroundStyle(t.textSecondary)
                Spacer()
                searchField
            }.padding(.vertical, OrbitSpace.s8)
            Divider()
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    if rows.isEmpty { Text("未发现匹配的重复文件。").foregroundStyle(t.textSecondary).padding(OrbitSpace.s16) }
                    ForEach(rows) { copy in
                        let checked = !copy.protected && model.selected.contains(copy.id)
                        HStack(spacing: OrbitSpace.s12) {
                            if copy.protected {
                                Image(systemName: "lock.fill").foregroundStyle(t.textSecondary).accessibilityLabel("受保护")
                            }
                            else {
                                Toggle("选择", isOn: Binding(get: { model.selected.contains(copy.id) }, set: { checked in
                                    if checked { state.insights.selected.insert(copy.id) }
                                    else { state.insights.selected.remove(copy.id) }
                                })).labelsHidden().toggleStyle(.orbitCheck).disabled(blocked)
                                    .accessibilityLabel("选择副本" + copy.title)
                            }
                            Button {
                                if !expandedCopies.insert(copy.id).inserted { expandedCopies.remove(copy.id) }
                            } label: {
                                VStack(alignment: .leading, spacing: OrbitSpace.s4) {
                                    CopyPathPair(copy: copy,theme:t)
                                    if expandedCopies.contains(copy.id) {
                                        Text("保留  " + displayPath(copy.metadata?.sourcePath ?? copy.group ?? ""))
                                        Text("副本  " + displayPath(copy.path ?? copy.title))
                                    }
                                    if copy.protected || expandedCopies.contains(copy.id) {
                                        Text(copy.reason ?? "").font(.system(size: TalosTheme.typeBodySm)).foregroundStyle(copy.protected ? t.attention : t.textSecondary)
                                    }
                                }.frame(maxWidth: .infinity,alignment: .leading).contentShape(Rectangle())
                            }.buttonStyle(.plain)
                                .help(expandedCopies.contains(copy.id) ? "收起路径" : "展开完整路径")
                                .accessibilityHint(expandedCopies.contains(copy.id) ? "收起路径" : "展开完整路径")
                            Text(formatBytes(copy.metadata?.fileBytes ?? copy.bytes)).monospacedDigit()
                            if let p = copy.path { reveal(p) }
                        }
                        .padding(OrbitSpace.s8)
                        .background(checked ? t.selectionWash : .clear, in: RoundedRectangle(cornerRadius: TalosTheme.radiusControl))
                        .overlay {
                            if checked {
                                RoundedRectangle(cornerRadius: TalosTheme.radiusControl)
                                    .strokeBorder(t.selectionFill, lineWidth: 1)
                                    .allowsHitTesting(false)
                            }
                        }
                        Divider()
                    }
                }
            }
            Divider()
            HStack {
                Button("选中可优化项") { state.insights.selected = Set(rows.filter { !$0.protected && $0.bytes > 0 }.map(\.id)) }
                    .disabled(blocked || model.eligible.isEmpty)
                Button("取消选择") { state.insights.selected = [] }.disabled(selected.isEmpty)
                Spacer()
                Text("已选 \(selected.count) 项 · " + formatBytes(selected.reduce(0) { $0 + $1.bytes }))
                    .monospacedDigit().foregroundStyle(t.textSecondary)
                Button("核对去重") { state.confirmDuplicates() }
                    .buttonStyle(OrbitPrimaryButton(theme:t)).disabled(blocked || selected.isEmpty)
            }.padding(.top, OrbitSpace.s12)
        }.talosCard(t, padding: OrbitSpace.s12)
    }

    private var protection: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: OrbitSpace.s12) {
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: OrbitSpace.s12), count: 3), spacing: OrbitSpace.s12) {
                    ProtectionTile(symbol: "bubble.left.and.bubble.right", title: "AI 资产", detail: "会话、记忆、模型与快照", color: t.viz(3), theme: t)
                    ProtectionTile(symbol: "lock.shield", title: "数据与凭据", detail: "数据库、伴随文件与密钥", color: t.viz(2), theme: t)
                    ProtectionTile(symbol: "shippingbox", title: "开发项目", detail: "源码、版本库与交付目录", color: t.viz(1), theme: t)
                }
                HStack(spacing: OrbitSpace.s12) {
                    Text("自定义保护 · \(state.customProtectedPaths.count)").font(.headline)
                    Spacer()
                    action
                }.padding(.top, OrbitSpace.s8)
                if state.customProtectedPaths.isEmpty {
                    Label("添加资料库、工作目录或文件，防止误操作。", systemImage: "folder.badge.plus")
                        .foregroundStyle(t.textSecondary)
                }
                LazyVGrid(columns: resultColumns, spacing: OrbitSpace.s12) {
                    ForEach(state.customProtectedPaths, id: \.self) { path in
                        HStack(spacing: OrbitSpace.s12) {
                            InspectionBadge(path: path, symbol: "lock.fill", color: t.success, theme: t)
                            VStack(alignment: .leading, spacing: OrbitSpace.s4) {
                                Text(displayPath(path)).lineLimit(2).truncationMode(.middle)
                                    .textSelection(.enabled).help(displayPath(path))
                                Button("解除自定义保护") { state.removeCustomProtectedPath(path) }
                                    .disabled(blocked)
                                    .accessibilityLabel("解除自定义保护，" + displayPath(path))
                            }
                        }.orbitTile(t)
                    }
                }
            }.frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

private extension InsightTab {
    var emptyTitle: String {
        switch self {
        case .ai: "近 7 天的 AI 存储占用"
        case .copies: "核对重复文件"
        case .projects: "检查项目状态"
        case .backups: "检查资料库与备份"
        default: "记录容量基准"
        }
    }
    var hint: String {
        switch self {
        case .protection: "按路径、文件类型和目录关系核查。混有受保护文件的目录会整体保留。"
        case .ai: "统计最近 7 天未压缩会话中的媒体占用，分析 Cursor 快照索引。较大记录需要更多时间。"
        case .copies: "先按大小筛选，再比对 SHA-256。默认不选中任何副本。跳过敏感目录、链接和源码，已共享的文件仅展示。"
        case .projects: "只核查所选目录内的项目。关联工作树在其他位置时，请选择共同父目录。"
        case .backups: "默认只看文件状态。选择目录后可勾选 SHA-256，逐项核对支持的清单。"
        default: "第一次检查后，后续采样可比较各个目录的实际变化。"
        }
    }
}
