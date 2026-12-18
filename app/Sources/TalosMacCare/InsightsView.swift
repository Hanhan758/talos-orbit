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
    private var ready: Bool { !tab.needsFolder || model.folder != nil }

    var body: some View {
        VStack(alignment: .leading, spacing: 15) {
            HStack(spacing: 10) {
                tabs
                Spacer(minLength: 0)
                if let report = model.report, !report.notes.isEmpty {
                    OrbitDetailsButton(title: "统计范围与限制", messages: report.notes,
                                       warning: report.items.contains { $0.metrics?.isPartial == true }
                                        || report.notes.contains { $0.contains("不完整") || $0.contains("未完全覆盖") || $0.contains("权限影响") || $0.contains("未扫描的子目录") || $0.contains("范围外关联") })
                } else {
                    OrbitDetailsButton(title: tab.rawValue, messages: [tab.detail, tab.hint])
                }
                action
            }
            if tab.scoped && ready { controls }
            if tab == .protection { protection }
            else if busy && model.activeTab == tab {
                StoragePlaceholder(title: tab == .ai ? "正在本机分析媒体编码和快照索引…" : "正在检查" + tab.rawValue + "…", scanning: true, theme: t)
            } else if tab == .copies, let plan = model.duplicatePlan {
                duplicates(plan)
            } else if let report = model.report {
                if tab == .ai { aiResults(report) }
                else { results(report) }
            } else if tab == .ai {
                VStack(spacing: 12) {
                    Spacer()
                    Image(systemName: "waveform.and.magnifyingglass")
                        .font(.system(size: 43, weight: .light)).foregroundStyle(t.primaryBg)
                    Text("会话媒体与编辑器快照").font(.title3.weight(.semibold))
                    Label("仅本机分析 · 近 7 天", systemImage: "lock").foregroundStyle(t.textSecondary)
                    Spacer()
                }.frame(maxWidth: .infinity).talosCard(t)
            } else { empty }
        }
        .padding(20)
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
                Text(page.rawValue).tag(page)
            }
        }.pickerStyle(.segmented).labelsHidden().controlSize(.large).fixedSize()
    }

    @ViewBuilder private func aiResults(_ report: InsightReport) -> some View {
        let sources = report.items.filter { ($0.metrics?.textBytes ?? 0) > 0 }
        let rows = report.items.filter { matches([$0.title, $0.path, $0.category, $0.detail]) }
        if let chosen = sources.first(where: { $0.path == mediaPath }) ?? sources.first, search.isEmpty {
            MediaSummary(row: chosen, sources: sources, mediaPath: $mediaPath, theme: t)
                .id(chosen.path)
        }
        HStack(spacing: 8) {
            Image(systemName: "lock").accessibilityHidden(true)
            Text("只读 · \(rows.count) 项").font(.callout)
            Spacer()
            searchField
        }.padding(.horizontal, 4).foregroundStyle(t.textSecondary)
        ScrollView {
            LazyVStack(spacing: 0) {
                if rows.isEmpty {
                    Text(search.isEmpty ? "未发现可分析的数据" : "没有匹配项")
                        .foregroundStyle(t.textSecondary).padding(24)
                }
                ForEach(rows, id: \.path) { row in
                    if row.path != rows.first?.path { Divider().padding(.leading, 56) }
                    AIStorageRow(row: row, theme: t)
                }
            }.padding(6)
        }.talosCard(t, padding: 0)
    }

    @ViewBuilder private var action: some View {
        if tab == .protection {
            Button("添加路径", systemImage: "plus") { state.addCustomProtectedPath() }
                .buttonStyle(OrbitPrimaryButton(theme: t)).disabled(blocked)
        } else if model.activeTab == tab {
            Button("停止检查") { state.stopInsight() }
        } else {
            let title = !ready ? "选择目录" : tab == .growth ? "立即采样" :
                        model.report != nil || (tab == .copies && model.duplicatePlan != nil) ? "重新检查" : "开始检查"
            Button(title) {
                if !ready { state.chooseInsightFolder(); return }
                if busy { state.stopInsight() }
                search = ""; group = nil; expandedCopies.removeAll()
                state.runInsight()
            }.buttonStyle(OrbitPrimaryButton(theme: t)).disabled(blocked)
        }
    }

    private var controls: some View {
        HStack(spacing: 10) {
            Button { state.chooseInsightFolder() } label: {
                Label(model.folder.map(displayPath) ?? (tab.needsFolder ? "选择要检查的目录" : "常用位置"), systemImage: "folder")
                    .lineLimit(1).truncationMode(.middle)
            }.buttonStyle(.plain).help(model.folder ?? "选择其他目录")
            if model.folder != nil && !tab.needsFolder {
                Button {
                    state.insights.setFolder(nil)
                    if tab == .growth { state.runInsight(automatic: true) }
                } label: { Image(systemName: "xmark.circle.fill") }
                    .buttonStyle(.plain).help("返回常用位置")
            }
            Spacer(minLength: 4)
            switch tab {
            case .growth:
                Picker("比较范围", selection: $state.insights.days) {
                    Text("1 天").tag(1); Text("7 天").tag(7); Text("30 天").tag(30)
                }.frame(width: 174).onChange(of: model.days) { _, _ in state.runInsight(historyOnly: true) }
            case .copies:
                Picker("文件下限", selection: $state.insights.minimum) {
                    Text("全部").tag(0); Text("1 MiB").tag(1); Text("10 MiB").tag(10); Text("100 MiB").tag(100)
                }.frame(width: 192).onChange(of: model.minimum) { _, _ in state.insights.invalidateCopies() }
            case .backups:
                if model.folder != nil {
                    Toggle("校验 SHA-256", isOn: $state.insights.verify)
                        .onChange(of: model.verify) { _, _ in state.insights.reports[.backups] = nil }
                }
            default: EmptyView()
            }
        }.foregroundStyle(t.textSecondary).font(.callout).disabled(model.activeTab == tab)
    }

    private var empty: some View {
        VStack(spacing: 14) {
            Spacer()
            Image(systemName: tab.symbol).font(.system(size: 46, weight: .light)).foregroundStyle(t.primaryBg)
            Text(tab.needsFolder && ready ? tab.detail : tab.emptyTitle).font(.title3.weight(.semibold))
            if tab.needsFolder && ready {
                Label("目录已选定", systemImage: "checkmark.circle").font(.callout).foregroundStyle(t.success)
            }
            Spacer()
        }.frame(maxWidth: .infinity).talosCard(t)
    }

    private var searchField: some View {
        HStack(spacing: 5) {
            Image(systemName: "magnifyingglass")
            TextField("筛选名称或路径", text: $search).textFieldStyle(.plain)
            if !search.isEmpty {
                Button { search = "" } label: { Image(systemName: "xmark.circle.fill") }.buttonStyle(.plain)
            }
        }.padding(.vertical, 6).padding(.horizontal, 10).frame(width: 195)
         .background(t.subtle.opacity(0.65), in: Capsule()).foregroundStyle(t.textSecondary)
    }

    @ViewBuilder private func results(_ report: InsightReport) -> some View {
        let rows = report.items.filter {
            (group == nil || ReviewGroup($0) == group) && matches([$0.title, $0.path, $0.category, $0.detail])
        }
        if let series = report.series, !series.isEmpty, search.isEmpty {
            GrowthOverview(points: series, items: report.items, theme: t)
        }
        HStack(spacing: 8) {
            if tab == .growth {
                Text("\(rows.count) 个位置").font(.callout).foregroundStyle(t.textSecondary)
                Picker("视图", selection: $growthMatrixMode) {
                    Text("热力块").tag(true)
                    Text("列表").tag(false)
                }
                .pickerStyle(.segmented)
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
        } else {
            ScrollView {
                LazyVStack(spacing: 0) {
                    if rows.isEmpty {
                        Text(report.items.isEmpty ? "没有发现可显示的项目" : "没有匹配项").foregroundStyle(t.textSecondary).padding(24)
                    }
                    ForEach(Array(rows.enumerated()), id: \.element.path) { index, row in
                        if index > 0 { Divider().padding(.leading, 56) }
                        ReportLine(row: row, tab: tab, theme: t)
                    }
                }.padding(6)
            }.talosCard(t, padding: 0)
        }
    }

    private func matches(_ parts: [String]) -> Bool {
        search.isEmpty || parts.contains { $0.localizedCaseInsensitiveContains(search) }
    }
    private func reveal(_ path: String) -> some View {
        Button {
            let url = URL(fileURLWithPath: path)
            if FileManager.default.fileExists(atPath: path) { NSWorkspace.shared.activateFileViewerSelecting([url]) }
            else { state.toastMessage = "路径已变化，请重新检查。" }
        } label: { Image(systemName: "folder").frame(width: 24, height: 24) }
            .buttonStyle(.plain).foregroundStyle(t.textSecondary).help("在 Finder 中显示")
    }

    @ViewBuilder private func duplicates(_ plan: PlanPayload) -> some View {
        let rows = plan.items.filter { matches([$0.title, $0.path ?? "", $0.metadata?.sourcePath ?? ""]) }
        let selected = model.eligible.filter { model.selected.contains($0.id) }
        VStack(spacing: 0) {
            HStack {
                CircularGaugeRing(value: Double(model.eligible.count) / Double(max(1,plan.items.count)),
                                  primaryColor: t.viz(2), lineWidth: 4, centerTitle: "", theme: t)
                    .frame(width: 25, height: 25).accessibilityHidden(true)
                Text("\(model.eligible.count) / \(plan.items.count) 份可优化").fontWeight(.medium)
                Text(formatBytes(plan.totalBytes)).monospacedDigit().foregroundStyle(t.success)
                Divider().frame(height: 14)
                Text("来源").foregroundStyle(t.textSecondary)
                Image(systemName: "arrow.right").font(.caption).foregroundStyle(t.textTertiary)
                Text("副本").foregroundStyle(t.textSecondary)
                Spacer()
                searchField
            }.padding(14)
            Divider()
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    if rows.isEmpty { Text("未发现匹配的重复文件。").foregroundStyle(t.textSecondary).padding(18) }
                    ForEach(rows) { copy in
                        HStack(spacing: 12) {
                            if copy.protected { Image(systemName: "lock.fill").foregroundStyle(t.textSecondary) }
                            else {
                                Toggle("选择", isOn: Binding(get: { model.selected.contains(copy.id) }, set: { checked in
                                    if checked { state.insights.selected.insert(copy.id) }
                                    else { state.insights.selected.remove(copy.id) }
                                })).labelsHidden().toggleStyle(.checkbox).disabled(blocked)
                            }
                            Button {
                                if !expandedCopies.insert(copy.id).inserted { expandedCopies.remove(copy.id) }
                            } label: {
                                VStack(alignment: .leading, spacing: 5) {
                                    CopyPathPair(copy: copy,theme:t)
                                    if expandedCopies.contains(copy.id) {
                                        Text("保留  " + displayPath(copy.metadata?.sourcePath ?? copy.group ?? ""))
                                        Text("副本  " + displayPath(copy.path ?? copy.title))
                                    }
                                    if copy.protected || expandedCopies.contains(copy.id) {
                                        Text(copy.reason ?? "").font(.caption).foregroundStyle(copy.protected ? t.attention : t.textSecondary)
                                    }
                                }.frame(maxWidth: .infinity,alignment: .leading).contentShape(Rectangle())
                            }.buttonStyle(.plain).help("展开完整路径")
                            Text(formatBytes(copy.metadata?.fileBytes ?? copy.bytes)).monospacedDigit()
                            if let p = copy.path { reveal(p) }
                        }.padding(.horizontal,14).padding(.vertical,10)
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
            }.padding(14)
        }.talosCard(t,padding: 0)
    }

    private var protection: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                HStack(spacing: 8) {
                    ProtectionTile(symbol: "bubble.left.and.bubble.right", title: "AI 资产", detail: "会话、记忆、模型与快照", color: .blue, theme: t)
                    Divider().frame(height: 78)
                    ProtectionTile(symbol: "lock.shield", title: "数据与凭据", detail: "数据库、伴随文件与密钥", color: .teal, theme: t)
                    Divider().frame(height: 78)
                    ProtectionTile(symbol: "shippingbox", title: "开发项目", detail: "源码、版本库与交付目录", color: .purple, theme: t)
                }.talosCard(t)
                VStack(alignment: .leading,spacing: 12) {
                    Text("自定义保护 · \(state.customProtectedPaths.count)").font(.headline)
                    if state.customProtectedPaths.isEmpty {
                        Text("添加资料库、工作目录或单个文件，防止误操作。").foregroundStyle(t.textSecondary)
                    }
                    ForEach(state.customProtectedPaths,id: \.self) { path in
                        Divider()
                        HStack {
                            OrbitRowBadge(icon: "lock.fill",color: t.success)
                            Text(displayPath(path)).lineLimit(2).truncationMode(.middle).textSelection(.enabled)
                            Spacer()
                            Button("解除自定义保护") { state.removeCustomProtectedPath(path) }.disabled(blocked)
                        }
                    }
                }.talosCard(t)
            }.frame(maxWidth:.infinity,alignment:.leading)
        }
    }
}

private extension InsightTab {
    var emptyTitle: String {
        switch self {
        case .ai: "仅在本机汇总，不展示对话内容"
        case .copies: "选择目录后，先核对相同内容"
        case .projects: "选择 Git 仓库或项目集合"
        case .backups: "检查常用位置，或选择交付目录"
        default: "记录这台 Mac 的第一份容量基准"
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
