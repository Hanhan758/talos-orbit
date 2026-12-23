import AppKit
import SwiftUI

// MARK: - 2. 微型环形仪表

struct CircularGaugeRing: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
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
                .animation(reduceMotion ? nil : .easeOut(duration: 0.16), value: clamped)
            Text(centerTitle)
                .font(.system(size: 13, weight: .semibold, design: .rounded).monospacedDigit())
                .foregroundStyle(theme.textPrimary)
                .contentTransition(.numericText())
        }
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
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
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
                    let wedge = SunburstWedge(innerR: innerR + 4, outerR: outerR + (isHover && !reduceMotion ? 8 : 0), start: .degrees(slice.startAngle - 90), end: .degrees(slice.endAngle - 90))
                    wedge.fill(LinearGradient(colors: [slice.color, slice.color.opacity(0.76)], startPoint: .bottomLeading, endPoint: .topTrailing))
                        .opacity(hoveredId == nil || isHover ? 1 : 0.42)
                        .overlay(wedge.stroke(theme.canvas, lineWidth: 2))
                        .contentShape(wedge)
                        .animation(reduceMotion ? nil : .easeOut(duration: 0.16), value: isHover)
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

struct BubbleNode: Identifiable, Equatable {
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
    var settled: Bool { bodies.isEmpty || calmFrames >= 12 }

    func sync(nodes: [BubbleNode], in size: CGSize) {
        guard size.width > 40, size.height > 40 else { return }
        canvasSize = size
        let sorted = Array(nodes.sorted { $0.bytes > $1.bytes }.prefix(InteractiveBubbleMapView.limit))
        let maxB = max(Double(sorted.first?.bytes ?? 1), 1)
        let footprint = sqrt(size.width * size.height / CGFloat(max(1, sorted.count))) * 0.41
        let maxR = min(min(size.width, size.height) * 0.21, footprint)
        let minR = min(maxR, 32)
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
        if calmFrames >= 12 { return }

        // 一帧只通知 SwiftUI 一次，避免每次碰撞都触发整组更新。
        var bodies = self.bodies
        let (cx, cy, n) = (canvasSize.width / 2, canvasSize.height / 2, bodies.count)

        for i in 0..<n {
            let dr = (bodies[i].baseRadius * (bodies[i].id == hoveredId ? 1.13 : 1.0) - bodies[i].radius) * 0.22
            bodies[i].radius += dr
            bodies[i].vx = (bodies[i].vx + (cx - bodies[i].x) * 0.0045) * 0.85
            bodies[i].vy = (bodies[i].vy + (cy - bodies[i].y) * 0.0065) * 0.85
            bodies[i].squish *= 0.78
            bodies[i].x += bodies[i].vx
            bodies[i].y += bodies[i].vy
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
                bodies[i].y = min(max(bodies[i].y, 10 + r), canvasSize.height - 12 - r)
            }
        }
        // 物理力可能互相抵消，按最终位移而非碰撞前速度判断是否静止。
        let still = zip(self.bodies, bodies).allSatisfy { before, after in
            abs(before.x - after.x) + abs(before.y - after.y) + abs(before.radius - after.radius) < 0.08
        }
        self.bodies = bodies
        calmFrames = still ? calmFrames + 1 : 0
    }
}

struct InteractiveBubbleMapView: View {
    static let limit = 22
    let nodes: [BubbleNode]
    let onTap: (BubbleNode) -> Void
    let theme: TalosTheme

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @StateObject private var physics = BubblePhysicsEngine()
    @State private var hoveredId: String?

    private struct LayoutInput: Equatable {
        let nodes: [BubbleNode]
        let size: CGSize
        let reduced: Bool
        let hovered: String?
    }

    var body: some View {
        GeometryReader { geo in
            let input = LayoutInput(nodes: nodes, size: geo.size, reduced: reduceMotion, hovered: reduceMotion ? nil : hoveredId)
            ZStack {
                ForEach(physics.bodies) { item in
                    bubble(item)
                        .position(x: item.x, y: item.y)
                        .onHover { inside in
                            if inside { hoveredId = item.id }
                            else if hoveredId == item.id { hoveredId = nil }
                        }
                }
            }
            .task(id: input) {
                physics.sync(nodes: input.nodes, in: input.size)
                // 关闭动态效果时只呈现最终布局。无交互后不再常驻刷新。
                for _ in 0..<(input.reduced ? 72 : 180) {
                    if Task.isCancelled || physics.settled { break }
                    physics.step(hoveredId: input.hovered)
                    if !input.reduced { try? await Task.sleep(for: .milliseconds(16)) }
                }
            }
        }
    }

