import AppKit
import SwiftUI

// MARK: - 1. Sensei 半圆弧形刻度表盘（Arc Gauge）

struct SenseiArcGauge: View {
    let value: Double
    let title: String
    let displayValue: String
    let subtitle: String
    let accentColor: Color
    let theme: TalosTheme

    private let startDeg: Double = 145
    private let sweepDeg: Double = 250

    var body: some View {
        let clamped = min(max(value, 0), 1)
        VStack(spacing: 4) {
            ZStack {
                Canvas { ctx, size in
                    let center = CGPoint(x: size.width / 2, y: size.height / 2 + 4)
                    let radius = min(size.width, size.height) / 2 - 12
                    for i in 0...24 {
                        let frac = Double(i) / 24.0
                        let rad = (startDeg + frac * sweepDeg) * .pi / 180
                        let innerR = radius - (i % 6 == 0 ? 7 : 4)
                        var tick = Path()
                        tick.move(to: CGPoint(x: center.x + cos(rad) * innerR, y: center.y + sin(rad) * innerR))
                        tick.addLine(to: CGPoint(x: center.x + cos(rad) * radius, y: center.y + sin(rad) * radius))
                        ctx.stroke(tick, with: .color(frac <= clamped ? accentColor.opacity(0.9) : theme.borderSubtle.opacity(0.45)), lineWidth: i % 6 == 0 ? 1.8 : 1.0)
                    }
                }
                ArcShape(startAngle: .degrees(startDeg), endAngle: .degrees(startDeg + sweepDeg))
                    .stroke(theme.borderSubtle.opacity(0.4), style: StrokeStyle(lineWidth: 8, lineCap: .round))
                    .padding(14).offset(y: 4)
                ArcShape(startAngle: .degrees(startDeg), endAngle: .degrees(startDeg + max(clamped, 0.01) * sweepDeg))
                    .stroke(accentColor, style: StrokeStyle(lineWidth: 8, lineCap: .round))
                    .padding(14).offset(y: 4)
                    .animation(.spring(response: 0.5, dampingFraction: 0.82), value: clamped)
                VStack(spacing: 2) {
                    Text(displayValue)
                        .font(.system(size: TalosTheme.typeTitleLg, weight: .bold, design: .rounded).monospacedDigit())
                        .foregroundStyle(theme.textPrimary)
                        .contentTransition(.numericText())
                    Text(title)
                        .font(.system(size: TalosTheme.typeLabelSm, weight: .semibold))
                        .foregroundStyle(theme.textSecondary)
                }
                .offset(y: 6)
            }
            .frame(height: 112)
            Text(subtitle)
                .font(.system(size: TalosTheme.typeLabelSm).monospacedDigit())
                .foregroundStyle(theme.textTertiary)
                .lineLimit(1)
        }
        .padding(.vertical, 10).padding(.horizontal, 12)
        .background(theme.raised)
        .clipShape(RoundedRectangle(cornerRadius: TalosTheme.radiusSurface, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: TalosTheme.radiusSurface, style: .continuous).stroke(theme.borderSubtle, lineWidth: 1))
    }
}

private struct ArcShape: Shape {
    let startAngle: Angle
    let endAngle: Angle
    func path(in rect: CGRect) -> Path {
        var p = Path()
        p.addArc(center: CGPoint(x: rect.midX, y: rect.midY), radius: min(rect.width, rect.height) / 2, startAngle: startAngle, endAngle: endAngle, clockwise: false)
        return p
    }
}

// MARK: - 2. 微型环形仪表

struct CircularGaugeRing: View {
    let value: Double
    let primaryColor: Color
    let lineWidth: CGFloat
    let centerTitle: String
    let theme: TalosTheme

