import SwiftUI

// MARK: - L0 空间节奏常量（严格遵循 DS7 4px 网格，杜绝 5/7/11 等孤立像素）

enum OrbitSpace {
    static let s4: CGFloat = 4
    static let s8: CGFloat = 8
    static let s12: CGFloat = 12
    static let s16: CGFloat = 16
    static let s20: CGFloat = 20
    static let s24: CGFloat = 24
}

// 同一对象在磁贴、紧凑列表和监测表中的图标尺寸。
enum OrbitArtworkSize {
    static let tile: CGFloat = 40
    static let compact: CGFloat = 32
    static let table: CGFloat = 24
    static let gallery: CGFloat = 56
}

enum OrbitTileLayout {
    static func columns(for width: CGFloat, items: Int, minimum: CGFloat = 212) -> Int {
        let space = OrbitSpace.s12
        let fit = min(items, max(1, Int((width + space) / (minimum + space))))
        if items == 4 && fit == 3 { return 2 }
        return max(1, fit)
    }

    static func grid(width: CGFloat, items: Int, minimum: CGFloat = 212) -> [GridItem] {
        let count = columns(for: width, items: items, minimum: minimum)
        let maxWidth = count == 1 ? max(336, minimum + 80) : max(440, minimum + 80)
        return Array(repeating: GridItem(.flexible(minimum: 0, maximum: maxWidth),
                                         spacing: OrbitSpace.s12, alignment: .topLeading), count: count)
    }
}

extension View {
    func orbitTile(_ theme: TalosTheme, selected: Bool = false) -> some View {
        frame(maxWidth: .infinity, alignment: .topLeading)
            .talosCard(theme, padding: OrbitSpace.s12, border: selected ? theme.borderCurrent.opacity(0.52) : nil,
                       lineWidth: selected ? 1.25 : 1)
            .contentShape(RoundedRectangle(cornerRadius: TalosTheme.radiusSurface, style: .continuous))
    }
}

struct OrbitTileCollection<Item: Identifiable, Tile: View>: View {
    let items: [Item]
    var minimum: CGFloat = 268
    @ViewBuilder let tile: (Item) -> Tile

    var body: some View {
        GeometryReader { proxy in
            let available = proxy.size.width - 2 * OrbitSpace.s24
            let columns = OrbitTileLayout.grid(width: available, items: items.count, minimum: minimum)
            ScrollView {
                LazyVGrid(columns: columns, alignment: .leading, spacing: OrbitSpace.s12) {
                    ForEach(items) { tile($0) }
                }
                .padding(.horizontal, OrbitSpace.s24).padding(.bottom, OrbitSpace.s24)
            }
        }
    }
}

// MARK: - L1 细胞层：语义状态微点细胞（图形 + 颜色双重表达）

struct OrbitSafetyDotCell: View {
    let tier: SafetyTier
    let theme: TalosTheme

    var body: some View {
        if tier == .protectedAsset {
            Image(systemName: "lock.fill")
                .font(.system(size: 10, weight: .semibold))
                .foregroundStyle(theme.textTertiary)
                .frame(width: 12, height: 12)
        } else {
            Circle()
                .fill(tier.color(in: theme))
                .frame(width: 6, height: 6)
                .frame(width: 12, height: 12)
        }
    }
}

// MARK: - L1 细胞层：Mole 式复选 / 锁定细胞

struct OrbitCheckmark: View {
    let checked: Bool
    let theme: TalosTheme
    var body: some View {
        ZStack {
            if checked {
                Circle().fill(theme.selectionFill)
                Image(systemName: "checkmark").font(.system(size: 10, weight: .bold))
                    .foregroundStyle(theme.selectionInk)
            } else {
                Circle().strokeBorder(theme.borderStrong, lineWidth: 1.2)
            }
        }
        .frame(width: 18, height: 18)
        .frame(width: 24, height: 24).contentShape(Rectangle())
        .accessibilityHidden(true)
    }
}

struct OrbitCheckStyle: ToggleStyle {
    @Environment(\.colorScheme) private var scheme
    @Environment(\.isEnabled) private var enabled

    func makeBody(configuration: Configuration) -> some View {
        Button { configuration.isOn.toggle() } label: {
            OrbitCheckmark(checked: configuration.isOn, theme: TalosTheme.load(isDark: scheme == .dark))
        }
        .buttonStyle(.plain).opacity(enabled ? 1 : 0.5)
        .accessibilityRepresentation {
            Toggle(isOn: configuration.$isOn) { configuration.label }.toggleStyle(.checkbox)
        }
    }
}

extension ToggleStyle where Self == OrbitCheckStyle {
    static var orbitCheck: OrbitCheckStyle { OrbitCheckStyle() }
}

struct OrbitSelectionCell: View {
    let canSelect: Bool
    let checked: Bool
    let theme: TalosTheme
    let action: () -> Void

