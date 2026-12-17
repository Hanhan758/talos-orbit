import SwiftUI

struct AssetGroup: Identifiable {
    let id: String
    let name: String
    let icon: String
    let color: Color
    let items: [AiAssetEntry]
    var bytes: UInt64 { items.reduce(0) { $0 + $1.bytes } }
    var slice: CapacityPart { CapacityPart(id: id, name: name, bytes: bytes, color: color) }

    static func groups(_ entries: [AiAssetEntry], theme t: TalosTheme) -> [Self] {
        let categories = Dictionary(grouping: entries) { $0.protected ? $0.category : "cache" }
        return categories.map { key, items -> Self in
            let style: (String, String, Color)
            switch key {
            case "Agent 配置": style = ("配置与历史", "slider.horizontal.3", .blue)
            case "Agent 记忆库": style = ("会话与记忆", "bubble.left.and.bubble.right", .teal)
            case "本地大模型权重": style = ("模型权重", "cube", .purple)
            case "受保护目录": style = ("其他保护项", "folder.badge.lock", .pink)
            case "cache": style = ("可清缓存", "sparkles", .orange)
            default: style = (key, "shield", t.seriesColor(key))
            }
            return AssetGroup(id: key, name: style.0, icon: style.1, color: style.2, items: items)
        }.sorted { a, b in
            if (a.id == "cache") != (b.id == "cache") { return b.id == "cache" }
            return a.bytes == b.bytes ? a.id < b.id : a.bytes > b.bytes
        }
    }
}

struct AssetReportView: View {
    let report: AiAssetAuditReport
    let theme: TalosTheme
    let showCaches: () -> Void
    @State private var hover: String?
    @State private var chosen: String?
    @State private var protectedOnly = false

    private func choose(_ key: String) {
        chosen = chosen == key ? nil : key
        protectedOnly = false
    }

    var body: some View {
        let groups = AssetGroup.groups(report.items, theme: theme)
        let active = groups.first { $0.id == chosen }
        let visible = (active?.items ?? report.items.filter { !protectedOnly || $0.protected })
            .sorted { $0.bytes == $1.bytes ? $0.id < $1.id : $0.bytes > $1.bytes }
        if groups.isEmpty {
            ContentUnavailableView("未发现 AI 资产", systemImage: "externaldrive")
        } else {
            VStack(alignment: .leading, spacing: 14) {
                HStack(spacing: 22) {
                    CapacityRing(parts: groups.map(\.slice), value: formatBytes(report.totalBytes),
                                 caption: "共 \(report.items.count) 项", theme: theme,
                                 focus: $hover, selection: chosen, pick: choose)
                        .frame(minWidth: 216, idealWidth: 264, maxWidth: 300, minHeight: 198, maxHeight: 232)
                    VStack(spacing: 2) {
                        ForEach(groups) { group in
                            legend(group)
                        }
                    }.frame(minWidth: 295, maxWidth: .infinity)
                }
                .padding(.vertical, 6).padding(.horizontal, 20)
                .frame(maxHeight: 254)
                .talosCard(theme, padding: 0)
                HStack(spacing: 12) {
                    if let active {
                        Button { chosen = nil } label: {
                            Label("\(active.name) · \(visible.count) 项", systemImage: "xmark.circle.fill")
                        }.buttonStyle(.plain).help("显示全部资产")
                    } else {
                        Button { protectedOnly.toggle() } label: {
                            Label("已保护 " + formatBytes(report.protectedBytes), systemImage: protectedOnly ? "lock.circle.fill" : "lock.fill")
                                .font(.system(size: 13,weight: .medium)).foregroundStyle(theme.success)
                        }.buttonStyle(.plain).help(protectedOnly ? "显示全部" : "只看受保护的资产")
                    }
                    Spacer()
                    Button(action: showCaches) {
                        Label("查看缓存", systemImage: "arrow.right.circle")
                    }.controlSize(.regular).disabled(report.cleanableBytes == 0)
                }.padding(.horizontal, 4)
                ScrollView {
                    LazyVStack(spacing: 0) {
                        ForEach(visible) { asset in
                            let key = asset.protected ? asset.category : "cache"
                            let group = groups.first { $0.id == key }
                            if asset.id != visible.first?.id { Divider().padding(.leading, 56) }
                            OrbitDisclosureRow(asset.name, path: asset.path, bytes: asset.bytes, theme: theme) {
                                OrbitRowBadge(icon: group?.icon ?? "folder", color: group?.color ?? theme.accent)
                            } info: {
                                Image(systemName: asset.protected ? "lock.fill" : "sparkles")
                                    .font(.system(size: 12)).foregroundStyle(asset.protected ? theme.textTertiary : theme.attention)
                                    .accessibilityLabel(asset.protected ? "受保护" : "可清缓存")
                            } detail: {
                                Text(asset.note.replacingOccurrences(of: "空间气泡", with: SidebarPage.clean.title))
                            }
                        }
                    }.padding(6)
                }.talosCard(theme,padding: 0)
            }.foregroundStyle(theme.textPrimary)
        }
    }

    private func legend(_ group: AssetGroup) -> some View {
        Button { choose(group.id) } label: {
            HStack(spacing: 12) {
                Circle().fill(group.color.gradient).frame(width: 11, height: 11)
                Text(group.name).font(.system(size: 14,weight: .medium))
                Spacer(minLength: 4)
                Text(orbitPercent(group.bytes, of: report.totalBytes))
                    .font(.callout).foregroundStyle(theme.textSecondary)
                Text(formatBytes(group.bytes)).fontWeight(.semibold).frame(minWidth: 86,alignment: .trailing)
                Image(systemName: chosen == group.id ? "checkmark" : "chevron.right")
                    .font(.system(size: 11,weight: .semibold)).foregroundStyle(theme.textTertiary).frame(width: 12)
            }
            .monospacedDigit().lineLimit(1)
            .frame(minHeight: 37).padding(.horizontal, 11)
            .background(group.color.opacity(chosen == group.id ? 0.14 : hover == group.id ? 0.08 : 0),
                        in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            .contentShape(Rectangle())
        }.buttonStyle(.plain)
            .onHover { inside in
                if inside { hover = group.id } else if hover == group.id { hover = nil }
            }
            .accessibilityAddTraits(chosen == group.id ? .isSelected : [])
            .help(chosen == group.id ? "显示全部资产" : "查看" + group.name)
    }
}