    var body: some View {
        let clamped = min(max(value, 0), 1)
        ZStack {
            Circle().stroke(theme.borderSubtle.opacity(0.45), lineWidth: lineWidth)
            Circle()
                .trim(from: 0, to: clamped)
                .stroke(primaryColor, style: StrokeStyle(lineWidth: lineWidth, lineCap: .round))
                .rotationEffect(.degrees(-90))
                .animation(.spring(response: 0.45, dampingFraction: 0.82), value: clamped)
            Text(centerTitle)
                .font(.system(size: 11, weight: .bold, design: .rounded).monospacedDigit())
                .foregroundStyle(theme.textPrimary)
                .contentTransition(.numericText())
        }
    }
}

// MARK: - 3. 实时平滑示波器波形

struct RealtimeAreaChart: View {
    let series: [Double]
    var secondarySeries: [Double]? = nil
    var maxValue: Double = 100
    let primaryColor: Color
    var secondaryColor: Color = Color(hex: 0xF7C948)
    let theme: TalosTheme

    var body: some View {
        Canvas { ctx, size in
            guard size.width > 4, size.height > 4 else { return }
            let denom = max(maxValue, 0.001)
            for f in [0.25, 0.5, 0.75] {
                var g = Path()
                g.move(to: CGPoint(x: 0, y: size.height * f))
                g.addLine(to: CGPoint(x: size.width, y: size.height * f))
                ctx.stroke(g, with: .color(theme.borderSubtle.opacity(0.3)), lineWidth: 0.5)
            }
            if let sec = secondarySeries, sec.count >= 2 { draw(ctx: &ctx, size: size, data: sec, denom: denom, color: secondaryColor, alpha: 0.14) }
            if series.count >= 2 { draw(ctx: &ctx, size: size, data: series, denom: denom, color: primaryColor, alpha: 0.25) }
        }
        .animation(.easeOut(duration: 0.35), value: series)
    }

    private func draw(ctx: inout GraphicsContext, size: CGSize, data: [Double], denom: Double, color: Color, alpha: Double) {
        let stepX = size.width / CGFloat(max(data.count - 1, 1))
        let pts = data.enumerated().map { i, v in CGPoint(x: CGFloat(i) * stepX, y: size.height - CGFloat(min(max(v / denom, 0), 1)) * (size.height - 6) - 3) }
        var line = Path()
        line.move(to: pts[0])
        for i in 1..<pts.count {
            let midX = (pts[i - 1].x + pts[i].x) / 2
            line.addCurve(to: pts[i], control1: CGPoint(x: midX, y: pts[i - 1].y), control2: CGPoint(x: midX, y: pts[i].y))
        }
        var fill = line
        fill.addLine(to: CGPoint(x: pts.last!.x, y: size.height))
        fill.addLine(to: CGPoint(x: pts[0].x, y: size.height))
        fill.closeSubpath()
        ctx.fill(fill, with: .linearGradient(Gradient(colors: [color.opacity(alpha), color.opacity(0)]), startPoint: .zero, endPoint: CGPoint(x: 0, y: size.height)))
        ctx.stroke(line, with: .color(color), style: StrokeStyle(lineWidth: 2, lineCap: .round, lineJoin: .round))
        ctx.fill(Path(ellipseIn: CGRect(x: pts.last!.x - 2.5, y: pts.last!.y - 2.5, width: 5, height: 5)), with: .color(color))
    }
}

// MARK: - 4. DaisyDisk 交互式旭日轮盘

struct SunburstSlice: Identifiable {
    let id, name, path: String
    let bytes: UInt64
    let isDir: Bool
    let percent: Double
    let color: Color
    let startAngle, endAngle: Double
}

struct SunburstWheelView: View {
    let centerTitle, centerBytes: String
    let canGoUp: Bool
    let slices: [SunburstSlice]
    @Binding var hoveredId: String?
    let onCenterTap: () -> Void
    let onSliceTap: (SunburstSlice) -> Void
    let theme: TalosTheme