    private func bubble(_ item: PlacedBubble) -> some View {
        let node = item.node
        let selected = node.selected && !node.protected
        let color = selected ? theme.selectionFill : node.protected ? theme.borderStrong : node.color
        let state = node.protected ? "受保护" : (selected ? "已选择" : "未选择")
        return Button {
            if !node.protected { onTap(node) }
        } label: {
            ZStack {
                Circle()
                    .fill(selected ? color : theme.raised)
                    .overlay(Circle().strokeBorder(color, lineWidth: hoveredId == node.id ? 4 : 2))
                    .rotationEffect(.radians(-item.squishAngle))
                    .scaleEffect(x: 1 - item.squish, y: 1 + item.squish * 0.85)
                    .rotationEffect(.radians(item.squishAngle))
                VStack(spacing: 4) {
                    if let icon = node.iconPath, item.radius >= 48 {
                        AppFileIconView(path: icon, size: min(item.radius * 0.6, 32))
                    }
                    if item.radius >= 36 {
                        Text(displayPath(node.title)).fontWeight(.semibold).lineLimit(1).truncationMode(.middle)
                    }
                    Text(formatBytes(node.bytes)).lineLimit(1).monospacedDigit()
                }
                .font(.system(size: 13)).foregroundStyle(selected ? theme.accentText : theme.textPrimary)
                .frame(width: item.radius * 1.7)
            }
            .frame(width: item.radius * 2, height: item.radius * 2)
            .overlay(alignment: .topTrailing) {
                if selected || node.protected {
                    Image(systemName: node.protected ? "lock.circle.fill" : "checkmark.circle.fill")
                        .font(.system(size: 20)).foregroundStyle(node.protected ? theme.textSecondary : color)
                        .background(theme.raised, in: Circle()).padding(item.radius * 0.08)
                }
            }
            .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("\(node.title)，\(formatBytes(node.bytes))，\(state)")
        .accessibilityAddTraits(selected ? .isSelected : [])
        .help(displayPath(node.helpText) + "\n" + state)
    }
}

// MARK: - 6. TalosBall 原生动态等待视图（直接调用原 runtime 31 种情绪/工作态特效，不加外部仿制修饰）

struct TalosBallLoadingView: View {
    let title: String
    let isDark: Bool
    var emotion: String = "40" // 默认 '40' 检索资料（六环高速旋转+眼神扫视）
    var active: Bool = true
    var ballSize: CGFloat = 148
    let theme: TalosTheme

    var body: some View {
        VStack(spacing: 16) {
            TalosBallWebView(isDark: isDark, emotion: emotion, active: active)
                .frame(width: ballSize, height: ballSize)

            if !title.isEmpty {
                Text(title)
                    .font(.system(size: TalosTheme.typeBodyMd, weight: .semibold))
                    .foregroundStyle(theme.textSecondary)
                    .multilineTextAlignment(.center)
            }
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

    static func loadLogo(key: String) -> NSImage? {
        guard !key.isEmpty, key.count <= 64, key.allSatisfy({ $0.isLetter || $0.isNumber || $0 == "-" }) else { return nil }
        if let hit = cache[key] { return hit }
        let development = URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
            .appendingPathComponent("Resources")
        let roots = [Bundle.main.resourceURL, Bundle.main.bundleURL.pathExtension == "app" ? nil : development]
        // Codex 的旧 PNG 留白过多，优先读取随应用分发的矢量原件。
        for root in roots.compactMap({ $0 }) {
            for ext in (key == "codex" ? ["svg", "png"] : ["png"]) {
                let url = root.appendingPathComponent("DevToolLogos/\(key).\(ext)")
                if let img = NSImage(contentsOf: url) {
                    cache[key] = img
                    return img
                }
            }
        }
        return nil
    }
}
