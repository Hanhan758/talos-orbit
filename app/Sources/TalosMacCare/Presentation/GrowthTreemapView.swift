import AppKit
import SwiftUI

/// 存储体检 → 增长趋势：面积比例热力矩阵（消灭 12 行平铺文本，无变化项自动折叠，点击方块展开详情）
struct GrowthTreemapView: View {
    let rows: [InsightRow]
    let theme: TalosTheme
    @State private var inspectedRow: InsightRow?
    @State private var expandCalm = false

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
                        // Top 2 增长大户并排大块，直观突出谁吃掉了空间
                        let topTwo = Array(growing.prefix(2))
                        let rest = Array(growing.dropFirst(2))

                        HStack(spacing: OrbitSpace.s12) {
                            ForEach(Array(topTwo.enumerated()), id: \.element.path) { idx, row in
                                hotTile(row, rank: idx)
                            }
                        }

                        if !rest.isEmpty {
                            LazyVGrid(
                                columns: [GridItem(.adaptive(minimum: 170), spacing: OrbitSpace.s12)],
                                spacing: OrbitSpace.s12
                            ) {
                                ForEach(rest, id: \.path) { row in
                                    mildTile(row)
                                }
                            }
                        }
                    }

                    // 无变化项自动折叠成安静汇总砖，点击展开
                    if !calm.isEmpty {
                        calmSummaryTile
                    }
                }
            }
            .padding(OrbitSpace.s4)
        }
        .popover(item: Binding(
            get: { inspectedRow.map(IdentifiedInsightRow.init) },
            set: { if $0 == nil { inspectedRow = nil } }
        )) { wrapped in
            detailPopover(wrapped.row)
        }
    }

    private func hotTile(_ row: InsightRow, rank: Int) -> some View {
        let delta = row.delta ?? 0
        return Button { inspectedRow = row } label: {
            VStack(alignment: .leading, spacing: OrbitSpace.s12) {
                HStack {
                    Text(row.title)
                        .font(.system(size: TalosTheme.typeBodyMd, weight: .semibold))
                        .foregroundStyle(theme.textPrimary)
                        .lineLimit(1)
                    Spacer(minLength: 4)
                    Image(systemName: "arrow.up.right")
                        .font(.caption.weight(.bold))
                        .foregroundStyle(theme.attention)
                }
                Spacer(minLength: 0)
                VStack(alignment: .leading, spacing: 2) {
                    Text("+\(formatBytes(UInt64(max(delta, 0))))")
                        .font(.system(size: rank == 0 ? 22 : 19, weight: .bold, design: .rounded))
                        .foregroundStyle(theme.attention)
                        .monospacedDigit()
                    Text("总计 \(formatBytes(row.bytes))")
                        .font(.caption)
                        .foregroundStyle(theme.textSecondary)
                        .monospacedDigit()
                }
            }
            .padding(OrbitSpace.s16)
            .frame(minWidth: 0, maxWidth: .infinity, minHeight: 112, alignment: .leading)
            .background(
                RoundedRectangle(cornerRadius: TalosTheme.radiusControl + 4, style: .continuous)
                    .fill(theme.attentionSurface)
            )
            .overlay(
                RoundedRectangle(cornerRadius: TalosTheme.radiusControl + 4, style: .continuous)
                    .stroke(theme.attention.opacity(rank == 0 ? 0.45 : 0.25), lineWidth: 1)
            )
        }
        .buttonStyle(.plain)
    }

    private func mildTile(_ row: InsightRow) -> some View {
        let delta = row.delta ?? 0
        return Button { inspectedRow = row } label: {
            VStack(alignment: .leading, spacing: OrbitSpace.s8) {
                Text(row.title)
                    .font(.system(size: TalosTheme.typeBodySm, weight: .semibold))
                    .foregroundStyle(theme.textPrimary)
                    .lineLimit(1)
                HStack(alignment: .firstTextBaseline) {
                    Text("+\(formatBytes(UInt64(max(delta, 0))))")
                        .font(.system(size: 15, weight: .bold, design: .rounded))
                        .foregroundStyle(theme.attention)
                        .monospacedDigit()
                    Spacer(minLength: 4)
                    Text(formatBytes(row.bytes))
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(theme.textSecondary)
                }
            }
            .padding(OrbitSpace.s12)
            .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
            .background(
                RoundedRectangle(cornerRadius: TalosTheme.radiusControl, style: .continuous)
                    .fill(theme.raised)
            )
            .overlay(
                RoundedRectangle(cornerRadius: TalosTheme.radiusControl, style: .continuous)
                    .stroke(theme.borderSubtle, lineWidth: 1)
            )
        }
        .buttonStyle(.plain)
    }

    private var calmSummaryTile: some View {
        let calmTotal = calm.reduce(UInt64(0)) { $0 + $1.bytes }
        return VStack(alignment: .leading, spacing: OrbitSpace.s8) {
            Button { withAnimation(.snappy(duration: 0.2)) { expandCalm.toggle() } } label: {
                HStack(spacing: OrbitSpace.s8) {
                    Image(systemName: expandCalm ? "chevron.down" : "chevron.right")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(theme.textTertiary)
                    Text("其余 \(calm.count) 项无变化")
                        .font(.callout.weight(.medium))
                        .foregroundStyle(theme.textSecondary)
                    Text("· \(formatBytes(calmTotal))")
                        .font(.callout.monospacedDigit())
                        .foregroundStyle(theme.textTertiary)
                    Spacer()
                    Text(expandCalm ? "收起" : "点击展开")
                        .font(.caption)
                        .foregroundStyle(theme.textTertiary)
                }
                .padding(.horizontal, OrbitSpace.s16)
                .padding(.vertical, OrbitSpace.s12)
                .frame(maxWidth: .infinity)
                .background(theme.well.opacity(0.7), in: RoundedRectangle(cornerRadius: TalosTheme.radiusControl, style: .continuous))
            }
            .buttonStyle(.plain)

            if expandCalm {
                LazyVGrid(
                    columns: [GridItem(.adaptive(minimum: 170), spacing: OrbitSpace.s8)],
                    spacing: OrbitSpace.s8
                ) {
                    ForEach(calm, id: \.path) { row in
                        Button { inspectedRow = row } label: {
                            HStack {
                                Text(row.title).font(.caption.weight(.medium)).foregroundStyle(theme.textPrimary).lineLimit(1)
                                Spacer(minLength: 4)
                                Text(formatBytes(row.bytes)).font(.caption.monospacedDigit()).foregroundStyle(theme.textSecondary)
                            }
                            .padding(.horizontal, OrbitSpace.s12)
                            .padding(.vertical, OrbitSpace.s8)
                            .background(theme.raised, in: RoundedRectangle(cornerRadius: OrbitSpace.s8, style: .continuous))
                            .overlay(RoundedRectangle(cornerRadius: OrbitSpace.s8, style: .continuous).stroke(theme.borderSubtle, lineWidth: 1))
                        }
                        .buttonStyle(.plain)
                    }
                }
            }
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
                Text("周期变化：\(delta > 0 ? "+" : "-")\(formatBytes(UInt64(abs(delta))))")
                    .font(.caption)
                    .foregroundStyle(delta > 0 ? theme.attention : theme.success)
            }
            if !row.detail.isEmpty {
                Text(row.detail).font(.caption).foregroundStyle(theme.textSecondary)
            }
            Text(displayPath(row.path))
                .font(.caption2.monospaced())
                .foregroundStyle(theme.textTertiary)
                .lineLimit(2)
                .truncationMode(.middle)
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