    var body: some View {
        GeometryReader { geo in
            let side = min(geo.size.width, geo.size.height)
            let center = CGPoint(x: geo.size.width / 2, y: geo.size.height / 2)
            let innerR = side * 0.23
            let outerR = side * 0.45

            ZStack {
                ForEach(slices) { slice in
                    let isHover = hoveredId == slice.id
                    let wedge = SunburstWedge(innerR: innerR + 4, outerR: outerR + (isHover ? 10 : 0), start: .degrees(slice.startAngle - 90), end: .degrees(slice.endAngle - 90))
                    wedge.fill(slice.color.opacity(isHover ? 1.0 : 0.86))
                        .overlay(wedge.stroke(theme.canvas, lineWidth: 2))
                        .animation(.spring(response: 0.25, dampingFraction: 0.78), value: isHover)
                        .onHover { hoveredId = $0 ? slice.id : (hoveredId == slice.id ? nil : hoveredId) }
                        .onTapGesture { onSliceTap(slice) }
                        .help("\(slice.name) · \(formatBytes(slice.bytes)) (\(String(format: "%.1f%%", slice.percent)))\(slice.isDir ? " · 点击下钻" : "")")
                }

                let hs = slices.first(where: { $0.id == hoveredId })
                Button(action: onCenterTap) {
                    VStack(spacing: 4) {
                        if canGoUp && hs == nil { Image(systemName: "arrow.uturn.backward").font(.caption2).foregroundStyle(theme.textTertiary) }
                        Text(hs.map { formatBytes($0.bytes) } ?? centerBytes)
                            .font(.system(size: TalosTheme.typeTitleLg, weight: .bold, design: .rounded).monospacedDigit())
                            .foregroundStyle(theme.textPrimary).contentTransition(.numericText())
                        Text(hs?.name ?? centerTitle)
                            .font(.system(size: TalosTheme.typeLabelSm, weight: .medium))
                            .foregroundStyle(theme.textSecondary).lineLimit(1).frame(maxWidth: innerR * 1.65)
                    }
                    .frame(width: innerR * 2, height: innerR * 2)
                    .background(theme.raised).clipShape(Circle())
                    .overlay(Circle().stroke(hs?.color ?? theme.borderDefault, lineWidth: 2))
                }
                .buttonStyle(.plain).position(center)
                .help(canGoUp ? "点击返回上级目录" : centerTitle)
            }
        }
    }
}

private struct SunburstWedge: Shape {
    let innerR, outerR: CGFloat
    let start, end: Angle
    func path(in rect: CGRect) -> Path {
        let c = CGPoint(x: rect.midX, y: rect.midY)
        var p = Path()
        p.addArc(center: c, radius: outerR, startAngle: start, endAngle: end, clockwise: false)
        p.addArc(center: c, radius: innerR, startAngle: end, endAngle: start, clockwise: true)
        p.closeSubpath()
        return p
    }
}

// MARK: - 5. 60fps 物理引力纯色彩色球（零重叠 + 碰撞挤压 + 静止自动休眠）

struct BubbleNode: Identifiable {
    let id, title, subtitle: String
    let bytes: UInt64
    let color: Color
    let selected, protected: Bool
    let helpText: String
    let iconPath: String?
}

struct PlacedBubble: Identifiable {
    let node: BubbleNode
    var x, y, vx, vy, baseRadius, radius, squish: CGFloat
    var squishAngle: Double
    var id: String { node.id }
}

final class BubblePhysicsEngine: ObservableObject {
    @Published var bodies: [PlacedBubble] = []
    private var canvasSize: CGSize = .zero
    private var calmFrames = 0
    private var lastHover: String?

