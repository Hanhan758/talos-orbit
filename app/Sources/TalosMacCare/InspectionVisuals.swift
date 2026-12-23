import AppKit
import SwiftUI
import Charts

enum ReviewGroup: String, CaseIterable {
    case attention = "需留意", review = "待复核", keep = "保留", checked = "已核对"
    init(_ row: InsightRow) {
        if row.level == "warning" || row.category == "本地变更或状态未知" { self = .attention }
        else if row.level == "review" { self = .review }
        else if row.level == "protected" { self = .keep }
        else { self = .checked }
    }
    func color(in theme: TalosTheme) -> Color {
        switch self {
        case .attention: theme.attention
        case .review: theme.viz(1)
        case .keep: theme.viz(3)
        case .checked: theme.success
        }
    }
    var symbol: String {
        switch self {
        case .attention: "exclamationmark.triangle.fill"
        case .review: "magnifyingglass"
        case .keep: "lock.fill"
        case .checked: "checkmark.circle.fill"
        }
    }
}

/// 工作树与备份范围可能重叠，只比较项目数，不累加容量。
struct ReviewGroupPicker: View {
    let items: [InsightRow]
    let theme: TalosTheme
    @Binding var filter: ReviewGroup?

    var body: some View {
        let counts = Dictionary(grouping: items, by: ReviewGroup.init).mapValues(\.count)
        ViewThatFits(in: .horizontal) {
            HStack(spacing: OrbitSpace.s8) {
                Button { filter = nil } label: {
                    HStack(spacing: OrbitSpace.s8) {
                        OrbitMiniRing(segments: ReviewGroup.allCases.map { ($0.color(in: theme), UInt64(counts[$0] ?? 0)) }, size: 20)
                        Text("全部 \(items.count)").fontWeight(.medium).monospacedDigit()
                    }
                    .foregroundStyle(filter == nil ? theme.selectionInk : theme.textPrimary)
                    .padding(.horizontal, OrbitSpace.s12)
                    .frame(minHeight: TalosTheme.controlSm)
                    .background(filter == nil ? theme.selectionFill : .clear, in: Capsule())
                    .contentShape(Capsule())
                }.buttonStyle(.plain).help("查看所有项目")
                    .accessibilityAddTraits(filter == nil ? .isSelected : [])
                ForEach(ReviewGroup.allCases, id: \.self) { group in
                    if let number = counts[group] {
                        Button { filter = filter == group ? nil : group } label: {
                            HStack(spacing: OrbitSpace.s4) {
                                Image(systemName: group.symbol)
                                    .foregroundStyle(filter == group ? theme.selectionInk : group.color(in: theme))
                                    .accessibilityHidden(true)
                                Text("\(group.rawValue) \(number)").monospacedDigit()
                            }
                            .foregroundStyle(filter == group ? theme.selectionInk : theme.textPrimary)
                            .padding(.horizontal, OrbitSpace.s8)
                            .frame(minHeight: TalosTheme.controlSm)
                            .background(filter == group ? theme.selectionFill : .clear, in: Capsule())
                            .contentShape(Capsule())
                        }.buttonStyle(.plain).help("筛选" + group.rawValue)
                            .accessibilityAddTraits(filter == group ? .isSelected : [])
                    }
                }
            }.fixedSize(horizontal: true, vertical: false)
            Picker("状态", selection: $filter) {
                Text("全部 \(items.count)").tag(nil as ReviewGroup?)
                ForEach(ReviewGroup.allCases, id: \.self) { group in
                    if let number = counts[group] {
                        Label("\(group.rawValue) \(number)", systemImage: group.symbol).tag(Optional(group))
                    }
                }
            }.labelsHidden().pickerStyle(.menu).tint(theme.selectionFill)
        }.font(.system(size: TalosTheme.typeBodySm))
    }
}

/// 图标只取已确认的应用路径。其余目录以类型或检查状态表示。
struct InspectionBadge: View {
    let path: String
    let symbol: String
    let color: Color
    let theme: TalosTheme
    var image: NSImage? = nil

