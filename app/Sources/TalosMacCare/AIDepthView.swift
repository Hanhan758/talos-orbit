import SwiftUI

extension InsightMetrics {
    var isPartial: Bool {
        if let n = eligibleFiles, let done = analyzedFiles, n > done { return true }
        if let n = packCount, let done = parsedPacks, n > done { return true }
        return false
    }
}

/// 媒体在分析样本内的比例，与其中重复编码的比率分别计算。
struct MediaBreakdown {
    let total, pictures, audio, repeated: UInt64
    var media: UInt64 { pictures + audio }
    var other: UInt64 { total - media }

    init(_ metrics: InsightMetrics?) {
        total = metrics?.textBytes ?? 0
        pictures = min(metrics?.imageBytes ?? 0, total)
        audio = min(metrics?.audioBytes ?? 0, total - pictures)
        repeated = min(metrics?.duplicateBytes ?? 0, pictures + audio)
    }

    var parts: [CapacityPart] {
        [CapacityPart(id: "photo", name: "图片", bytes: pictures, color: .blue),
         CapacityPart(id: "waveform", name: "音频", bytes: audio, color: .purple),
         CapacityPart(id: "doc.text", name: "其他", bytes: other, color: .teal)]
    }
}

struct MediaSummary: View {
    let row: InsightRow
    let sources: [InsightRow]
    @Binding var mediaPath: String?
    let theme: TalosTheme
    @State private var focus: String?

    var body: some View {
        let media = MediaBreakdown(row.metrics)
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                if sources.count > 1 {
                    Picker("日志来源", selection: Binding(get: { row.path }, set: { mediaPath = $0 })) {
                        ForEach(sources, id: \.path) { entry in Text(entry.title).tag(entry.path) }
                    }.labelsHidden().fixedSize().controlSize(.regular)
                } else { Text(row.title).fontWeight(.medium) }
                Text("近 7 天").foregroundStyle(theme.textSecondary)
                Spacer()
                if let n = row.metrics?.analyzedFiles, let all = row.metrics?.eligibleFiles {
                    Text(n == all ? "\(n) 份日志" : "已分析 \(n)/\(all) 份")
                        .foregroundStyle(n == all ? theme.textSecondary : theme.attention)
                }
                Text(formatBytes(media.total)).fontWeight(.semibold)
            }.font(.callout).monospacedDigit().padding(.horizontal, 18).padding(.top, 13)
            HStack(spacing: 20) {
                CapacityRing(parts: media.parts, value: orbitPercent(media.media, of: media.total),
                             caption: "媒体占比", theme: theme, focus: $focus, pointSize: 23)
                    .frame(minWidth: 170, idealWidth: 222, maxWidth: 248)
                VStack(spacing: 2) {
                    ForEach(media.parts) { part in
                        HStack(spacing: 10) {
                            Image(systemName: part.id).font(.system(size: 14,weight: .medium))
                                .foregroundStyle(part.color).frame(width: 18)
                            Text(part.name).font(.system(size: 14, weight:.medium))
                            Spacer(minLength: 4)
                            Text(orbitPercent(part.bytes, of: media.total)).foregroundStyle(theme.textSecondary).font(.callout)
                            Text(formatBytes(part.bytes)).fontWeight(.semibold).frame(minWidth: 78, alignment: .trailing)
                        }.monospacedDigit().padding(.horizontal, 8).frame(height: 35)
                            .background(focus == part.id ? part.color.opacity(0.09) : .clear, in: RoundedRectangle(cornerRadius: 9))
                            .contentShape(Rectangle())
                            .onHover { over in
                                if over { focus = part.id } else if focus == part.id { focus = nil }
                            }
                    }
                }.frame(minWidth: 218, maxWidth: .infinity)
                Divider().frame(height: 106)
                VStack(spacing: 9) {
                    CircularGaugeRing(value: Double(media.repeated) / Double(max(1, media.media)),
                                      primaryColor: .orange, lineWidth: 7,
                                      centerTitle: orbitPercent(media.repeated, of: media.media), theme: theme)
                        .frame(width: 75, height: 75).padding(.top, 4)
                    VStack(spacing: 3) {
                        Text("其中重复").font(.caption).foregroundStyle(theme.textSecondary)
                        Text(formatBytes(media.repeated)).font(.system(size: 16,weight: .semibold,design: .rounded))
                            .monospacedDigit().fixedSize()
                    }
                }
                .frame(minWidth: 100, idealWidth: 138, maxWidth: 160)
                .help("同一文件内的重复图片与音频，占媒体编码总量的比例。已计入媒体，不代表可释放空间。")
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("媒体中重复的部分")
                .accessibilityValue(formatBytes(media.repeated) + "，" + orbitPercent(media.repeated, of: media.media))
            }
            .frame(height: 176)
            .padding(.horizontal, 20).padding(.bottom, 7)
        }.talosCard(theme, padding: 0)
    }
}

struct AIStorageRow: View {
    let row: InsightRow
    let theme: TalosTheme

    private var symbol: String {
        if row.metrics?.packCount != nil { return "square.stack.3d.up" }
        if row.path.contains("/archived_sessions") { return "archivebox" }
        if row.metrics?.textBytes != nil { return "bubble.left.and.bubble.right" }
        if row.title.contains("库") || row.path.contains("sqlite") { return "cylinder.split.1x2" }
        if row.title.contains("备份") { return "externaldrive" }
        return "folder"
    }
    var body: some View {
        let m = row.metrics
        let hasIssue = row.level == "warning" || row.level == "review" || m?.isPartial == true
        OrbitDisclosureRow(row.title, path: row.path, bytes: row.bytes, theme: theme) {
            OrbitRowBadge(icon: symbol, color: theme.seriesColor(row.category))
        } info: {
            if let n = m?.recentBytes, n > 0 {
                Text("7 天新建 " + formatBytes(n))
                    .monospacedDigit().font(.caption).foregroundStyle(theme.textSecondary)
                    .help("近 7 天新建且仍保留的文件，非净增长")
            }
            if hasIssue {
                Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(theme.attention)
                    .accessibilityLabel("需要复核").help(row.detail)
            } else if row.level == "protected" {
                Image(systemName: "lock.fill").font(.caption).foregroundStyle(theme.textTertiary)
                    .accessibilityLabel("受保护")
            }
        } detail: {
            Text(row.detail).fixedSize(horizontal: false, vertical: true)
            if let count = m?.compactedBytes, count > 0 {
                Text("上下文压缩记录 " + formatBytes(count) + " · 其中重复媒体 " + formatBytes(m?.compactedDuplicateBytes ?? 0))
            }
        }
    }
}