    func sync(nodes: [BubbleNode], in size: CGSize) {
        guard size.width > 40, size.height > 40 else { return }
        canvasSize = size
        let sorted = Array(nodes.sorted { $0.bytes > $1.bytes }.prefix(22))
        let maxB = max(Double(sorted.first?.bytes ?? 1), 1)
        let (minR, maxR) = (CGFloat(26), min(size.width, size.height) * 0.165)
        let existing = Dictionary(uniqueKeysWithValues: bodies.map { ($0.id, $0) })
        let (cx, cy) = (size.width / 2, size.height / 2)

        bodies = sorted.enumerated().map { idx, node in
            let r = max(minR, min(maxR, minR + CGFloat(sqrt(Double(max(node.bytes, 1)) / maxB)) * (maxR - minR)))
            if var old = existing[node.id] {
                let toggled = old.node.selected != node.selected
                old = PlacedBubble(node: node, x: old.x, y: old.y, vx: old.vx + (toggled ? .random(in: -1.8...1.8) : 0), vy: old.vy + (toggled ? .random(in: -1.8...1.8) : 0), baseRadius: r, radius: old.radius, squish: toggled ? 0.12 : old.squish, squishAngle: old.squishAngle)
                return old
            }
            let a = Double(idx) * 2.39996
            let d = CGFloat(40 + idx * 14)
            return PlacedBubble(
                node: node,
                x: min(max(cx + CGFloat(cos(a)) * d * 1.2, r + 12), size.width - r - 12),
                y: min(max(cy + CGFloat(sin(a)) * d, r + 12), size.height - r - 12),
                vx: 0, vy: 0, baseRadius: r, radius: r, squish: 0, squishAngle: 0
            )
        }
        calmFrames = 0
    }

    func step(hoveredId: String?) {
        guard !bodies.isEmpty, canvasSize.width > 40, canvasSize.height > 40 else { return }
        if hoveredId != lastHover { lastHover = hoveredId; calmFrames = 0 }
        if hoveredId == nil && calmFrames > 50 { return }

        let (cx, cy, n) = (canvasSize.width / 2, canvasSize.height / 2, bodies.count)
        var energy: CGFloat = 0

        for i in 0..<n {
            let dr = (bodies[i].baseRadius * (bodies[i].id == hoveredId ? 1.13 : 1.0) - bodies[i].radius) * 0.22
            bodies[i].radius += dr
            bodies[i].vx = (bodies[i].vx + (cx - bodies[i].x) * 0.0045) * 0.85
            bodies[i].vy = (bodies[i].vy + (cy - bodies[i].y) * 0.0065) * 0.85
            bodies[i].squish *= 0.78
            bodies[i].x += bodies[i].vx
            bodies[i].y += bodies[i].vy
            energy += abs(bodies[i].vx) + abs(bodies[i].vy) + abs(dr) + bodies[i].squish
        }

        for _ in 0..<4 {
            for i in 0..<n {
                for j in (i + 1)..<n {
                    var (dx, dy) = (bodies[j].x - bodies[i].x, bodies[j].y - bodies[i].y)
                    var d2 = dx * dx + dy * dy
                    let minD = bodies[i].radius + bodies[j].radius + 5.0
                    if d2 < minD * minD {
                        if d2 < 0.001 { dx = 0.5; dy = 0.5; d2 = 0.5 }
                        let d = sqrt(d2), ov = minD - d, nx = dx / d, ny = dy / d
                        let m1 = bodies[i].radius * bodies[i].radius, m2 = bodies[j].radius * bodies[j].radius
                        let s1 = m2 / max(m1 + m2, 1), s2 = m1 / max(m1 + m2, 1)
                        bodies[i].x -= nx * ov * s1; bodies[i].y -= ny * ov * s1
                        bodies[j].x += nx * ov * s2; bodies[j].y += ny * ov * s2
                        let imp = min(ov * 0.22, 3.2)
                        bodies[i].vx -= nx * imp * s1; bodies[i].vy -= ny * imp * s1
                        bodies[j].vx += nx * imp * s2; bodies[j].vy += ny * imp * s2
                        let sq = min(ov / max(minD * 0.35, 1), 0.11), ang = atan2(Double(ny), Double(nx))
                        if sq > bodies[i].squish { bodies[i].squish = sq; bodies[i].squishAngle = ang }
                        if sq > bodies[j].squish { bodies[j].squish = sq; bodies[j].squishAngle = ang }
                    }
                }
            }
            for i in 0..<n {
                let r = bodies[i].radius
                bodies[i].x = min(max(bodies[i].x, 12 + r), canvasSize.width - 12 - r)
                bodies[i].y = min(max(bodies[i].y, 10 + r), canvasSize.height - 86 - r)
            }
        }
        calmFrames = (energy < 0.12 && hoveredId == nil) ? calmFrames + 1 : 0
    }
}