    var body: some View {
        if canSelect {
            Button(action: action) {
                OrbitCheckmark(checked: checked, theme: theme)
                    .scaleEffect(checked ? 1.0 : 0.96)
                    .animation(.snappy(duration: 0.16), value: checked)
            }
            .buttonStyle(.plain)
            .accessibilityLabel(checked ? "已选择" : "未选择")
            .accessibilityAddTraits(checked ? .isSelected : [])
        } else {
            Image(systemName: "lock.fill")
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(theme.textTertiary)
                .frame(width: 24, height: 24)
        }
    }
}

// MARK: - L1 细胞层：丝滑滚动等宽数字细胞

struct OrbitNumericBytesCell: View {
    let bytes: UInt64
    let font: Font
    let color: Color

    var body: some View {
        Text(bytes > 0 ? formatBytes(bytes) : "0 B")
            .font(font)
            .foregroundStyle(color)
            .monospacedDigit()
            .contentTransition(.numericText())
            .animation(.snappy(duration: 0.22), value: bytes)
    }
}

// 已选容量和核对入口并列，列表始终占用独立的滚动区域。
struct OrbitCleanupSummary<Metrics: View>: View {
    let theme: TalosTheme
    let count: Int
    let bytes: UInt64
    let restoringAllowed: Bool
    let disabled: Bool
    let busy: Bool
    let changePreset: () -> Void
    let review: () -> Void
    @ViewBuilder let metrics: () -> Metrics

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: OrbitSpace.s16) {
                primary.frame(minWidth: 340, maxWidth: 500)
                metrics().frame(minWidth: 256, maxWidth: .infinity)
            }
            VStack(spacing: OrbitSpace.s8) { primary; metrics() }
        }
    }

    private var primary: some View {
        HStack(spacing: OrbitSpace.s12) {
            VStack(alignment: .leading, spacing: OrbitSpace.s4) {
                Text("已选 \(count) 项").font(.callout).foregroundStyle(theme.textSecondary)
                OrbitNumericBytesCell(bytes: bytes, font: .system(size: 28, weight: .bold, design: .rounded),
                                      color: theme.textPrimary)
                    .lineLimit(1).minimumScaleFactor(0.8)
            }
            .accessibilityElement(children: .combine)
            .layoutPriority(1)
            Spacer(minLength: 0)
            Button(count > 0 ? "清空选择" : "选择默认项", action: changePreset)
                .buttonStyle(.plain).font(.callout).foregroundStyle(theme.textSecondary)
                .disabled(disabled || (count == 0 && !restoringAllowed))
                .fixedSize()
            Button(action: review) {
                if busy { ProgressView().controlSize(.small).accessibilityLabel("清理中") }
                else { Text("核对清理").fixedSize() }
            }
            .buttonStyle(OrbitPrimaryButton(theme: theme))
            .disabled(count == 0 || disabled || busy)
            .help("核对全部 \(count) 项，确认后移入废纸篓")
        }
        .padding(.horizontal, OrbitSpace.s16).padding(.vertical, OrbitSpace.s12)
        .talosCard(theme, padding: 0)
    }
}

/// 两类存储页的应用、容量与影响按相同位置排列。详情和选择是独立操作。
struct OrbitStorageTile<Artwork: View>: View {
    let name: String
    let bytes: UInt64
    let caption: String
    let captionColor: Color
    let checked: Bool
    let selectable: Bool
    let readOnly: Bool
    let theme: TalosTheme
    let inspect: () -> Void
    let toggle: () -> Void
    @ViewBuilder let artwork: () -> Artwork

    var body: some View {
        Button(action: inspect) {
            VStack(alignment: .leading, spacing: OrbitSpace.s8) {
                HStack(spacing: OrbitSpace.s8) {
                    artwork()
                    Text(name).font(.system(size: TalosTheme.typeBodySm, weight: .medium))
                        .foregroundStyle(theme.textPrimary)
                        .lineLimit(2).truncationMode(.middle).multilineTextAlignment(.leading)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .frame(height: 36)
                .padding(.trailing, 28)
                HStack(spacing: OrbitSpace.s4) {
                    Text(formatBytes(bytes))
                        .font(.system(size: TalosTheme.typeTitleSm, weight: .semibold, design: .rounded))
                        .monospacedDigit().foregroundStyle(theme.textPrimary).minimumScaleFactor(0.87)
                    Spacer(minLength: 0)
                    Text(caption).font(.system(size: TalosTheme.typeLabelSm)).foregroundStyle(captionColor)
                        .minimumScaleFactor(0.9)
                }
                .lineLimit(1).frame(minHeight: 20)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help("\(name) · \(formatBytes(bytes)) · \(caption)")
        .accessibilityLabel("\(name)，\(formatBytes(bytes))，\(caption)")
        .accessibilityHint("查看详情")
        .overlay(alignment: .topTrailing) {
            OrbitSelectionCell(canSelect: selectable, checked: checked, theme: theme, action: toggle)
                .disabled(readOnly).frame(height: 36)
                .accessibilityLabel(selectable ? "选择 \(name)" : "\(name) 受保护")
        }
        .orbitTile(theme, selected: checked)
    }
}