    var body: some View {
        if let artwork = InstalledArtwork.icon(path) ?? image {
            OperationIcon(image: artwork, fallback: symbol, size: OrbitArtworkSize.tile, theme: theme)
        } else {
            OrbitRowBadge(icon: symbol, color: color)
        }
    }
}

/// 风险、保护标记与容量常显。长路径和检查说明在当前卡片旁查看。
struct InspectionResultCard: View {
    let row: InsightRow
    let tab: InsightTab
    let theme: TalosTheme
    var image: NSImage? = nil
    @State private var expanded = false

    private var symbol: String {
        switch tab {
        case .projects: return row.category == "恢复归档" ? "archivebox" : tab.symbol
        case .ai:
            if row.metrics?.packCount != nil { return "square.stack.3d.up" }
            if row.path.contains("/archived_sessions") { return "archivebox" }
            if row.metrics?.textBytes != nil { return "bubble.left.and.bubble.right" }
        default: break
        }
        if row.category.contains("清单") { return "checklist" }
        if row.title.contains("库") || row.category.contains("库") || row.path.contains("sqlite") { return "cylinder" }
        return "externaldrive"
    }

    var body: some View {
        let group = ReviewGroup(row)
        let partial = row.metrics?.isPartial == true
        let status = partial ? "分析不完整" : group == .keep ? "受保护" : tab == .ai && group == .checked ? "只读" : group.rawValue
        let statusSymbol = partial ? "exclamationmark.triangle.fill" : tab == .ai && group == .checked ? "eye" : group.symbol
        let statusColor = partial ? theme.attention : group.color(in: theme)
        VStack(alignment: .leading, spacing: OrbitSpace.s8) {
            Button { expanded.toggle() } label: {
                HStack(spacing: OrbitSpace.s12) {
                    InspectionBadge(path: row.path, symbol: symbol, color: theme.seriesColor(row.category), theme: theme, image: image)
                    VStack(alignment: .leading, spacing: OrbitSpace.s4) {
                        Text(row.title).font(.system(size: TalosTheme.typeBodyMd, weight: .semibold))
                            .lineLimit(2).truncationMode(.middle).help(row.title)
                        Text(row.category).foregroundStyle(theme.textSecondary)
                            .lineLimit(1).truncationMode(.middle).help(row.category)
                    }
                    Spacer(minLength: 0)
                    Image(systemName: "info.circle")
                        .foregroundStyle(theme.textSecondary).accessibilityHidden(true)
                }.contentShape(Rectangle())
            }.buttonStyle(.plain)
                .accessibilityLabel("\(row.title)，\(row.category)")
                .accessibilityHint("查看检查说明和路径")
                .help("查看检查说明和路径")
                .popover(isPresented: $expanded) { details }
            HStack(spacing: OrbitSpace.s8) {
                Label(status, systemImage: statusSymbol)
                    .foregroundStyle(statusColor).help(row.detail)
                if row.level == "protected" && (partial || group != .keep) {
                    Image(systemName: "lock.fill").accessibilityLabel("受保护").help("受保护")
                }
                Spacer(minLength: 0)
                Text(formatBytes(row.bytes))
                    .font(.system(size: TalosTheme.typeTitleSm, weight: .semibold, design: .rounded))
                    .monospacedDigit().fixedSize()
                if !row.path.isEmpty {
                    Button {
                        NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: row.path)])
                    } label: {
                        Image(systemName: "folder").frame(width: TalosTheme.controlSm, height: TalosTheme.controlSm)
                    }
                    .buttonStyle(.plain).foregroundStyle(theme.textSecondary)
                    .accessibilityLabel("在访达中显示" + row.title).help("在访达中显示")
                }
            }
            if tab == .ai, let recent = row.metrics?.recentBytes, recent > 0 {
                Text("近 7 天新建 " + formatBytes(recent))
                    .monospacedDigit().foregroundStyle(theme.textSecondary)
                    .help("仅统计仍保留的文件，不代表净增长。")
            }
        }
        .font(.system(size: TalosTheme.typeBodySm))
        .orbitTile(theme, selected: expanded)
    }

    private var details: some View {
        ViewThatFits(in: .vertical) {
            detailText
            ScrollView { detailText }
        }
        .frame(width: 328)
        .frame(maxHeight: 320)
        .padding(OrbitSpace.s16)
    }

    private var detailText: some View {
        VStack(alignment: .leading, spacing: OrbitSpace.s8) {
            Text(row.title).font(.system(size: TalosTheme.typeTitleSm, weight: .semibold))
            Text(row.category).foregroundStyle(theme.textSecondary)
            if !row.detail.isEmpty { Text(row.detail) }
            if let count = row.metrics?.compactedBytes, count > 0 {
                Text("上下文压缩记录 " + formatBytes(count) + " · 其中重复媒体 " + formatBytes(row.metrics?.compactedDuplicateBytes ?? 0))
            }
            if !row.path.isEmpty {
                Text(displayPath(row.path)).font(.system(size: TalosTheme.typeBodySm, design: .monospaced))
                    .foregroundStyle(theme.textSecondary)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .fixedSize(horizontal: false, vertical: true)
        .font(.system(size: TalosTheme.typeBodyMd))
        .foregroundStyle(theme.textPrimary)
        .textSelection(.enabled)
    }
}

/// 增长列表保留对齐的数值列，方便逐行对照。
struct ReportLine: View {
    let row: InsightRow
    let theme: TalosTheme

    var body: some View {
        let delta = row.delta ?? 0
        let symbol = row.delta == nil ? "folder" : delta > 0 ? "arrow.up.right" : delta < 0 ? "arrow.down.right" : "equal"
        let color = delta > 0 ? theme.attention : delta < 0 ? theme.success : theme.textSecondary
        OrbitDisclosureRow(row.title, path: row.path, bytes: row.bytes, theme: theme) {
            InspectionBadge(path: row.path, symbol: symbol, color: color, theme: theme)
        } info: {
            Text(row.delta == nil ? "无基准" : delta == 0 ? "无变化" : (delta > 0 ? "+" : "−") + formatBytes(delta.magnitude))
                .monospacedDigit().foregroundStyle(color).font(.callout).help(row.detail)
        } detail: {
            Text(row.detail).fixedSize(horizontal: false, vertical: true)
        }
    }
}

struct GrowthOverview: View {
    let points: [GrowthPoint]
    let items: [InsightRow]
    let theme: TalosTheme
    @State private var focus: String?
    @State private var point: String?

    private var leading: [CapacityPart] {
        let top = items.sorted { $0.bytes > $1.bytes }.filter { $0.bytes > 0 }
        var parts = top.prefix(3).map { item in
            CapacityPart(id: item.path, name: item.title, bytes: item.bytes, color: theme.seriesColor(item.path))
        }
        let others = top.dropFirst(3).reduce(UInt64(0)) { $0 + $1.bytes }
        if others > 0 { parts.append(CapacityPart(id: "#other",name: "其余",bytes: others,color: theme.viz(4))) }
        return parts
    }

    var body: some View {
        let current = points.first { $0.day == point } ?? points.last
        let breakdown = leading
        HStack(spacing: OrbitSpace.s16) {
            if points.count == 1, !breakdown.isEmpty {
                CapacityRing(parts: breakdown, value: formatBytes(current?.bytes ?? 0), caption: "跟踪合计", theme: theme, focus: $focus, pointSize: 18)
                    .frame(width: 168, height: 130)
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(breakdown) { entry in
                        HStack(spacing: OrbitSpace.s8) {
                            Circle().fill(entry.color).frame(width: 8, height: 8).accessibilityHidden(true)
                            Text(entry.name).lineLimit(1).truncationMode(.middle)
                            Spacer(minLength: OrbitSpace.s4)
                            Text(formatBytes(entry.bytes)).monospacedDigit().fontWeight(.medium)
                        }
                        .padding(.horizontal, OrbitSpace.s4)
                        .background(focus == entry.id ? theme.selectionWash : .clear, in: RoundedRectangle(cornerRadius: OrbitSpace.s4))
                        .contentShape(Rectangle())
                        .onHover { hovering in focus = hovering ? entry.id : nil }
                    }
                }.frame(maxWidth: .infinity)
                Divider().frame(height: 64)
                VStack(spacing: OrbitSpace.s8) {
                    Image(systemName: "calendar.badge.checkmark").font(.system(size: 24)).foregroundStyle(theme.primaryBg)
                    Text("首日基准").fontWeight(.medium)
                    Text(current?.day ?? "").font(.callout).foregroundStyle(theme.textSecondary)
                }.frame(width: 125)
            } else {
                VStack(alignment: .leading, spacing: 4) {
                    Text(current?.day ?? "跟踪合计").font(.callout).foregroundStyle(theme.textSecondary)
                    Text(formatBytes(current?.bytes ?? 0)).font(.system(size: 26,weight: .semibold,design: .rounded)).monospacedDigit()
                    Text("已采样 \(points.count) 天").font(.caption).foregroundStyle(theme.textTertiary)
                }.frame(minWidth: 138, alignment: .leading)
                Chart(points,id: \.day) { p in
                    let y = Double(p.bytes) / 1e9
                    AreaMark(x: .value("日期",p.day), y: .value("GB",y)).foregroundStyle(LinearGradient(colors: [theme.viz(3).opacity(0.23),.clear],startPoint: .top,endPoint: .bottom))
                    LineMark(x: .value("日期",p.day), y: .value("GB",y)).foregroundStyle(theme.viz(3))
                    PointMark(x: .value("日期",p.day), y: .value("GB",y))
                        .foregroundStyle(point == p.day ? theme.selectionFill : theme.viz(3))
                        .symbolSize(current?.day == p.day ? 64 : 16)
                }
                .chartXSelection(value: $point)
                .chartXAxis(.hidden).chartYAxis(.hidden)
                .frame(height: 88).accessibilityLabel("每日占用，单位 GB")
            }
        }
        .frame(maxWidth: .infinity)
        .talosCard(theme, padding: OrbitSpace.s12)
    }
}

