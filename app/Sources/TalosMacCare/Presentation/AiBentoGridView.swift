import AppKit
import SwiftUI

enum AiViewMode: String, CaseIterable, Identifiable {
    case bento = "磁贴"
    case orbit = "星轨"
    var id: String { rawValue }
}

// MARK: - L2 组织：顶部 3 砖 Bento 仪表盘（消灭空旷大长条）

struct AiBentoTopDashboard: View {
    @ObservedObject var store: AiEcosystemStore
    let summary: AiEcosystemSummary
    let compact: Bool
    let theme: TalosTheme

    var body: some View {
        let selectedBytes = store.selectedCleanableBytes
        let selectedCount = store.selectedItemCount
        let cleanRatio = summary.totalBytes > 0
            ? min(max(Double(summary.cleanableBytes) / Double(summary.totalBytes), 0.04), 1.0)
            : 0.0
        let cleanableApps = store.allProfiles.filter { $0.cleanableBytes > 0 }.count

        HStack(spacing: OrbitSpace.s12) {
            // 左砖：已选可清理 + 双色比例条
            VStack(alignment: .leading, spacing: OrbitSpace.s8) {
                HStack(spacing: OrbitSpace.s4) {
                    OrbitSafetyDotCell(tier: .safeCache, theme: theme)
                    Text(selectedCount > 0 ? "已选清理 · \(selectedCount) 项" : "未勾选清理项")
                        .font(.caption.weight(.medium))
                        .foregroundStyle(theme.textSecondary)
                        .lineLimit(1)
                    Spacer(minLength: 4)
                    if selectedCount > 0 {
                        Button("取消") { store.clearSelection() }
                            .buttonStyle(.borderless)
                            .font(.caption)
                            .foregroundStyle(theme.textTertiary)
                    } else if summary.safeCacheBytes > 0 {
                        Button("全选") { store.selectSafePreset() }
                            .buttonStyle(.borderless)
                            .font(.caption.weight(.medium))
                            .foregroundStyle(theme.primaryBg)
                    }
                }
                OrbitNumericBytesCell(
                    bytes: selectedBytes,
                    font: .system(size: compact ? 20 : 24, weight: .bold, design: .rounded),
                    color: theme.primaryBg
                )
                GeometryReader { geo in
                    ZStack(alignment: .leading) {
                        Capsule().fill(theme.well)
                        Capsule()
                            .fill(theme.success)
                            .frame(width: max(geo.size.width * cleanRatio, summary.cleanableBytes > 0 ? 8 : 0))
                    }
                }
                .frame(height: 5)
            }
            .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
            .talosCard(theme, padding: compact ? OrbitSpace.s12 : OrbitSpace.s16)

            // 中砖：已锁定资产（点击可筛选）
            Button { store.toggleTier(.protectedAsset) } label: {
                VStack(alignment: .leading, spacing: OrbitSpace.s4) {
                    HStack(spacing: OrbitSpace.s4) {
                        OrbitSafetyDotCell(tier: .protectedAsset, theme: theme)
                        Text("已锁定")
                            .font(.caption.weight(.medium))
                            .foregroundStyle(theme.textSecondary)
                        Spacer(minLength: 0)
                        if store.selectedTier == .protectedAsset {
                            Image(systemName: "checkmark").font(.caption2.bold()).foregroundStyle(theme.primaryBg)
                        }
                    }
                    Text(formatBytes(summary.protectedBytes))
                        .font(.system(size: compact ? 18 : 22, weight: .bold, design: .rounded))
                        .foregroundStyle(theme.textPrimary)
                        .monospacedDigit()
                        .lineLimit(1)
                        .minimumScaleFactor(0.8)
                    Text("记忆与模型受保护")
                        .font(.caption2)
                        .foregroundStyle(theme.textTertiary)
                        .lineLimit(1)
                }
                .frame(minWidth: 0, maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
                .talosCard(theme, padding: compact ? OrbitSpace.s12 : OrbitSpace.s16)
                .overlay(
                    RoundedRectangle(cornerRadius: TalosTheme.radiusSurface, style: .continuous)
                        .stroke(store.selectedTier == .protectedAsset ? theme.primaryBg.opacity(0.6) : Color.clear, lineWidth: 1.5)
                )
            }
            .buttonStyle(.plain)

            // 右砖：已识别 AI 生态数
            Button { store.toggleTier(.safeCache) } label: {
                VStack(alignment: .leading, spacing: OrbitSpace.s4) {
                    HStack(spacing: OrbitSpace.s4) {
                        Image(systemName: "sparkles.rectangle.stack")
                            .font(.system(size: 10, weight: .semibold))
                            .foregroundStyle(theme.textSecondary)
                        Text("AI 生态")
                            .font(.caption.weight(.medium))
                            .foregroundStyle(theme.textSecondary)
                        Spacer(minLength: 0)
                        if store.selectedTier == .safeCache {
                            Image(systemName: "checkmark").font(.caption2.bold()).foregroundStyle(theme.primaryBg)
                        }
                    }
                    Text("\(summary.appCount) 款")
                        .font(.system(size: compact ? 18 : 22, weight: .bold, design: .rounded))
                        .foregroundStyle(theme.textPrimary)
                        .monospacedDigit()
                    Text("\(cleanableApps) 款可减负")
                        .font(.caption2)
                        .foregroundStyle(cleanableApps > 0 ? theme.success : theme.textTertiary)
                        .lineLimit(1)
                }
                .frame(minWidth: 0, maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
                .talosCard(theme, padding: compact ? OrbitSpace.s12 : OrbitSpace.s16)
                .overlay(
                    RoundedRectangle(cornerRadius: TalosTheme.radiusSurface, style: .continuous)
                        .stroke(store.selectedTier == .safeCache ? theme.success.opacity(0.65) : Color.clear, lineWidth: 1.5)
                )
            }
            .buttonStyle(.plain)
        }
        .fixedSize(horizontal: false, vertical: true)
    }
}

// MARK: - L2 组织：全宽 Bento 磁贴网格（点击磁贴按需展开详情）

struct AiBentoGridView: View {
    @ObservedObject var store: AiEcosystemStore
    let isDark: Bool
    let width: CGFloat
    let theme: TalosTheme
    let onInspect: (AiAppProfile) -> Void

    private var columns: [GridItem] {
        let count = width >= 880 ? 4 : (width >= 600 ? 3 : 2)
        return Array(repeating: GridItem(.flexible(), spacing: OrbitSpace.s12), count: count)
    }

    var body: some View {
        let profiles = store.filteredProfiles
        if profiles.isEmpty {
            ContentUnavailableView("无匹配 AI 应用", systemImage: "line.3.horizontal.decrease.circle")
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            ScrollView {
                LazyVGrid(columns: columns, spacing: OrbitSpace.s12) {
                    ForEach(profiles) { profile in
                        bentoTile(profile)
                    }
                }
                .padding(.horizontal, width < 720 ? OrbitSpace.s12 : OrbitSpace.s20)
                .padding(.top, OrbitSpace.s12)
                .padding(.bottom, 108)
            }
        }
    }

    private func bentoTile(_ profile: AiAppProfile) -> some View {
        let hasCleanable = profile.cleanableBytes > 0
        let checked = store.isAppSelected(profile)
        let ratio = profile.totalBytes > 0
            ? Double(profile.cleanableBytes) / Double(profile.totalBytes)
            : 0

        return VStack(alignment: .leading, spacing: OrbitSpace.s8) {
            HStack(alignment: .top) {
                AiAppIconView(profile: profile, dark: isDark, size: 34)
                Spacer(minLength: 4)
                OrbitSelectionCell(canSelect: hasCleanable, checked: checked, theme: theme) {
                    store.toggleAppSelection(profile)
                }
            }

            VStack(alignment: .leading, spacing: 2) {
                Text(profile.displayName)
                    .font(.system(size: TalosTheme.typeBodySm, weight: .semibold))
                    .foregroundStyle(theme.textPrimary)
                    .lineLimit(1)
                    .truncationMode(.tail)
                Text(formatBytes(profile.totalBytes))
                    .font(.system(size: TalosTheme.typeTitleSm, weight: .bold, design: .rounded))
                    .foregroundStyle(theme.textPrimary)
                    .monospacedDigit()
                    .lineLimit(1)
            }

            VStack(alignment: .leading, spacing: OrbitSpace.s4) {
                GeometryReader { geo in
                    ZStack(alignment: .leading) {
                        Capsule().fill(theme.well)
                        if hasCleanable {
                            Capsule()
                                .fill(theme.success)
                                .frame(width: max(geo.size.width * ratio, 6))
                        }
                    }
                }
                .frame(height: 4)

                HStack {
                    Text(hasCleanable ? "可清 \(formatBytes(profile.cleanableBytes))" : profile.category.title)
                        .font(.caption2.monospacedDigit())
                        .foregroundStyle(hasCleanable ? theme.success : theme.textTertiary)
                        .lineLimit(1)
                    Spacer(minLength: 4)
                    Image(systemName: "chevron.right")
                        .font(.system(size: 9, weight: .semibold))
                        .foregroundStyle(theme.textTertiary)
                }
            }
        }
        .padding(OrbitSpace.s12)
        .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: TalosTheme.radiusControl + 2, style: .continuous)
                .fill(checked ? theme.subtle.opacity(0.65) : theme.raised)
        )
        .overlay(
            RoundedRectangle(cornerRadius: TalosTheme.radiusControl + 2, style: .continuous)
                .stroke(checked ? theme.primaryBg.opacity(0.55) : theme.borderSubtle, lineWidth: checked ? 1.2 : 1)
        )
        .contentShape(RoundedRectangle(cornerRadius: TalosTheme.radiusControl + 2, style: .continuous))
        .onTapGesture { onInspect(profile) }
    }
}

