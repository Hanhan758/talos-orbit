import AppKit
import SwiftUI
import Charts

/// 所有深度检查都由用户发起；只有汇总容量自动采样。
struct InsightsView: View {
    @ObservedObject var state: AppState
    @State private var search = ""
    private var t: TalosTheme { state.theme }
    private var model: InsightState { state.insights }
    private var tab: InsightTab { model.tab }
    private var busy: Bool { model.job != nil }
    private var blocked: Bool { state.isExecutingMutation || state.gateStatus?.locked == true }
    private var ready: Bool { !tab.needsFolder || model.folder != nil }

    var body: some View {
        VStack(alignment: .leading, spacing: 15) {
            Picker("检查类型", selection: Binding(get: { tab }, set: { next in
                if next != tab { state.stopInsight(); state.insights.tab = next; search = "" }
            })) {
                ForEach(InsightTab.allCases) { page in
                    Text(page.rawValue).tag(page)
                }
            }.pickerStyle(.segmented).labelsHidden().controlSize(.large)
            header
            if tab.scoped { controls }
            if tab == .protection { protection }
            else if busy && model.activeTab == tab {
                StoragePlaceholder(title: tab == .ai ? "正在本机分析媒体编码和快照索引…" : "正在检查" + tab.rawValue + "…", scanning: true, theme: t)
            } else if tab == .copies, let plan = model.duplicatePlan {
                duplicates(plan)
            } else if let report = model.report {
                results(report)
            } else { empty }
        }
        .padding(20)
        .foregroundStyle(t.textPrimary)
        .onAppear {
            if tab == .growth && model.report == nil && !busy { state.runInsight(automatic: true) }
        }
        .onChange(of: tab) { _, page in
            if page == .growth && model.report == nil && !busy { state.runInsight(automatic: model.folder == nil) }
        }
    }

    private var header: some View {
        HStack(spacing: 12) {
            Image(systemName: tab.symbol).font(.system(size: 21, weight: .medium))
                .foregroundStyle(t.primaryBg).frame(width: 42, height: 42)
                .background(t.primaryBg.opacity(0.11), in: RoundedRectangle(cornerRadius: 13))
            VStack(alignment: .leading, spacing: 3) {
                Text(tab.rawValue).font(.system(size: 20, weight: .semibold))
                Text(tab.detail).font(.callout).foregroundStyle(t.textSecondary).fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 8)
            if tab == .protection {
                Button("添加保护路径", systemImage: "plus") { state.addCustomProtectedPath() }
                    .buttonStyle(OrbitPrimaryButton(theme: t)).disabled(blocked)
            } else if busy && model.activeTab == tab {
                Button("停止检查") { state.stopInsight() }
            } else {
                Button(!ready ? "选择目录" : tab == .growth ? "立即采样" : "开始检查") {
                    if ready { state.runInsight() } else { state.chooseInsightFolder() }
                }.buttonStyle(OrbitPrimaryButton(theme: t)).disabled(blocked)
            }
        }
    }