struct ProtectionTile: View {
    let symbol: String
    let title: String
    let detail: String
    let color: Color
    let theme: TalosTheme
    var body: some View {
        HStack(spacing: OrbitSpace.s12) {
            OrbitRowBadge(icon: symbol, color: color)
            VStack(alignment: .leading, spacing: OrbitSpace.s4) {
                Text(title).font(.headline)
                Text(detail).foregroundStyle(theme.textSecondary).font(.system(size: TalosTheme.typeBodySm))
                    .fixedSize(horizontal: false, vertical: true)
            }
        }.orbitTile(theme)
            .accessibilityElement(children: .combine)
    }
}

struct CopyPathPair: View {
    let copy: PlanItem
    let theme: TalosTheme

    private func compact(_ path: String) -> String {
        let p = URL(fileURLWithPath: path)
        return p.deletingLastPathComponent().lastPathComponent + "/" + p.lastPathComponent
    }

    var body: some View {
        let source = copy.metadata?.sourcePath ?? copy.group ?? ""
        let destination = copy.path ?? copy.title
        HStack(spacing: OrbitSpace.s12) {
            Text(compact(source)).foregroundStyle(theme.textSecondary).help(displayPath(source))
                .frame(maxWidth: .infinity, alignment: .leading)
            Image(systemName: "arrow.right").foregroundStyle(theme.textTertiary).accessibilityLabel("共享到")
            Text(compact(destination)).fontWeight(.medium).help(displayPath(destination))
                .frame(maxWidth: .infinity, alignment: .leading)
        }.lineLimit(1).truncationMode(.middle)
    }
}
