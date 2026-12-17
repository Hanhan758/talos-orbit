import AppKit
import SwiftUI

struct CapacityPart: RingPart {
    let id: String
    let name: String
    let bytes: UInt64
    let color: Color
}

func orbitPercent(_ part: UInt64, of whole: UInt64) -> String {
    guard whole > 0 else { return "—" }
    let value = Double(part) / Double(whole) * 100
    if value > 0 && value < 0.1 { return "<0.1%" }
    return value.formatted(.number.precision(.fractionLength(0...1))) + "%"
}

/// 与概览共用投影、颜色明暗和命中区域。图例同时提供键盘入口。
struct CapacityRing: View {
    let parts: [CapacityPart]
    let value: String
    let caption: String
    let theme: TalosTheme
    @Binding var focus: String?
    var selection: String? = nil
    var pointSize: CGFloat = 25
    var pick: ((String) -> Void)? = nil

    var body: some View {
        GeometryReader { proxy in
            let geometry = ProjectedRing(size: proxy.size, segments: parts)
            let part = parts.first { $0.id == focus }
            ZStack {
                Canvas { context, _ in
                    geometry.draw(&context, highlight: focus ?? selection)
                }
                .shadow(color: .black.opacity(theme.isDark ? 0.22 : 0.10), radius: 6, y: 5)
                VStack(spacing: 2) {
                    Text(part.map { formatBytes($0.bytes) } ?? value)
                        .font(.system(size: pointSize, weight: .semibold, design: .rounded).monospacedDigit())
                        .foregroundStyle(theme.textPrimary)
                    Text(part?.name ?? caption)
                        .font(.system(size: pointSize < 20 ? 11 : 13, weight: .medium))
                        .foregroundStyle(theme.textSecondary)
                }
                .lineLimit(1).minimumScaleFactor(0.62)
                .frame(width: geometry.inner * 1.68)
                .allowsHitTesting(false)
            }
            .contentShape(Rectangle())
            .onContinuousHover { phase in
                switch phase {
                case .active(let point): focus = geometry.hit(point)
                case .ended: focus = nil
                }
            }
            .onTapGesture { point in
                if let id = geometry.hit(point) { pick?(id) }
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(caption + " " + value)
        .accessibilityValue(parts.map { $0.name + " " + formatBytes($0.bytes) }.joined(separator: "，"))
    }
}

struct OrbitDetailsButton: View {
    let title: String
    let messages: [String]
    var warning = false
    @State private var presented = false
    var body: some View {
        Button { presented = true } label: {
            Image(systemName: warning ? "exclamationmark.triangle.fill" : "info.circle")
                .foregroundStyle(warning ? Color.orange : .secondary)
                .font(.system(size: 15)).frame(width: 23, height: 23)
        }
        .buttonStyle(.plain).accessibilityLabel(title).help(title)
        .popover(isPresented: $presented) {
            ScrollView {
                VStack(alignment: .leading, spacing: 10) {
                    Text(title).font(.headline)
                    ForEach(Array(messages.enumerated()), id: \.offset) { _, note in
                        Text(note).font(.callout).fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
                    }
                }.frame(maxWidth: .infinity, alignment: .leading).padding(16)
            }
            .scrollBounceBehavior(.basedOnSize)
            .frame(width: 344, height: min(400, max(122, CGFloat(messages.joined().count) * 0.86 + CGFloat(messages.count * 18) + 70)))
        }
    }
}

struct OrbitDisclosureRow<Badge: View, Info: View, Detail: View>: View {
    let title: String
    let path: String
    let bytes: UInt64
    let theme: TalosTheme
    let badge: Badge
    let info: Info
    let detail: Detail
    @State private var expanded = false
    @State private var hovering = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    init(_ title: String, path: String, bytes: UInt64, theme: TalosTheme,
         @ViewBuilder badge: () -> Badge,
         @ViewBuilder info: () -> Info,
         @ViewBuilder detail: () -> Detail) {
        self.title = title; self.path = path; self.bytes = bytes; self.theme = theme
        self.badge = badge(); self.info = info(); self.detail = detail()
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 10) {
                Button {
                    withAnimation(reduceMotion ? nil : .easeOut(duration: 0.16)) { expanded.toggle() }
                } label: {
                    HStack(spacing: 12) {
                        badge
                        Text(title).font(.system(size: 14, weight: .medium))
                            .lineLimit(1).truncationMode(.middle).foregroundStyle(theme.textPrimary)
                        Spacer(minLength: 0)
                        info
                        Text(formatBytes(bytes)).font(.system(size: 14, weight: .semibold, design: .rounded))
                            .monospacedDigit().foregroundStyle(theme.textPrimary).frame(minWidth: 82, alignment: .trailing)
                        Image(systemName: "chevron.right").font(.system(size: 11, weight: .semibold))
                            .foregroundStyle(theme.textTertiary).rotationEffect(.degrees(expanded ? 90 : 0)).frame(width: 14)
                    }.padding(.vertical, 9).contentShape(Rectangle())
                }
                .buttonStyle(.plain).accessibilityHint(expanded ? "收起详情" : "展开详情")
                if !path.isEmpty {
                    Button {
                        NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: path)])
                    } label: {
                        Image(systemName: "folder").font(.system(size: 13)).frame(width: 24, height: 24)
                    }
                    .buttonStyle(.plain).foregroundStyle(theme.textSecondary).help("在访达中显示")
                    .accessibilityLabel("在访达中显示" + title)
                }
            }
            if expanded {
                VStack(alignment: .leading, spacing: 6) {
                    detail
                    if !path.isEmpty {
                        Text(displayPath(path)).font(.caption).textSelection(.enabled)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }.font(.callout).foregroundStyle(theme.textSecondary)
                    .padding(.leading, 42).padding(.bottom, 14)
            }
        }
        .padding(.horizontal, 14)
        .background(hovering ? theme.hover.opacity(0.56) : .clear, in: RoundedRectangle(cornerRadius: 12))
        .onHover { hovering = $0 }
    }
}

struct OrbitRowBadge: View {
    let icon: String
    let color: Color
    var body: some View {
        Image(systemName: icon)
            .font(.system(size: 14, weight: .medium)).symbolRenderingMode(.hierarchical)
            .foregroundStyle(color).frame(width: 30, height: 30)
            .background(color.opacity(0.105), in: RoundedRectangle(cornerRadius: 9, style: .continuous))
            .accessibilityHidden(true)
    }
}

/// 同一分母下的分类小环。文字和菜单保留各自的无障碍标签。
struct OrbitMiniRing: View {
    let segments: [(Color, UInt64)]
    var size: CGFloat = 25

    var body: some View {
        Canvas { context, bounds in
            let total = segments.reduce(0.0) { $0 + Double($1.1) }
            let center = CGPoint(x: bounds.width/2, y: bounds.height/2)
            let width = min(bounds.width,bounds.height) / 5
            let radius = min(bounds.width,bounds.height)/2 - width/2
            var angle = -90.0
            let data: [(Color, UInt64)] = total > 0 ? segments : [(.secondary.opacity(0.24),1)]
            for (color, value) in data where value > 0 {
                let end = angle + 360 * Double(value) / max(1, total)
                var path = Path()
                path.addArc(center:center,radius:radius,startAngle:.degrees(angle),endAngle:.degrees(end),clockwise:false)
                context.stroke(path, with: .color(color), lineWidth: width)
                angle = end
            }
        }.frame(width: size,height:size).accessibilityHidden(true)
    }
}