struct BubbleStageView: View {
    let nodes: [BubbleNode]
    let totalBytes: UInt64
    let subtitle: String
    let actionTitle: String
    let disabled: Bool
    let theme: TalosTheme
    let onTap: (BubbleNode) -> Void
    let onAction: () -> Void

    var body: some View {
        ZStack(alignment: .bottom) {
            InteractiveBubbleMapView(nodes: nodes, onTap: onTap, theme: theme).padding(16)
            HStack(spacing: 18) {
                VStack(alignment: .leading, spacing: 1) {
                    Text(formatBytes(totalBytes))
                        .font(.system(size: TalosTheme.typeTitleLg, weight: .bold).monospacedDigit())
                        .foregroundStyle(theme.textPrimary).contentTransition(.numericText())
                    Text(subtitle)
                        .font(.system(size: TalosTheme.typeLabelSm))
                        .foregroundStyle(theme.textSecondary)
                }
                Button(actionTitle, action: onAction)
                    .buttonStyle(.borderedProminent).controlSize(.large).disabled(disabled)
            }
            .padding(.horizontal, 22).padding(.vertical, 12)
            .background(.ultraThinMaterial).clipShape(Capsule())
            .overlay(Capsule().stroke(theme.borderDefault.opacity(0.6), lineWidth: 1))
            .shadow(color: .black.opacity(0.28), radius: 16, x: 0, y: 8)
            .padding(.bottom, 22)
        }
    }
}

struct InteractiveBubbleMapView: View {
    let nodes: [BubbleNode]
    let onTap: (BubbleNode) -> Void
    let theme: TalosTheme

    @StateObject private var physics = BubblePhysicsEngine()
    @State private var hoveredId: String?
    private let frameTimer = Timer.publish(every: 1.0 / 60.0, on: .main, in: .common).autoconnect()

    var body: some View {
        GeometryReader { geo in
            ZStack {
                ForEach(physics.bodies) { item in
                    ZStack {
                        Circle()
                            .fill(item.node.selected ? item.node.color : item.node.color.opacity(0.45))
                            .frame(width: item.radius * 2, height: item.radius * 2)
                            .rotationEffect(.radians(-item.squishAngle))
                            .scaleEffect(x: 1.0 - item.squish, y: 1.0 + item.squish * 0.85)
                            .rotationEffect(.radians(item.squishAngle))
                        VStack(spacing: 2) {
                            if let icon = item.node.iconPath, item.radius >= 34 { AppFileIconView(path: icon, size: min(item.radius * 0.6, 34)) }
                            if item.radius >= 30 {
                                Text(item.node.title).font(.system(size: item.radius > 54 ? 12 : 10, weight: .semibold)).foregroundStyle(.white).lineLimit(1).frame(maxWidth: item.radius * 1.65)
                                Text(formatBytes(item.node.bytes)).font(.system(size: item.radius > 54 ? 11 : 9, weight: .bold, design: .rounded).monospacedDigit()).foregroundStyle(.white)
                            } else {
                                Text(formatBytes(item.node.bytes)).font(.system(size: 8, weight: .bold, design: .rounded).monospacedDigit()).foregroundStyle(.white)
                            }
                        }
                    }
                    .position(x: item.x, y: item.y)
                    .onHover { hoveredId = $0 ? item.id : (hoveredId == item.id ? nil : hoveredId) }
                    .onTapGesture { if !item.node.protected { onTap(item.node) } }
                    .help(item.node.helpText)
                }
            }
            .onAppear { physics.sync(nodes: nodes, in: geo.size) }
            .onChange(of: geo.size) { _, s in physics.sync(nodes: nodes, in: s) }
            .onChange(of: nodes.map { "\($0.id)-\($0.selected)-\($0.bytes)" }) { _, _ in physics.sync(nodes: nodes, in: geo.size) }
            .onReceive(frameTimer) { _ in physics.step(hoveredId: hoveredId) }
        }
    }
}

