import SwiftUI

/// 整卷由引擎直接测量。应用与缓存来自两次独立盘点，估算不一致时只展示已用和可用。
protocol RingPart: Identifiable {
    var bytes: UInt64 { get }
    var color: Color { get }
}

struct StorageSegment: RingPart, Equatable {
    var color: Color { id.color }

    enum Kind: String {
        case available = "可用空间", apps = "应用程序", cache = "缓存与日志", other = "其他已用", used = "已用空间"

        var color: Color {
            switch self {
            case .available: Color(red: 0.04, green: 0.785, blue: 0.659)
            case .apps: Color(red: 0.515, green: 0.344, blue: 0.954)
            case .cache: Color(red: 1, green: 0.545, blue: 0.042)
            case .other, .used: Color(red: 0.1, green: 0.457, blue: 0.997)
            }
        }

        var page: SidebarPage? {
            switch self {
            case .apps: .apps(.uninstall)
            case .cache: .clean
            case .used, .other: .disk(.sunburst)
            case .available: nil
            }
        }
    }

    let id: Kind
    let bytes: UInt64

    static func distribution(disk: DiskMetric, apps: [InstalledApp], plan: PlanPayload?) -> [Self] {
        let free = min(disk.totalBytes, disk.availableBytes)
        let used = disk.totalBytes - free
        let applications = apps.reduce(UInt64(0)) { subtotal, app in
            app.bytes > UInt64.max - subtotal ? UInt64.max : subtotal + app.bytes
        }
        let cache = plan?.totalBytes ?? 0
        var pieces: [Self] = []
        if applications <= used, cache <= used - applications, applications > 0 || cache > 0 {
            pieces.append(Self(id: .other, bytes: used - applications - cache))
            pieces.append(Self(id: .cache, bytes: cache))
            pieces.append(Self(id: .apps, bytes: applications))
        } else {
            pieces.append(Self(id: .used, bytes: used))
        }
        pieces.append(Self(id: .available, bytes: free))
        return pieces.filter { $0.bytes > 0 }
    }
}

typealias RingGeometry = ProjectedRing<StorageSegment>

/// 圆环的正交投影。顶面、内外壁和切面共用同一套半径与角度。
struct ProjectedRing<Part: RingPart> {
    struct Slice {
        let item: Part
        let start, end: Double
    }

    let slices: [Slice]
    let radius, depth: CGFloat
    let center: CGPoint
    let tilt = sin(0.865)
    var inner: CGFloat { radius * 0.572 }
    private static var origin: Double { 0.167 * 2 * .pi }

    init(size: CGSize, segments: [Part]) {
        let radius = max(0, min(size.width * 0.445, size.height * 0.51))
        self.radius = radius
        let thickness = radius * 0.272 * cos(0.865)
        depth = thickness
        center = CGPoint(x: size.width / 2, y: (size.height - thickness) / 2)
        let total = segments.reduce(0.0) { $0 + Double($1.bytes) }
        var angle = Self.origin
        slices = segments.compactMap { part in
            guard part.bytes > 0, total > 0 else { return nil }
            let start = angle
            angle += 2 * .pi * Double(part.bytes) / total
            return Slice(item: part, start: start, end: angle)
        }
    }

    func point(_ radius: Double, _ angle: Double, lower: Bool = false) -> CGPoint {
        CGPoint(x: center.x + radius * cos(angle),
                y: center.y - tilt * radius * sin(angle) + (lower ? depth : 0))
    }

    func hit(_ pt: CGPoint) -> Part.ID? {
        let x = pt.x - center.x
        let y = center.y - pt.y
        let r = hypot(x, y / tilt)
        if r >= inner, r <= radius {
            return kind(at: atan2(y / tilt, x))
        }
        // 侧面投影的横坐标不变。只允许命中近端外壁和远端内壁。
        guard radius > 0, abs(x) <= radius else { return nil }
        let outerY = -sqrt(max(0, radius * radius - x * x)) * tilt
        // 计入侧壁轮廓的半个像素，避免投影往返取整使下沿漏选。
        if y <= outerY && y >= outerY - depth - 0.5 { return kind(at: -acos(x / radius)) }
        if abs(x) < inner {
            let innerY = sqrt(max(0, inner * inner - x * x)) * tilt
            if y <= innerY && y >= innerY - depth - 0.5 { return kind(at: acos(x / inner)) }
        }
        return nil
    }

    private func kind(at radians: Double) -> Part.ID? {
        let angle = radians < Self.origin ? radians + 2 * .pi : radians
        return slices.first { angle >= $0.start && angle < $0.end }?.item.id
    }

    /// 在椭圆投影上画弧，反向弧用于封闭内圈和下沿。
    private func arc(_ path: inout Path, _ r: Double, from a: Double, to b: Double, lower: Bool = false) {
        let projection = CGAffineTransform(a: 1, b: 0, c: 0, d: -tilt, tx: center.x,
                                           ty: center.y + (lower ? depth : 0))
        path.addArc(center: .zero, radius: r, startAngle: .radians(a), endAngle: .radians(b),
                    clockwise: b < a, transform: projection)
    }