// MARK: - L2 组织：Orbit 星轨引力视图（内轨=可清缓存，外轨=锁定记忆）

struct AiOrbitRadialView: View {
    @ObservedObject var store: AiEcosystemStore
    let isDark: Bool
    let theme: TalosTheme
    let onInspect: (AiAppProfile) -> Void

    var body: some View {
        let profiles = store.filteredProfiles
        let inner = Array(profiles.filter { $0.cleanableBytes > 0 }.prefix(6))
        let outer = Array(profiles.filter { $0.cleanableBytes == 0 }.prefix(8))

        GeometryReader { geo in
            let cx = geo.size.width / 2
            let cy = max((geo.size.height - 64) / 2, 160)
            let baseR = min(geo.size.width, geo.size.height - 64) * 0.44
            let innerR = max(baseR * 0.56, 86)
            let outerR = max(baseR * 0.94, 152)

            ZStack {
                Circle()
                    .stroke(theme.success.opacity(0.35), style: StrokeStyle(lineWidth: 1, dash: [4, 4]))
                    .frame(width: innerR * 2, height: innerR * 2)
                    .position(x: cx, y: cy)
                Circle()
                    .stroke(theme.borderDefault.opacity(0.6), style: StrokeStyle(lineWidth: 1, dash: [4, 5]))
                    .frame(width: outerR * 2, height: outerR * 2)
                    .position(x: cx, y: cy)

                VStack(spacing: 2) {
                    Text("AI 星轨")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(theme.textSecondary)
                    Text("内轨可清 · 外轨锁定")
                        .font(.caption2)
                        .foregroundStyle(theme.textTertiary)
                }
                .position(x: cx, y: cy)

                ForEach(Array(inner.enumerated()), id: \.element.id) { idx, profile in
                    let angle = (2 * Double.pi / Double(max(inner.count, 1))) * Double(idx) - Double.pi / 2
                    let px = cx + CGFloat(cos(angle)) * innerR
                    let py = cy + CGFloat(sin(angle)) * innerR
                    orbitNode(profile, cleanable: true)
                        .position(x: px, y: py)
                }

                ForEach(Array(outer.enumerated()), id: \.element.id) { idx, profile in
                    let angle = (2 * Double.pi / Double(max(outer.count, 1))) * Double(idx) - Double.pi / 3
                    let px = cx + CGFloat(cos(angle)) * outerR
                    let py = cy + CGFloat(sin(angle)) * outerR
                    orbitNode(profile, cleanable: false)
                        .position(x: px, y: py)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    private func orbitNode(_ profile: AiAppProfile, cleanable: Bool) -> some View {
        let checked = store.isAppSelected(profile)
        return Button { onInspect(profile) } label: {
            VStack(spacing: 3) {
                AiAppIconView(profile: profile, dark: isDark, size: cleanable ? 28 : 24)
                Text(profile.displayName)
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(theme.textPrimary)
                    .lineLimit(1)
                    .frame(maxWidth: 74)
                Text(formatBytes(cleanable ? profile.cleanableBytes : profile.totalBytes))
                    .font(.system(size: 10, weight: .medium))
                    .foregroundStyle(cleanable ? theme.success : theme.textTertiary)
                    .monospacedDigit()
            }
            .padding(.horizontal, OrbitSpace.s8)
            .padding(.vertical, OrbitSpace.s8)
            .background(
                RoundedRectangle(cornerRadius: TalosTheme.radiusControl, style: .continuous)
                    .fill(theme.raised)
            )
            .overlay(
                RoundedRectangle(cornerRadius: TalosTheme.radiusControl, style: .continuous)
                    .stroke(
                        cleanable ? (checked ? theme.primaryBg : theme.success.opacity(0.6)) : theme.borderSubtle,
                        lineWidth: checked ? 1.5 : 1
                    )
            )
            .shadow(color: Color.black.opacity(isDark ? 0.25 : 0.06), radius: 8, y: 3)
        }
        .buttonStyle(.plain)
    }
}

// MARK: - 点击磁贴/星轨按需展开的精简详情面板

struct AiAppDetailSheet: View {
    @ObservedObject var store: AiEcosystemStore
    let profile: AiAppProfile
    let isDark: Bool
    let theme: TalosTheme
    let onClose: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: OrbitSpace.s16) {
            HStack(spacing: OrbitSpace.s12) {
                AiAppIconView(profile: profile, dark: isDark, size: 40)
                VStack(alignment: .leading, spacing: 2) {
                    Text(profile.displayName).font(.title3.weight(.semibold))
                    Text("\(profile.vendor) · \(profile.category.title) · \(formatBytes(profile.totalBytes))")
                        .font(.callout)
                        .foregroundStyle(theme.textSecondary)
                        .monospacedDigit()
                }
                Spacer()
                Toggle("路径", isOn: $store.showRawPaths)
                    .toggleStyle(.checkbox)
                    .font(.caption)
                    .foregroundStyle(theme.textSecondary)
                Button("完成", action: onClose)
                    .buttonStyle(.borderedProminent)
                    .controlSize(.small)
            }

            ScrollView {
                VStack(alignment: .leading, spacing: OrbitSpace.s12) {
                    ForEach(SafetyTier.allCases) { tier in
                        let items = profile.items.filter { $0.tier == tier }
                        if !items.isEmpty {
                            VStack(alignment: .leading, spacing: OrbitSpace.s8) {
                                HStack(spacing: OrbitSpace.s4) {
                                    OrbitSafetyDotCell(tier: tier, theme: theme)
                                    Text(tier.title).font(.subheadline.weight(.semibold))
                                    Text(formatBytes(items.reduce(0) { $0 + $1.bytes }))
                                        .font(.caption.monospacedDigit())
                                        .foregroundStyle(theme.textSecondary)
                                }
                                VStack(spacing: 0) {
                                    ForEach(items) { item in
                                        if item.id != items.first?.id { Divider().padding(.leading, 36) }
                                        itemRow(item)
                                    }
                                }
                                .talosCard(theme, padding: OrbitSpace.s4)
                            }
                        }
                    }
                }
            }
            .frame(minHeight: 160, maxHeight: 360)
        }
        .padding(OrbitSpace.s20)
        .frame(width: 520)
        .background(theme.canvas)
    }

    private func itemRow(_ item: AiStorageItem) -> some View {
        let canClean = item.tier.canSelectForClean && !item.protected
        let checked = store.selectedRuleIds.contains(item.ruleId)
        return HStack(alignment: .top, spacing: OrbitSpace.s8) {
            OrbitSelectionCell(canSelect: canClean, checked: checked, theme: theme) {
                store.toggleItemSelection(item)
            }
            VStack(alignment: .leading, spacing: 2) {
                Text(item.title).font(.system(size: TalosTheme.typeBodySm, weight: .medium))
                Text(item.plainHint)
                    .font(.caption)
                    .foregroundStyle(theme.textSecondary)
                    .lineLimit(2)
                if store.showRawPaths {
                    Text(displayPath(item.path))
                        .font(.caption2.monospaced())
                        .foregroundStyle(theme.textTertiary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .textSelection(.enabled)
                }
            }
            .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
            Text(formatBytes(item.bytes))
                .font(.caption.weight(.semibold))
                .monospacedDigit()
            Button {
                NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: item.path)])
            } label: {
                Image(systemName: "folder").font(.caption).foregroundStyle(theme.textSecondary)
            }
            .buttonStyle(.plain)
            .help("在访达中显示")
        }
        .padding(OrbitSpace.s8)
    }
}
