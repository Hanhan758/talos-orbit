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

struct OrbitSelectionCell: View {
    let canSelect: Bool
    let checked: Bool
    let theme: TalosTheme
    let action: () -> Void

    var body: some View {
        if canSelect {
            Button(action: action) {
                Image(systemName: checked ? "checkmark.circle.fill" : "circle")
                    .font(.system(size: 16, weight: .medium))
                    .foregroundStyle(checked ? theme.primaryBg : theme.textTertiary)
                    .frame(width: 24, height: 24)
                    .contentShape(Rectangle())
                    .scaleEffect(checked ? 1.0 : 0.96)
                    .animation(.snappy(duration: 0.16), value: checked)
            }
            .buttonStyle(.plain)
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

// MARK: - L1 细胞层：实体悬浮圆形主钮（融合悬停浮起、按压回弹与 TalosBall 工作态）

struct OrbitFloatingOrbButton: View {
    let title: String
    let bytes: UInt64
    let count: Int
    let isDark: Bool
    let isExecuting: Bool
    let disabled: Bool
    let theme: TalosTheme
    let action: () -> Void

    @State private var hovered = false

    private struct OrbPressStyle: ButtonStyle {
        let hovered: Bool
        let disabled: Bool

        func makeBody(configuration: Configuration) -> some View {
            let scale: CGFloat = disabled ? 1.0 : (configuration.isPressed ? 0.94 : (hovered ? 1.04 : 1.0))
            return configuration.label
                .scaleEffect(scale)
                .animation(.spring(response: 0.22, dampingFraction: 0.68), value: scale)
        }
    }

    var body: some View {
        Button(action: action) {
            ZStack {
                Circle()
                    .fill(
                        disabled
                            ? theme.disabledBg
                            : (hovered ? theme.primaryHover : theme.primaryBg)
                    )
                    .frame(width: 76, height: 76)
                    .overlay(
                        Circle()
                            .stroke(theme.canvas, lineWidth: 3)
                    )
                    .shadow(
                        color: disabled ? .clear : theme.primaryBg.opacity(hovered ? 0.42 : 0.28),
                        radius: hovered ? 18 : 12,
                        y: hovered ? 8 : 6
                    )

                if isExecuting {
                    TalosBallWebView(isDark: isDark, emotion: "40", active: true)
                        .frame(width: 64, height: 64)
                        .clipShape(Circle())
                        .allowsHitTesting(false)
                } else {
                    VStack(spacing: 2) {
                        Text(title)
                            .font(.system(size: TalosTheme.typeLabelLg, weight: .semibold))
                            .foregroundStyle(disabled ? theme.disabled : theme.primaryText)
                        OrbitNumericBytesCell(
                            bytes: count > 0 ? bytes : 0,
                            font: .system(size: 11, weight: .medium),
                            color: disabled ? theme.disabled : theme.primaryText.opacity(0.9)
                        )
                        .lineLimit(1)
                        .minimumScaleFactor(0.75)
                    }
                    .padding(.horizontal, OrbitSpace.s8)
                }
            }
            .contentShape(Circle())
        }
        .buttonStyle(OrbPressStyle(hovered: hovered, disabled: disabled))
        .onHover { hovered = $0 }
        .disabled(disabled)
    }
}
