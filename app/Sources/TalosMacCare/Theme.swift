import SwiftUI

/// Orbit「星环管家」外观。打包时读取应用资源，开发时也可从 app 目录直接运行。
struct TalosTheme {
    let isDark: Bool
    private let tokens: [String: Color]

    private struct Palette: Decodable {
        let light, dark: [String: String]
        let viz: [String: [String: String]]
    }

    private static let palette: Palette? = {
        let url: URL
        if let bundled = Bundle.main.url(forResource: "theme", withExtension: "json") {
            url = bundled
        } else {
            guard Bundle.main.bundleURL.pathExtension != "app" else { return nil }
            url = URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
                .appendingPathComponent("Resources/theme.json")
        }
        guard let data = try? Data(contentsOf: url) else { return nil }
        return try? JSONDecoder().decode(Palette.self, from: data)
    }()

    static let dark = TalosTheme(isDark: true)
    static let light = TalosTheme(isDark: false)

    static func load(isDark: Bool) -> TalosTheme { isDark ? dark : light }

    private init(isDark: Bool) {
        self.isDark = isDark
        // 只在首次使用该主题时解析一遍，避免每帧重复转换颜色字符串。
        var values = (isDark ? Self.palette?.dark : Self.palette?.light) ?? [:]
        for (key, value) in Self.palette?.viz[isDark ? "dark" : "light"] ?? [:] {
            values["viz-\(key)"] = value
        }
        tokens = values.compactMapValues(Color.init(talosCSS:))
    }

    func color(_ key: String, fallback: Color) -> Color { tokens[key] ?? fallback }
    var loadedTokenCount: Int { tokens.count }

    var canvas: Color { color("surface-canvas", fallback: Color(nsColor: .windowBackgroundColor)) }
    var sidebar: Color { color("surface-sidebar", fallback: canvas) }
    var heroGlow: Color { color("surface-hero-glow", fallback: .clear) }
    var raised: Color { color("surface-raised", fallback: Color(nsColor: .controlBackgroundColor)) }
    var well: Color { color("surface-well", fallback: Color(nsColor: .underPageBackgroundColor)) }
    var sunken: Color { well }
    var subtle: Color { color("surface-subtle", fallback: Color(nsColor: .unemphasizedSelectedContentBackgroundColor)) }
    var attentionSurface: Color { color("surface-attention", fallback: raised) }
    var hover: Color { color("action-ghost-bg-hover", fallback: subtle) }

    var borderSubtle: Color { color("border-subtle", fallback: Color(nsColor: .separatorColor)) }
    var borderDefault: Color { color("border-default", fallback: Color(nsColor: .separatorColor)) }
    var borderStrong: Color { color("border-strong", fallback: .secondary) }
    // 选择与主操作共用黑白反差。数据系列、产品图标和风险信号保留各自的颜色。
    var selectionFill: Color { isDark ? .white : .black }
    var selectionInk: Color { isDark ? .black : .white }
    var selectionWash: Color { selectionFill.opacity(isDark ? 0.13 : 0.07) }
    var borderCurrent: Color { selectionFill }

    var textPrimary: Color { color("text-primary", fallback: .primary) }
    var textSecondary: Color { color("text-secondary", fallback: .secondary) }
    var textTertiary: Color { color("text-tertiary", fallback: .secondary) }

    var accent: Color { selectionFill }
    var accentText: Color { selectionInk }
    var currentHover: Color { selectionWash }
    var attention: Color { color("action-attention-bg", fallback: .primary) }
    var primaryBg: Color { selectionFill }
    var primaryText: Color { selectionInk }
    var primaryHover: Color { Color(white: isDark ? 0.86 : 0.16) }
    var disabled: Color { color("action-disabled-text", fallback: Color(nsColor: .disabledControlTextColor)) }
    var disabledBg: Color { color("action-disabled-bg", fallback: sunken) }
    var success: Color { color("feedback-success-text", fallback: .primary) }
    var successSurface: Color { color("feedback-success-surface", fallback: raised) }
    var danger: Color { color("action-danger-bg", fallback: accent) }
    var dangerSurface: Color { color("state-failed-surface", fallback: raised) }
    var dangerText: Color { color("action-danger-text", fallback: accentText) }

    /// 图表槽位依次为紫、薄荷绿、蓝、桃橙、粉。
    func viz(_ slot: Int) -> Color {
        color("viz-cat-\(slot)", fallback: tokens["viz-cat-1"] ?? .accentColor)
    }

    /// 同一类别跨进程、筛选与排序保持同色，避免使用 Swift 每次启动随机化的 hashValue。
    func seriesColor(_ stableKey: String) -> Color {
        let hash = stableKey.utf8.reduce(UInt64(14_695_981_039_346_656_037)) {
            ($0 ^ UInt64($1)) &* 1_099_511_628_211
        }
        return viz(Int(hash % 5) + 1)
    }

    // MARK: - Orbit 字号、控件、圆角与图标尺寸
    static let typeHeadlineMd: CGFloat = 24
    static let typeTitleLg: CGFloat = 20
    static let typeTitleMd: CGFloat = 18
    static let typeTitleSm: CGFloat = 16
    static let typeBodyMd: CGFloat = 14
    static let typeBodySm: CGFloat = 13
    static let typeLabelLg: CGFloat = 14
    static let typeLabelMd: CGFloat = 13
    static let typeLabelSm: CGFloat = 12

    static let controlMd: CGFloat = 36
    static let controlSm: CGFloat = 32
    static let radiusSurface: CGFloat = 16
    static let radiusControl: CGFloat = 12
    static let radiusDialog: CGFloat = 20
    static let iconDefault: CGFloat = 20
    static let iconCompact: CGFloat = 16
}