    private var controls: some View {
        HStack(spacing: 10) {
            Button { state.chooseInsightFolder() } label: {
                Label(model.folder.map(displayPath) ?? (tab.needsFolder ? "选择要检查的目录" : "常用位置"), systemImage: "folder")
                    .lineLimit(1).truncationMode(.middle)
            }.buttonStyle(.plain).help(model.folder ?? "选择其他目录")
            if model.folder != nil && !tab.needsFolder {
                Button { state.insights.setFolder(nil) } label: { Image(systemName: "xmark.circle.fill") }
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
            Text(tab.emptyTitle).font(.title3.weight(.semibold))
            Text(tab.hint).font(.callout).foregroundStyle(t.textSecondary).multilineTextAlignment(.center).frame(maxWidth: 430)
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
        let rows = report.items.filter { matches([$0.title, $0.path, $0.category, $0.detail]) }
        VStack(spacing: 0) {
            HStack {
                Text("检查结果").font(.headline)
                Text("\(rows.count) 项").foregroundStyle(t.textSecondary)
                Spacer()
                searchField
            }.padding(.horizontal, 16).padding(.vertical, 10)
            Divider()
            ScrollView {
                VStack(alignment: .leading, spacing: 10) {
                    if let series = report.series, !series.isEmpty { GrowthPlot(points: series, theme: t) }
                    ForEach(Array(report.notes.enumerated()), id: \.offset) { _, note in
                        Text(note).font(.callout).foregroundStyle(t.textSecondary).fixedSize(horizontal: false, vertical: true)
                    }
                    if rows.isEmpty {
                        Text(search.isEmpty ? "在本次可读取的范围内没有匹配项目。" : "没有匹配的结果。").padding(.vertical, 12)
                    }
                }.padding(.horizontal, 16).padding(.vertical, 12).frame(maxWidth: .infinity, alignment: .leading)
                LazyVStack(spacing: 0) {
                    ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                        Divider()
                        insightRow(row)
                    }
                }
            }
        }.talosCard(t, padding: 0)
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

    private func insightRow(_ row: InsightRow) -> some View {
        let protected = row.level == "protected"
        let warning = row.level == "warning"
        return HStack(alignment: .top, spacing: 12) {
            Image(systemName: protected ? "lock.fill" : warning ? "exclamationmark.triangle.fill" : "circle.fill")
                .font(.system(size: protected || warning ? 13 : 8))
                .foregroundStyle(warning ? t.attention : protected ? t.viz(3) : t.viz(2)).frame(width: 18, height: 20)
            VStack(alignment: .leading, spacing: 5) {
                HStack(alignment: .firstTextBaseline) {
                    Text(row.title).fontWeight(.semibold).lineLimit(1).truncationMode(.middle)
                    Text(row.category).font(.caption).foregroundStyle(t.textSecondary)
                }
                Text(row.detail).font(.callout).foregroundStyle(t.textSecondary).fixedSize(horizontal: false, vertical: true)
                if !row.path.isEmpty {
                    Text(displayPath(row.path)).font(.caption).foregroundStyle(t.textTertiary)
                        .lineLimit(1).truncationMode(.middle).help(row.path).textSelection(.enabled)
                }
            }.frame(maxWidth: .infinity,alignment: .leading)
            VStack(alignment: .trailing, spacing: 4) {
                Text(formatBytes(row.bytes)).fontWeight(.medium)
                if let d = row.delta {
                    Text(d == 0 ? "无变化" : (d > 0 ? "+" : "−") + formatBytes(d.magnitude))
                        .font(.callout).foregroundStyle(d > 0 ? t.attention : t.success)
                }
            }.monospacedDigit().fixedSize()
            if !row.path.isEmpty { reveal(row.path) }
        }.padding(.vertical, 13).padding(.horizontal, 16)
    }

    @ViewBuilder private func duplicates(_ plan: PlanPayload) -> some View {
        let rows = plan.items.filter { matches([$0.title, $0.path ?? "", $0.metadata?.sourcePath ?? ""]) }
        let selected = model.eligible.filter { model.selected.contains($0.id) }
        VStack(spacing: 0) {
            HStack {
                Text("\(plan.items.count) 份副本").font(.headline)
                Text("可优化 " + formatBytes(plan.totalBytes)).foregroundStyle(t.textSecondary)
                Spacer()
                searchField
            }.padding(14)
            Divider()
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    if rows.isEmpty { Text("未发现匹配的重复文件。").foregroundStyle(t.textSecondary).padding(18) }
                    ForEach(rows) { copy in
                        HStack(alignment: .top, spacing: 12) {
                            if copy.protected { Image(systemName: "lock.fill").foregroundStyle(t.textSecondary) }
                            else {
                                Toggle("选择", isOn: Binding(get: { model.selected.contains(copy.id) }, set: { checked in
                                    if checked { state.insights.selected.insert(copy.id) }
                                    else { state.insights.selected.remove(copy.id) }
                                })).labelsHidden().toggleStyle(.checkbox).disabled(blocked)
                            }
                            VStack(alignment: .leading,spacing: 5) {
                                Text(displayPath(copy.path ?? copy.title)).fontWeight(.medium).lineLimit(2).truncationMode(.middle).textSelection(.enabled)
                                Text("保留来源  " + displayPath(copy.metadata?.sourcePath ?? copy.group ?? ""))
                                    .font(.callout).foregroundStyle(t.textSecondary).lineLimit(2).truncationMode(.middle).textSelection(.enabled)
                                Text(copy.reason ?? "").font(.caption).foregroundStyle(copy.protected ? t.attention : t.textSecondary)
                            }.frame(maxWidth: .infinity,alignment: .leading)
                            Text(formatBytes(copy.metadata?.fileBytes ?? copy.bytes)).monospacedDigit()
                            if let p = copy.path { reveal(p) }
                        }.padding(14)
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
                VStack(alignment: .leading,spacing: 12) {
                    Label("内置保护",systemImage:"checkmark.shield.fill").font(.headline).foregroundStyle(t.success)
                    ForEach(["AI 对话与记忆、模型权重、Cursor 快照","数据库及伴随文件、凭据与密钥","源码、版本库与已识别的交付目录"],id: \.self) { label in
                        Divider()
                        Label(label,systemImage:"lock.fill").font(.body)
                    }
                    Text("按路径、文件类型和父子目录关系核查。无法确认安全的混合目录会整体保留。")
                        .font(.callout).foregroundStyle(t.textSecondary)
                }.talosCard(t)
                VStack(alignment: .leading,spacing: 12) {
                    Text("自定义保护 · \(state.customProtectedPaths.count)").font(.headline)
                    if state.customProtectedPaths.isEmpty {
                        Text("添加资料库、工作目录或单个文件，防止误操作。").foregroundStyle(t.textSecondary)
                    }
                    ForEach(state.customProtectedPaths,id: \.self) { path in
                        Divider()
                        HStack {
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
        case .ai: "统计最近 7 天未压缩会话中的媒体占用，分析 Cursor 快照索引。较大记录需要更多时间。"
        case .copies: "先按大小筛选，再比对 SHA-256。默认不选中任何副本。跳过敏感目录、链接和源码，已共享的文件仅展示。"
        case .projects: "只读查看本地分支、工作树和恢复材料。含未提交或未跟踪文件的目录将标记为保留。"
        case .backups: "默认只看文件状态。选择目录后可勾选 SHA-256，逐项核对支持的清单。"
        default: "第一次检查后，后续采样可比较各个目录的实际变化。"
        }
    }
}

private struct GrowthPlot: View {
    let points: [GrowthPoint]
    let theme: TalosTheme
    var body: some View {
        HStack(spacing: 24) {
            VStack(alignment: .leading, spacing: 5) {
                Text("跟踪范围合计").foregroundStyle(theme.textSecondary)
                Text(formatBytes(points.last?.bytes ?? 0)).font(.system(size: 26, weight: .semibold,design: .rounded)).monospacedDigit()
                Text("已采样 \(points.count) 天").font(.caption).foregroundStyle(theme.textTertiary)
            }
            if points.count == 1, let first = points.first {
                Spacer()
                VStack(alignment: .trailing, spacing: 6) {
                    Label("首日基准", systemImage: "calendar.badge.checkmark").foregroundStyle(theme.viz(3))
                    Text(first.day).font(.callout).monospacedDigit().foregroundStyle(theme.textSecondary)
                }
            } else {
            Chart(points,id: \.day) { p in
                let y = Double(p.bytes) / 1e9
                AreaMark(x:.value("日期",p.day),y:.value("GB",y)).foregroundStyle(LinearGradient(colors:[theme.viz(3).opacity(0.23),theme.viz(3).opacity(0.01)],startPoint:.top,endPoint:.bottom))
                LineMark(x:.value("日期",p.day),y:.value("GB",y)).foregroundStyle(theme.viz(3))
                PointMark(x:.value("日期",p.day),y:.value("GB",y)).foregroundStyle(theme.viz(3))
            }
            .chartXAxis(.hidden).chartYAxis(.hidden).frame(height: 74)
            .accessibilityLabel("每日占用趋势，单位 GB")
            }
        }.padding(14).background(theme.viz(3).opacity(0.055),in: RoundedRectangle(cornerRadius: 16))
    }
}
