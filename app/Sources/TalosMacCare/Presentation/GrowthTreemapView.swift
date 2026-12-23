import AppKit
import SwiftUI

/// 变化最大的两个位置优先显示。无基准、下降和不变分别标识。
struct GrowthTreemapView: View {
    let rows: [InsightRow]
    let theme: TalosTheme
    @State private var inspectedRow: InsightRow?
    @State private var expandCalm: Bool?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var growing: [InsightRow] {
        rows.filter { ($0.delta ?? 0) > 0 }.sorted { ($0.delta ?? 0) > ($1.delta ?? 0) }
    }

    private var calm: [InsightRow] {
        rows.filter { ($0.delta ?? 0) <= 0 }
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: OrbitSpace.s12) {
                if growing.isEmpty && calm.isEmpty {
                    ContentUnavailableView("暂无目录统计", systemImage: "chart.bar.xaxis")
                        .frame(maxWidth: .infinity, minHeight: 180)
                } else {
                    if !growing.isEmpty {
                        let columns = min(growing.count, 2)
                        LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: OrbitSpace.s12), count: columns),
                                  alignment: .leading, spacing: OrbitSpace.s12) {
                            ForEach(growing.prefix(2), id: \.path) { row in
                                tile(row, prominent: true)
                            }
                        }
                        .frame(maxWidth: columns == 1 ? 440 : .infinity, alignment: .leading)
                        if growing.count > 2 {
                            tileGrid(Array(growing.dropFirst(2)))
                        }
                    }
                    if !calm.isEmpty {
                        calmSummaryTile
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(OrbitSpace.s4)
        }
        .popover(item: Binding(
            get: { inspectedRow.map(IdentifiedInsightRow.init) },
            set: { if $0 == nil { inspectedRow = nil } }
        )) { wrapped in
            detailPopover(wrapped.row)
        }
    }

    private func tileGrid(_ items: [InsightRow]) -> some View {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: 208), spacing: OrbitSpace.s12)], spacing: OrbitSpace.s12) {
            ForEach(items, id: \.path) { row in
                tile(row, prominent: false)
            }
        }
    }

    private func tile(_ row: InsightRow, prominent: Bool) -> some View {
        let delta = row.delta ?? 0
        let selected = inspectedRow?.path == row.path
        let icon = row.delta == nil ? "calendar" : delta > 0 ? "arrow.up.right" : delta < 0 ? "arrow.down.right" : "equal"
        let color = delta > 0 ? theme.attention : delta < 0 ? theme.success : theme.textSecondary
        let trend = row.delta == nil ? "无基准" : delta == 0 ? "无变化" : (delta > 0 ? "+" : "−") + formatBytes(delta.magnitude)
        return Button { inspectedRow = row } label: {
            VStack(alignment: .leading, spacing: OrbitSpace.s8) {
                HStack(spacing: OrbitSpace.s8) {
                    InspectionBadge(path: row.path, symbol: icon, color: color, theme: theme)
                    Text(row.title)
                        .font(.system(size: TalosTheme.typeBodyMd, weight: .semibold))
                        .foregroundStyle(theme.textPrimary)
                        .lineLimit(2).truncationMode(.middle)
                    Spacer(minLength: 0)
                    if row.level == "warning" || row.level == "review" {
                        Image(systemName: "exclamationmark.triangle.fill")
                            .foregroundStyle(theme.attention).accessibilityLabel("需复核")
                    }
                }
                ViewThatFits(in: .horizontal) {
                    HStack(alignment: .firstTextBaseline, spacing: OrbitSpace.s8) {
                        change(trend, color: color, prominent: prominent)
                        Spacer(minLength: 0)
                        total(row.bytes)
                    }
                    VStack(alignment: .leading, spacing: OrbitSpace.s4) {
                        change(trend, color: color, prominent: prominent)
                        total(row.bytes)
                    }
                }
            }
            .orbitTile(theme, selected: selected)
        }
        .buttonStyle(.plain)
        .help(row.title)
        .accessibilityAddTraits(selected ? .isSelected : [])
        .accessibilityHint("查看容量、变化和路径")
    }

    private func change(_ value: String, color: Color, prominent: Bool) -> some View {
        Text(value)
            .font(.system(size: prominent ? TalosTheme.typeTitleLg : TalosTheme.typeBodyMd,
                          weight: .semibold, design: .rounded))
            .monospacedDigit().foregroundStyle(color).fixedSize()
    }

    private func total(_ bytes: UInt64) -> some View {
        Text("总计 " + formatBytes(bytes))
            .font(.system(size: TalosTheme.typeBodySm)).monospacedDigit()
            .foregroundStyle(theme.textSecondary).fixedSize()
    }

    private var calmSummaryTile: some View {
        let expanded = expandCalm ?? growing.isEmpty
        let calmTotal = calm.reduce(UInt64(0)) { $0 + $1.bytes }
        let caption = calm.allSatisfy { $0.delta == nil } ? "无基准" :
            calm.allSatisfy { $0.delta == 0 } ? "无变化" : "其他位置"
        return VStack(alignment: .leading, spacing: OrbitSpace.s12) {
            Button {
                withAnimation(reduceMotion ? nil : .snappy(duration: 0.2)) { expandCalm = !expanded }
            } label: {
                HStack(spacing: OrbitSpace.s8) {
                    Image(systemName: expanded ? "chevron.down" : "chevron.right").accessibilityHidden(true)
                    Text("\(caption) · \(calm.count) 项").fontWeight(.medium)
                    Text(formatBytes(calmTotal)).monospacedDigit()
                }
                .font(.system(size: TalosTheme.typeBodySm))
                .foregroundStyle(theme.textSecondary)
                .frame(minHeight: TalosTheme.controlSm)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityHint(expanded ? "收起" : "展开")
            if expanded { tileGrid(calm) }
        }
    }

    private func detailPopover(_ row: InsightRow) -> some View {
        VStack(alignment: .leading, spacing: OrbitSpace.s8) {
            HStack {
                Text(row.title).font(.headline)
                Spacer()
                Text(formatBytes(row.bytes)).font(.callout.weight(.semibold)).monospacedDigit()
            }
            if let delta = row.delta, delta != 0 {
                Text("周期变化：\(delta > 0 ? "+" : "-")\(formatBytes(delta.magnitude))")
                    .font(.system(size: TalosTheme.typeBodySm))
                    .foregroundStyle(delta > 0 ? theme.attention : theme.success)
            }
            if !row.detail.isEmpty {
                Text(row.detail).font(.system(size: TalosTheme.typeBodySm)).foregroundStyle(theme.textSecondary)
            }
            Text(displayPath(row.path))
                .font(.system(size: TalosTheme.typeBodySm, design: .monospaced))
                .foregroundStyle(theme.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
            HStack {
                Spacer()
                Button {
                    NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: row.path)])
                } label: {
                    Label("在访达中显示", systemImage: "folder")
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
            }
        }
        .padding(OrbitSpace.s16)
        .frame(width: 300)
    }
}

private struct IdentifiedInsightRow: Identifiable {
    let row: InsightRow
    var id: String { row.path }
}