extension Color {
    init(hex: UInt32, alpha: Double = 1.0) {
        let r = Double((hex >> 16) & 0xFF) / 255.0
        let g = Double((hex >> 8) & 0xFF) / 255.0
        let b = Double(hex & 0xFF) / 255.0
        self.init(.sRGB, red: r, green: g, blue: b, opacity: alpha)
    }

    init?(talosCSS raw: String) {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.hasPrefix("#") {
            let hexStr = String(trimmed.dropFirst())
            guard [6, 8].contains(hexStr.count), let v = UInt32(hexStr, radix: 16) else { return nil }
            if hexStr.count == 8 {
                self.init(hex: v >> 8, alpha: Double(v & 0xFF) / 255)
            } else {
                self.init(hex: v)
            }
            return
        }
        if trimmed.hasPrefix("rgba(") && trimmed.hasSuffix(")") {
            let body = trimmed.dropFirst(5).dropLast(1)
            let parts = body.split(separator: ",").compactMap { Double($0.trimmingCharacters(in: .whitespaces)) }
            guard parts.count == 4 else { return nil }
            self.init(.sRGB, red: parts[0] / 255.0, green: parts[1] / 255.0, blue: parts[2] / 255.0, opacity: parts[3])
            return
        }
        return nil
    }
}

/// 统一的字节数格式化工具
func formatBytes(_ bytes: UInt64) -> String {
    guard bytes > 0 else { return "0 B" }
    let formatter = ByteCountFormatter()
    formatter.allowedUnits = [.useBytes, .useKB, .useMB, .useGB, .useTB]
    formatter.countStyle = .file
    return formatter.string(fromByteCount: Int64(min(bytes, UInt64(Int64.max))))
}

func formatRate(_ bytesPerSec: UInt64) -> String {
    "\(formatBytes(bytesPerSec))/s"
}

extension View {
    /// 数据卡只使用标准材质，避免在应用网格和长列表里逐项创建 Liquid Glass。
    func talosCard(_ t: TalosTheme, padding: CGFloat = 16, radius: CGFloat = TalosTheme.radiusSurface, border: Color? = nil, lineWidth: CGFloat = 1) -> some View {
        self.padding(padding)
            .modifier(OrbitPanel(theme: t, radius: radius, border: border, lineWidth: lineWidth))
    }

    /// 悬浮导航和工具栏在布局完成后调用，由容器自己决定内边距。
    func orbitGlass(_ theme: TalosTheme, radius: CGFloat) -> some View {
        modifier(OrbitPanel(theme: theme, radius: radius, floating: true))
    }
}

private struct OrbitPanel: ViewModifier {
    let theme: TalosTheme
    let radius: CGFloat
    var border: Color?
    var lineWidth: CGFloat = 1
    var floating = false
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        #if compiler(>=6.2)
        if #available(macOS 26.0, *), floating, !reduceTransparency {
            content.glassEffect(.regular, in: shape)
        } else {
            frosted(content, in: shape)
        }
        #else
        frosted(content, in: shape)
        #endif
    }

    private func frosted(_ content: Content, in shape: RoundedRectangle) -> some View {
        let surface = floating ? theme.sidebar : theme.raised
        return content
            .background {
                if reduceTransparency {
                    surface
                } else {
                    Rectangle().fill(.thinMaterial)
                        .overlay(surface.opacity(theme.isDark ? 0.56 : 0.48))
                }
            }
            .clipShape(shape)
            .overlay {
                shape.strokeBorder(border ?? theme.borderSubtle, lineWidth: lineWidth)
                    .allowsHitTesting(false)
                if !reduceTransparency && border == nil {
                    let shine = Color.white.opacity(theme.isDark ? 0.22 : 0.88)
                    shape.strokeBorder(
                        LinearGradient(colors: [shine, .clear, .clear], startPoint: .topLeading, endPoint: .bottomTrailing),
                        lineWidth: 0.5
                    ).allowsHitTesting(false)
                }
            }
    }
}

/// 主操作使用同一组语义色，窗口不活跃时也能分辨可用和禁用。
struct OrbitPrimaryButton: ButtonStyle {
    let theme: TalosTheme
    var destructive = false
    @Environment(\.isEnabled) private var enabled
    @Environment(\.controlActiveState) private var windowState
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var hovering = false

    func makeBody(configuration: Configuration) -> some View {
        let fill = destructive ? theme.danger : configuration.isPressed || hovering ? theme.primaryHover : theme.primaryBg
        let label = configuration.label
            .font(.system(size: 14, weight: .semibold))
            .padding(.horizontal, 16)
            .frame(minHeight: TalosTheme.controlMd)
            .foregroundStyle(enabled ? (destructive ? theme.dangerText : theme.primaryText) : theme.textSecondary)
        return Group {
            if !enabled || reduceTransparency {
                label.background(enabled ? fill : theme.disabledBg, in: Capsule())
            } else {
                #if compiler(>=6.2)
                if #available(macOS 26.0, *), windowState != .inactive {
                    label.glassEffect(.regular.tint(fill).interactive(!reduceMotion), in: Capsule())
                } else {
                    frostedButton(label, fill: fill)
                }
                #else
                frostedButton(label, fill: fill)
                #endif
            }
        }
        .contentShape(Capsule())
        .onHover { hovering = $0 }
    }

    private func frostedButton(_ label: some View, fill: Color) -> some View {
        label.background(fill.opacity(0.94), in: Capsule())
            .background(.regularMaterial, in: Capsule())
    }
}
