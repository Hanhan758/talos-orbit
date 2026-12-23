import AppKit
import SwiftUI

enum AiViewMode: String, CaseIterable, Identifiable {
    case bento = "磁贴"
    case orbit = "星轨"
    var id: String { rawValue }
}

struct AiBentoTopDashboard: View {
    @ObservedObject var store: AiEcosystemStore
    let summary: AiEcosystemSummary
    let theme: TalosTheme
    let blocked: Bool
    let cleaning: Bool
    let review: () -> Void

    var body: some View {
        let selected = store.selectedCleanableItems
        let safe = store.allProfiles.filter { $0.safeCacheBytes > 0 }.count
        OrbitCleanupSummary(theme: theme, count: selected.count, bytes: selected.reduce(0) { $0 + $1.bytes },
                            restoringAllowed: safe > 0, disabled: blocked, busy: cleaning,
                            changePreset: { selected.isEmpty ? store.selectSafePreset() : store.clearSelection() },
                            review: review) {
            HStack(spacing: OrbitSpace.s8) {
                metric(.safeCache, name: "安全缓存", value: "\(safe) 款", symbol: "checkmark.shield",
                       note: "筛选有安全缓存的应用，共 \(formatBytes(summary.safeCacheBytes))")
                metric(.protectedAsset, name: "受保护", value: formatBytes(summary.protectedBytes), symbol: "lock",
                       note: "筛选包含受保护记忆或模型的应用")
            }
        }
    }

    private func metric(_ tier: SafetyTier, name: String, value: String, symbol: String, note: String) -> some View {
        let selected = store.selectedTier == tier
        return Button { store.toggleTier(tier) } label: {
            VStack(alignment: .leading, spacing: OrbitSpace.s8) {
                Label(name, systemImage: symbol).font(.callout).foregroundStyle(selected ? theme.selectionInk : theme.textSecondary)
                Text(value).font(.system(size: TalosTheme.typeTitleMd, weight: .semibold, design: .rounded))
                    .monospacedDigit().lineLimit(1).minimumScaleFactor(0.8)
                    .foregroundStyle(selected ? theme.selectionInk : theme.textPrimary)
            }
            .padding(OrbitSpace.s12).frame(maxWidth: .infinity, alignment: .leading)
            .background(selected ? theme.selectionFill : theme.well.opacity(0.65),
                        in: RoundedRectangle(cornerRadius: TalosTheme.radiusControl))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain).help(note)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

struct AiBentoGridView: View {
    @ObservedObject var store: AiEcosystemStore
    let isDark: Bool
    let width: CGFloat
    let theme: TalosTheme
    var readOnly = false
    let onInspect: (AiAppProfile) -> Void

    private var columns: [GridItem] {
        OrbitTileLayout.grid(width: width - 2 * OrbitSpace.s20, items: max(store.filteredProfiles.count, 6), minimum: 204)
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
                .padding(.bottom, OrbitSpace.s16)
            }
        }
    }

    private func bentoTile(_ profile: AiAppProfile) -> some View {
        let hasCleanable = profile.cleanableBytes > 0
        let checked = store.isAppSelected(profile)
        let partial = checked && !store.isAppFullySelected(profile)
        let hint = partial ? "部分已选" : hasCleanable ? "可清 \(formatBytes(profile.cleanableBytes))" : profile.category.title
        return OrbitStorageTile(name: profile.displayName, bytes: profile.totalBytes, caption: hint,
                                captionColor: hasCleanable ? theme.success : theme.textSecondary,
                                checked: checked, selectable: hasCleanable, readOnly: readOnly, theme: theme,
                                inspect: { onInspect(profile) }, toggle: { store.toggleAppSelection(profile) }) {
            AiAppIconView(profile: profile, dark: isDark, size: 36)
        }
    }
}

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
            let cy = geo.size.height / 2
            let baseR = max(0, min(geo.size.width, geo.size.height) / 2 - 36)
            let innerR = max(baseR * 0.56, 86)
            let outerR = max(baseR, 152)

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
                Button { store.showRawPaths.toggle() } label: {
                    Label("路径", systemImage: "folder")
                        .font(.callout).padding(.horizontal, OrbitSpace.s8).padding(.vertical, OrbitSpace.s4)
                        .foregroundStyle(store.showRawPaths ? theme.selectionInk : theme.textPrimary)
                        .background(store.showRawPaths ? theme.selectionFill : theme.well, in: Capsule())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(store.showRawPaths ? .isSelected : [])
                .help(store.showRawPaths ? "隐藏完整路径" : "查看完整路径")
                Button("完成", action: onClose)
                    .buttonStyle(OrbitPrimaryButton(theme: theme))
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
                    .fixedSize(horizontal: false, vertical: true)
                if store.showRawPaths {
                    Text(displayPath(item.path))
                        .font(.caption.monospaced())
                        .foregroundStyle(theme.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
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
