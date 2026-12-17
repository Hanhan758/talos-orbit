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
    var color: Color {
        switch self {
        case .attention: .orange
        case .review: .purple
        case .keep: .blue
        case .checked: .teal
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
        HStack(spacing: 12) {
            Button { filter = nil } label: {
                HStack(spacing: 10) {
                    OrbitMiniRing(segments: ReviewGroup.allCases.map { ($0.color, UInt64(counts[$0] ?? 0)) }, size: 36)
                    Text("全部 \(items.count)").fontWeight(.medium).monospacedDigit()
                }.padding(.horizontal, 4).contentShape(Rectangle())
            }.buttonStyle(.plain).help("查看所有项目")
            Divider().frame(height: 28)
            ForEach(ReviewGroup.allCases, id: \.self) { group in
                if let number = counts[group] {
                    Button { filter = filter == group ? nil : group } label: {
                        HStack(spacing: 5) {
                            Image(systemName: group.symbol).foregroundStyle(group.color)
                            Text(group.rawValue)
                            Text("\(number)").fontWeight(.semibold).monospacedDigit()
                        }.lineLimit(1).fixedSize()
                            .padding(.horizontal, 8).padding(.vertical, 7)
                            .background(group.color.opacity(filter == group ? 0.15 : 0), in: Capsule())
                            .contentShape(Capsule())
                    }.buttonStyle(.plain).help("筛选" + group.rawValue)
                        .accessibilityAddTraits(filter == group ? .isSelected : [])
                }
            }
        }.font(.system(size: 13))
    }
}

struct ReportLine: View {
    let row: InsightRow
    let tab: InsightTab
    let theme: TalosTheme

    private var icon: String {
        switch tab {
        case .growth:
            guard let d = row.delta else { return "folder" }
            return d > 0 ? "arrow.up.right" : d < 0 ? "arrow.down.right" : "equal"
        case .projects:
            return row.category == "恢复归档" ? "archivebox" : "point.3.connected.trianglepath.dotted"
        default:
            if row.category.contains("清单") { return "checklist" }
            if row.category.contains("库") { return "cylinder" }
            return "externaldrive"
        }
    }

    var body: some View {
        let group = ReviewGroup(row)
        let delta = row.delta ?? 0
        let color: Color = tab == .growth ? (delta > 0 ? .orange : delta < 0 ? .teal : .blue) : group.color
        OrbitDisclosureRow(row.title, path: row.path, bytes: row.bytes, theme: theme) {
            OrbitRowBadge(icon: icon, color: color)
        } info: {
            if tab == .growth {
                if let d = row.delta {
                    Text(d == 0 ? "无变化" : (d > 0 ? "+" : "−") + formatBytes(d.magnitude))
                        .monospacedDigit().foregroundStyle(d > 0 ? theme.attention : d < 0 ? theme.success : theme.textTertiary)
                        .font(.callout).help(row.detail)
                }
            } else {
                Text(row.category).font(.callout).foregroundStyle(theme.textSecondary)
                    .lineLimit(1).help(row.detail)
                Image(systemName: group.symbol).foregroundStyle(group.color)
                    .accessibilityLabel(group.rawValue).help(row.detail)
            }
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
        var parts = top.prefix(3).enumerated().map { offset, item in
            CapacityPart(id: item.path, name: item.title, bytes: item.bytes, color: [Color.blue,.purple,.teal][offset])
        }
        let others = top.dropFirst(3).reduce(UInt64(0)) { $0 + $1.bytes }
        if others > 0 { parts.append(CapacityPart(id: "#other",name: "其余",bytes: others,color: .orange)) }
        return parts
    }

    var body: some View {
        let current = points.first { $0.day == point } ?? points.last
        let breakdown = leading
        HStack(spacing: 20) {
            if points.count == 1, !breakdown.isEmpty {
                CapacityRing(parts: breakdown, value: formatBytes(current?.bytes ?? 0), caption: "跟踪合计", theme: theme, focus: $focus, pointSize: 18)
                    .frame(width: 168, height: 130)
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(breakdown) { entry in
                        HStack(spacing: 10) {
                            Circle().fill(entry.color.gradient).frame(width: 9,height: 9)
                            Text(entry.name).lineLimit(1).truncationMode(.middle)
                            Spacer(minLength: 5)
                            Text(formatBytes(entry.bytes)).monospacedDigit().fontWeight(.medium)
                        }.contentShape(Rectangle())
                        .onHover { hovering in focus = hovering ? entry.id : nil }
                    }
                }.frame(maxWidth: .infinity)
                Divider().frame(height: 65)
                VStack(spacing: 6) {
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
                        .foregroundStyle(theme.viz(3)).symbolSize(current?.day == p.day ? 50 : 16)
                }
                .chartXSelection(value: $point)
                .chartXAxis(.hidden).chartYAxis(.hidden)
                .frame(height: 88).accessibilityLabel("每日占用，单位 GB")
            }
        }
        .padding(.horizontal,18).padding(.vertical,10)
        .frame(maxWidth: .infinity)
        .talosCard(theme,padding: 0)
    }
}

struct ProtectionTile: View {
    let symbol: String
    let title: String
    let detail: String
    let color: Color
    let theme: TalosTheme
    var body: some View {
        VStack(spacing: 9) {
            Image(systemName: symbol).font(.system(size: 27, weight: .medium))
                .symbolRenderingMode(.hierarchical).foregroundStyle(color)
                .frame(width: 54,height: 54).background(color.opacity(0.1),in: Circle())
                .overlay(alignment: .bottomTrailing) {
                    Image(systemName: "checkmark.circle.fill").foregroundStyle(theme.success)
                        .background(theme.raised,in: Circle())
                }
            Text(title).font(.headline)
            Text(detail).foregroundStyle(theme.textSecondary).font(.callout).multilineTextAlignment(.center)
        }.frame(maxWidth: .infinity).padding(.vertical, 6)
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
        HStack(spacing: 10) {
            Text(compact(source)).foregroundStyle(theme.textSecondary).help(displayPath(source))
                .frame(maxWidth: .infinity, alignment: .leading)
            Image(systemName: "arrow.right").foregroundStyle(theme.textTertiary).accessibilityLabel("共享到")
            Text(compact(destination)).fontWeight(.medium).help(displayPath(destination))
                .frame(maxWidth: .infinity, alignment: .leading)
        }.lineLimit(1).truncationMode(.middle)
    }
}
