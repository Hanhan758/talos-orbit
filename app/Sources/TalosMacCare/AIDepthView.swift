import AppKit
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

    var parts: [CapacityPart] { parts(in: .light) }

    func parts(in theme: TalosTheme) -> [CapacityPart] {
        [CapacityPart(id: "photo", name: "图片", bytes: pictures, color: theme.viz(3)),
         CapacityPart(id: "waveform", name: "音频", bytes: audio, color: theme.viz(1)),
         CapacityPart(id: "doc.text", name: "其他", bytes: other, color: theme.viz(2))]
    }
}

struct MediaSummary: View {
    let row: InsightRow
    let sources: [InsightRow]
    @Binding var mediaPath: String?
    let theme: TalosTheme
    var profiles: [AiAppProfile] = []
    @State private var focus: String?

    var body: some View {
        let media = MediaBreakdown(row.metrics)
        let parts = media.parts(in: theme)
        VStack(spacing: OrbitSpace.s8) {
            HStack(spacing: OrbitSpace.s8) {
                InspectionBadge(path: row.path, symbol: "waveform", color: theme.viz(3), theme: theme,
                                image: AIStorageRow.artwork(row, profiles: profiles, theme: theme))
                if sources.count > 1 {
                    Picker("日志来源", selection: Binding(get: { row.path }, set: { mediaPath = $0 })) {
                        ForEach(sources, id: \.path) { entry in Text(entry.title).tag(entry.path) }
                    }.labelsHidden().controlSize(.regular).tint(theme.selectionFill).frame(maxWidth: 196)
                } else { Text(row.title).fontWeight(.medium) }
                Text("近 7 天").foregroundStyle(theme.textSecondary)
                Spacer()
                if let n = row.metrics?.analyzedFiles, let all = row.metrics?.eligibleFiles {
                    Text(n == all ? "\(n) 份日志" : "已分析 \(n)/\(all) 份")
                        .foregroundStyle(n == all ? theme.textSecondary : theme.attention)
                }
                Text(formatBytes(media.total))
                    .font(.system(size: TalosTheme.typeTitleLg, weight: .semibold, design: .rounded))
                    .monospacedDigit().fixedSize()
                    .accessibilityLabel("日志样本总量 " + formatBytes(media.total))
            }.font(.system(size: TalosTheme.typeBodySm)).monospacedDigit()
            HStack(spacing: OrbitSpace.s12) {
                CapacityRing(parts: parts, value: orbitPercent(media.media, of: media.total),
                             caption: "媒体占比", theme: theme, focus: $focus, pointSize: 20)
                    .frame(minWidth: 144, idealWidth: 196, maxWidth: 220)
                VStack(spacing: OrbitSpace.s4) {
                    ForEach(parts) { part in
                        HStack(spacing: OrbitSpace.s8) {
                            Image(systemName: part.id).font(.system(size: 14,weight: .medium))
                                .foregroundStyle(part.color).frame(width: TalosTheme.iconDefault).accessibilityHidden(true)
                            Text(part.name).font(.system(size: 14, weight:.medium))
                            Spacer(minLength: 4)
                            Text(orbitPercent(part.bytes, of: media.total)).foregroundStyle(theme.textSecondary).font(.callout)
                            Text(formatBytes(part.bytes)).fontWeight(.semibold).frame(minWidth: 78, alignment: .trailing)
                        }.monospacedDigit().padding(.horizontal, 8).frame(minHeight: TalosTheme.controlSm)
                            .background(focus == part.id ? theme.selectionWash : .clear, in: RoundedRectangle(cornerRadius: TalosTheme.radiusControl))
                            .contentShape(Rectangle())
                            .onHover { over in
                                if over { focus = part.id } else if focus == part.id { focus = nil }
                            }
                    }
                }.frame(minWidth: 212, maxWidth: .infinity)
                Divider().frame(height: 104)
                VStack(spacing: OrbitSpace.s8) {
                    CircularGaugeRing(value: Double(media.repeated) / Double(max(1, media.media)),
                                      primaryColor: theme.viz(4), lineWidth: 8,
                                      centerTitle: orbitPercent(media.repeated, of: media.media), theme: theme)
                        .frame(width: 72, height: 72).padding(.top, 4)
                    VStack(spacing: OrbitSpace.s4) {
                        Text("其中重复").font(.system(size: TalosTheme.typeBodySm)).foregroundStyle(theme.textSecondary)
                        Text(formatBytes(media.repeated)).font(.system(size: TalosTheme.typeBodyMd, weight: .semibold, design: .rounded))
                            .monospacedDigit().fixedSize()
                    }
                }
                .frame(minWidth: 100, idealWidth: 132, maxWidth: 160)
                .help("同一文件内的重复图片与音频，占媒体编码总量的比例。已计入媒体，不代表可释放空间。")
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("媒体中重复的部分")
                .accessibilityValue(formatBytes(media.repeated) + "，" + orbitPercent(media.repeated, of: media.media))
            }
            .frame(height: 128)
            Label("重复媒体已计入总量，不代表可释放空间。", systemImage: "info.circle")
                .font(.system(size: TalosTheme.typeBodySm)).foregroundStyle(theme.textSecondary)
                .frame(maxWidth: .infinity, alignment: .leading)
        }.talosCard(theme, padding: OrbitSpace.s12)
    }
}

struct AIStorageRow: View {
    let row: InsightRow
    let theme: TalosTheme

    var profiles: [AiAppProfile] = []

    // 只从检查器明确标注的来源解析，不用文件名猜测应用归属。
    @MainActor
    static func artwork(_ row: InsightRow, profiles: [AiAppProfile], theme: TalosTheme) -> NSImage? {
        let profileID: String
        switch row.category {
        case "Codex": profileID = "codex"
        case "Claude": profileID = "claude-code"
        case "Cursor": profileID = "cursor"
        case "Obsidian": profileID = "obsidian"
        case "Noos": profileID = "noos"
        default: return nil
        }
        if let profile = profiles.first(where: { $0.id == profileID }),
           let image = AiAppIconResolver.icon(for: profile, dark: theme.isDark) { return image }
        switch profileID {
        case "codex": return DevToolLogoView.loadLogo(key: "codex")
        case "claude-code": return DevToolLogoView.loadLogo(key: "claude")
        case "cursor", "obsidian":
            let id = profileID == "cursor" ? "com.todesktop.230313mzl4w4u92" : "md.obsidian"
            return InstalledArtwork.icon(NSWorkspace.shared.urlForApplication(withBundleIdentifier: id)?.path, identity: id)
        default: return nil
        }
    }

    var body: some View {
        InspectionResultCard(row: row, tab: .ai, theme: theme, image: Self.artwork(row, profiles: profiles, theme: theme))
    }
}
