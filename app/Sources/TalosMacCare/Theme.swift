import SwiftUI

/// TALOS 语义令牌主题（加载 Resources/theme.json，支持明/暗模式切换）
struct TalosTheme {
    let isDark: Bool
    private let tokens: [String: String]

    static let dark: TalosTheme = loadFromDisk(isDark: true)
    static let light: TalosTheme = loadFromDisk(isDark: false)

    static func load(isDark: Bool) -> TalosTheme {
        isDark ? dark : light
    }

    private static func loadFromDisk(isDark: Bool) -> TalosTheme {
        let mode = isDark ? "dark" : "light"
        if let url = Bundle.main.url(forResource: "theme", withExtension: "json"),
           let data = try? Data(contentsOf: url),
           let root = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
           let dict = root[mode] as? [String: String] {
            return TalosTheme(isDark: isDark, tokens: dict)
        }
        return TalosTheme(isDark: isDark, tokens: [:])
    }

    func color(_ key: String, fallback: Color) -> Color {
        guard let raw = tokens[key] else { return fallback }
        return Color(talosCSS: raw) ?? fallback
    }

    var canvas: Color { color("surface-canvas", fallback: isDark ? Color(hex: 0x17191F) : Color(hex: 0xF5F6F8)) }
    var raised: Color { color("surface-raised", fallback: isDark ? Color(hex: 0x25262A) : .white) }
    var sunken: Color { color("surface-sunken", fallback: isDark ? Color(hex: 0x1C1D20) : Color(hex: 0xECEEF2)) }
    var subtle: Color { color("surface-subtle", fallback: isDark ? Color(hex: 0x122F52) : Color(hex: 0xE7F0FD)) }
    var attentionSurface: Color { color("surface-attention", fallback: isDark ? Color(hex: 0x433500) : Color(hex: 0xFFF5CC)) }

    var borderSubtle: Color { color("border-subtle", fallback: isDark ? Color(hex: 0x34363C) : Color(hex: 0xE2E5EC)) }
    var borderDefault: Color { color("border-default", fallback: isDark ? Color(hex: 0x3F4148) : Color(hex: 0xD0D5DF)) }
    var borderCurrent: Color { color("border-current", fallback: isDark ? Color(hex: 0x2B5385) : Color(hex: 0x90B9F5)) }

    var textPrimary: Color { color("text-primary", fallback: isDark ? Color(hex: 0xF5F5F7) : Color(hex: 0x17191F)) }
    var textSecondary: Color { color("text-secondary", fallback: isDark ? Color(hex: 0xA3A7B1) : Color(hex: 0x525763)) }
    var textTertiary: Color { color("text-tertiary", fallback: isDark ? Color(hex: 0x93969C) : Color(hex: 0x767C89)) }

    var accent: Color { color("action-current-bg", fallback: Color(hex: 0x76B0FA)) }
    var accentText: Color { color("action-current-text", fallback: Color(hex: 0x17191F)) }
    var attention: Color { color("action-attention-bg", fallback: Color(hex: 0xFAD861)) }
    var primaryBg: Color { color("action-primary-bg", fallback: isDark ? Color(hex: 0xF5F5F7) : Color(hex: 0x17191F)) }
    var primaryText: Color { color("action-primary-text", fallback: isDark ? Color(hex: 0x17191F) : Color(hex: 0xF5F5F7)) }

    // MARK: - TALOS 设计规范：字号 / 控件 / 圆角 / 图标尺寸令牌（严格对齐 theme.json）
    static let typeHeadlineMd: CGFloat = 24
    static let typeTitleLg: CGFloat = 20
    static let typeTitleMd: CGFloat = 18
    static let typeTitleSm: CGFloat = 16
    static let typeBodyMd: CGFloat = 14
    static let typeBodySm: CGFloat = 13
    static let typeLabelLg: CGFloat = 14
    static let typeLabelMd: CGFloat = 13
    static let typeLabelSm: CGFloat = 12

    static let controlMd: CGFloat = 40
    static let controlSm: CGFloat = 32
    static let radiusSurface: CGFloat = 16
    static let radiusControl: CGFloat = 10
    static let radiusDialog: CGFloat = 22
    static let iconDefault: CGFloat = 20
    static let iconCompact: CGFloat = 16

    // MARK: - 全站统一 14 色高饱和纯色调色板
    static let richPalette: [Color] = [
        Color(hex: 0xFF5E7E), // 珊瑚玫红
        Color(hex: 0xFF8A4C), // 活力橙
        Color(hex: 0xF7C948), // 琥珀金
        Color(hex: 0x52D17A), // 翡翠绿
        Color(hex: 0x2EC4B6), // 薄荷青
        Color(hex: 0x38B6FF), // 天青蓝
        Color(hex: 0x5B7CFA), // 钴蓝
        Color(hex: 0x8F6BFF), // 电光紫
        Color(hex: 0xC86BFA), // 薰衣草紫
        Color(hex: 0xF25CA2), // 品红粉
        Color(hex: 0xFF6B6B), // 亮朱红
        Color(hex: 0xFFA94D), // 暖杏橙
        Color(hex: 0x4ECDC4), // 湖水青
        Color(hex: 0x748FFC), // 靛青蓝
    ]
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
            guard hexStr.count == 6, let v = UInt32(hexStr, radix: 16) else { return nil }
            self.init(hex: v)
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
    let formatter = ByteCountFormatter()
    formatter.allowedUnits = [.useBytes, .useKB, .useMB, .useGB, .useTB]
    formatter.countStyle = .file
    return formatter.string(fromByteCount: Int64(min(bytes, UInt64(Int64.max))))
}

func formatRate(_ bytesPerSec: UInt64) -> String {
    "\(formatBytes(bytesPerSec))/s"
}

extension View {
    /// 统一 TALOS 卡片容器修饰符，消除全站重复的背景/圆角/描边样板
    func talosCard(_ t: TalosTheme, padding: CGFloat = 16, radius: CGFloat = TalosTheme.radiusSurface, border: Color? = nil, lineWidth: CGFloat = 1) -> some View {
        self.padding(padding)
            .background(t.raised)
            .clipShape(RoundedRectangle(cornerRadius: radius, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: radius, style: .continuous).stroke(border ?? t.borderSubtle, lineWidth: lineWidth))
    }
}