    func draw(_ ctx: inout GraphicsContext, highlight: Part.ID?) {
        guard radius > 0 else { return }
        // 先绘制所有切面，再覆盖可见侧壁，最后叠加所有顶面。
        // 逐扇区绘制会让后一个扇区的切面错误遮挡前一个顶面。
        let faces = slices.map { slice in
            let gap = slices.count == 1 ? 0 : min(0.014, (slice.end - slice.start) * 0.06)
            return (slice.item, slice.start + gap, slice.end - gap)
        }
        if slices.count > 1 {
            for (part, a, b) in faces {
                for angle in [a, b] where (angle == a ? cos(angle) > 0 : cos(angle) < 0) {
                    var cut = Path()
                    cut.addLines([point(inner, angle), point(radius, angle),
                                  point(radius, angle, lower: true), point(inner, angle, lower: true)])
                    cut.closeSubpath()
                    ctx.fill(cut, with: .color(part.color))
                    ctx.fill(cut, with: .color(.black.opacity(0.18)))
                }
            }
        }
        for (part, a, b) in faces {
            let base = part.color
            for half in 0...2 {
                let start = max(a, Double(half) * .pi)
                let end = min(b, Double(half + 1) * .pi)
                guard end > start else { continue }
                let back = half.isMultiple(of: 2)
                let r = back ? inner : radius
                var wall = Path()
                arc(&wall, r, from: start, to: end)
                arc(&wall, r, from: end, to: start, lower: true)
                wall.closeSubpath()
                ctx.fill(wall, with: .color(base))
                ctx.fill(wall, with: .linearGradient(Gradient(colors: [
                    .white.opacity(0.3), .clear, .black.opacity(back ? 0.42 : 0.13),
                    .white.opacity(0.1), .black.opacity(0.23)
                ]), startPoint: CGPoint(x: center.x - r, y: 0), endPoint: CGPoint(x: center.x + r, y: 0)))
                ctx.stroke(wall, with: .color(.white.opacity(0.23)), lineWidth: 0.6)
            }
        }
        for (part, a, b) in faces {
            let base = part.color
            let active = highlight == part.id
            var top = Path()
            arc(&top, radius, from: a, to: b)
            arc(&top, inner, from: b, to: a)
            top.closeSubpath()
            ctx.fill(top, with: .color(base))
            ctx.fill(top, with: .linearGradient(Gradient(colors: [.white.opacity(active ? 0.55 : 0.38), .white.opacity(0.09)]),
                      startPoint: point(radius, 2.35), endPoint: point(radius, 5.5)))
            if highlight != nil && !active {
                ctx.fill(top, with: .color(.black.opacity(0.14)))
            }
            if slices.count > 1 {
                ctx.stroke(top, with: .color(.white.opacity(active ? 0.88 : 0.48)), lineWidth: active ? 1.6 : 0.85)
            }
            if b - a > 0.04 {
                var bevel = Path()
                arc(&bevel, radius - 2.2, from: a + 0.01, to: b - 0.01)
                bevel.move(to: point(inner + 2.2, a + 0.01))
                arc(&bevel, inner + 2.2, from: a + 0.01, to: b - 0.01)
                ctx.stroke(bevel, with: .color(.white.opacity(0.36)), lineWidth: 0.65)
            }
        }
    }
}

struct StorageRing: View {
    let segments: [StorageSegment]
    @Binding var highlight: StorageSegment.Kind?
    let open: (SidebarPage) -> Void

    var body: some View {
        let selected = highlight ?? .available
        let amount = segments.first { $0.id == selected }?.bytes ?? 0
        GeometryReader { proxy in
            let geometry = RingGeometry(size: proxy.size, segments: segments)
            ZStack {
                Canvas { context, _ in
                    geometry.draw(&context, highlight: highlight)
                }
                .shadow(color: .black.opacity(0.14), radius: 7, y: 7)
                VStack(spacing: 2) {
                    Text(formatBytes(amount))
                        .font(.system(size: 25, weight: .semibold, design: .rounded).monospacedDigit())
                        .lineLimit(1).minimumScaleFactor(0.6)
                    Text(selected.rawValue).font(.callout).foregroundStyle(.secondary)
                }
                .frame(width: geometry.inner * 1.7)
                .offset(y: 3)
                .allowsHitTesting(false)
            }
            .contentShape(Rectangle())
            .onContinuousHover { phase in
                switch phase {
                case .active(let point): highlight = geometry.hit(point)
                case .ended: highlight = nil
                }
            }
            .onTapGesture { point in
                if let page = geometry.hit(point)?.page { open(page) }
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("磁盘分布")
        .accessibilityValue(segments.map { "\($0.id.rawValue) \(formatBytes($0.bytes))" }.joined(separator: "，"))
    }
}