// MARK: - 6. TalosBall 原生动态等待视图（直接调用原 runtime 31 种情绪/工作态特效，不加外部仿制修饰）

struct TalosBallLoadingView: View {
    let title: String
    let isDark: Bool
    var emotion: String = "40" // 默认 '40' 检索资料（六环高速旋转+眼神扫视）
    var active: Bool = true
    var ballSize: CGFloat = 148
    var accent: Color = Color(hex: 0x38B6FF)
    let theme: TalosTheme

    var body: some View {
        VStack(spacing: 14) {
            TalosBallWebView(isDark: isDark, emotion: emotion, active: active)
                .frame(width: ballSize, height: ballSize)

            if !title.isEmpty {
                Text(title)
                    .font(.system(size: TalosTheme.typeBodyMd, weight: .semibold))
                    .foregroundStyle(theme.textSecondary)
            }
        }
    }
}

struct RadarPulseRings: View {
    let active: Bool
    let color: Color
    @State private var pulse = false

    var body: some View {
        ZStack {
            ForEach(0..<3, id: \.self) { idx in
                let scale: CGFloat = active ? (pulse ? 1.55 + CGFloat(idx) * 0.18 : 0.92) : 1.0 + CGFloat(idx) * 0.08
                let opacity: Double = active ? (pulse ? 0.0 : 0.7) : 0.18
                Circle()
                    .stroke(color.opacity(active ? 0.35 : 0.12), lineWidth: 1.5)
                    .scaleEffect(scale)
                    .opacity(opacity)
                    .animation(active ? .easeOut(duration: 2.0).repeatForever(autoreverses: false).delay(Double(idx) * 0.55) : .easeInOut(duration: 0.4), value: pulse)
            }
        }
        .onAppear { pulse = active }
        .onChange(of: active) { _, on in
            pulse = false
            if on { DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) { pulse = true } }
        }
    }
}

struct AppFileIconView: View {
    let path: String
    let size: CGFloat
    var body: some View {
        Image(nsImage: NSWorkspace.shared.icon(forFile: path))
            .resizable().interpolation(.high).aspectRatio(contentMode: .fit)
            .frame(width: size, height: size)
    }
}

struct DevToolLogoView: View {
    let toolId: String // e.g. "tool:node"
    let fallbackSymbol: String
    let fallbackColor: Color
    let theme: TalosTheme

    private static var cache: [String: NSImage] = [:]

    var body: some View {
        let key = toolId.replacingOccurrences(of: "tool:", with: "")
        ZStack {
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .fill(theme.sunken)
                .frame(width: 40, height: 40)
            if let img = Self.loadLogo(key: key) {
                Image(nsImage: img)
                    .resizable()
                    .interpolation(.high)
                    .aspectRatio(contentMode: .fit)
                    .frame(width: 28, height: 28)
            } else {
                Image(systemName: fallbackSymbol)
                    .font(.system(size: 18, weight: .bold))
                    .foregroundStyle(fallbackColor)
            }
        }
    }

    private static func loadLogo(key: String) -> NSImage? {
        if let hit = cache[key] { return hit }
        var candidates: [URL] = []
        if let res = Bundle.main.resourceURL {
            candidates.append(res.appendingPathComponent("DevToolLogos/\(key).png"))
        }
        candidates.append(
            URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
                .appendingPathComponent("Resources/DevToolLogos/\(key).png")
        )
        for url in candidates {
            if let img = NSImage(contentsOf: url) {
                cache[key] = img
                return img
            }
        }
        return nil
    }
}
