import AppKit
import Charts
import SwiftUI

struct MonitorView: View {
    @ObservedObject var state: AppState
    @State private var pinned: MonitorSample.ID?
    @State private var showSamples = false
    @State private var showHardware = false
    @State private var showNetworkTable = false

    private var metric: MonitorMetric { state.monitorMetric }
    private var samples: [MonitorSample] { state.monitorSamples }
    private var index: Int { samples.firstIndex { $0.id == pinned } ?? max(samples.count - 1, 0) }
    private var peak: MonitorSample? { samples.peak(for: metric) }
    private var historical: Bool { pinned != nil && samples.indices.contains(index) && samples[index].id == pinned }

    var body: some View {
        GeometryReader { proxy in
            dashboard(compact: proxy.size.width < 840 || proxy.size.height < 640)
        }
        .onChange(of: samples.first?.id) { _, _ in
            // 固定的时刻移出窗口后恢复跟随，不能让选中态指向另一条记录。
            if !historical { pinned = nil }
        }
        .sheet(isPresented: $showSamples) { sampleSheet }
    }

    private func dashboard(compact: Bool) -> some View {
        let inset = compact ? OrbitSpace.s16 : OrbitSpace.s20
        return VStack(spacing: 0) {
            controls.padding(.horizontal, inset).padding(.vertical, compact ? OrbitSpace.s8 : OrbitSpace.s12)
            if let latest = samples.last {
                let sample = samples[index]
                let atPeak = historical && sample.id == peak?.id
                HStack(spacing: compact ? OrbitSpace.s16 : OrbitSpace.s24) {
                    MonitorDial(samples: samples, metric: metric, index: index, atPeak: atPeak,
                                compact: compact, theme: state.theme, select: select)
                    summary(sample, latest, atPeak: atPeak, compact: compact)
                }
                .padding(.horizontal, inset).padding(.bottom, OrbitSpace.s8)
                Divider()
                HStack {
                    Text(metric == .network ? "整机网络" : "高占用进程").font(.headline)
                    Text(sample.clock).monospacedDigit().foregroundStyle(.secondary)
                    Spacer()
                    if metric == .network {
                        Picker("显示方式", selection: $showNetworkTable) {
                            Label("趋势", systemImage: "chart.xyaxis.line").tag(false)
                            Label("列表", systemImage: "tablecells").tag(true)
                        }
                        .labelsHidden().labelStyle(.iconOnly).pickerStyle(.segmented).frame(width: 80)
                    }
                    Button { select(index - 1) } label: { Image(systemName: "chevron.left") }
                        .disabled(index == 0).accessibilityLabel("上一次采样")
                    Button { select(index + 1) } label: { Image(systemName: "chevron.right") }
                        .disabled(index >= samples.count - 1).accessibilityLabel("下一次采样")
                }
                .padding(.horizontal, inset).padding(.vertical, OrbitSpace.s8)
                if metric == .network {
                    if showNetworkTable {
                        networkTable
                    } else {
                        NetworkTrend(samples: samples, index: index, theme: state.theme, select: select)
                            .padding(.horizontal, inset).padding(.top, OrbitSpace.s4).padding(.bottom, OrbitSpace.s16)
                    }
                } else {
                    processTable(sample.processes(metric))
                }
            } else {
                Spacer()
                if state.isWatchingStatus {
                    ProgressView("正在连接系统监测…")
                } else {
                    Label("还没有记录，继续监测即可开始采样。", systemImage: "pause.circle")
                }
                Spacer()
            }
        }
    }

    private var controls: some View {
        HStack(spacing: 12) {
            Picker("指标", selection: $state.monitorMetric) {
                ForEach(MonitorMetric.allCases) { Text($0.rawValue).tag($0) }
            }
            .labelsHidden().pickerStyle(.segmented).frame(width: 204)
            Spacer(minLength: 0)
            Button(metric == .network ? "下载峰值" : "查看峰值") { pinned = peak?.id }
                .disabled(samples.isEmpty)
            if historical {
                Button(state.isWatchingStatus ? "返回实时" : "最新采样") { pinned = nil }
            }
            Button {
                state.isWatchingStatus ? state.stopLiveMonitor() : state.startLiveMonitor()
            } label: {
                Label(state.isWatchingStatus ? "暂停监测" : "继续监测", systemImage: state.isWatchingStatus ? "pause" : "play")
            }
            Button { showHardware.toggle() } label: { Image(systemName: "info.circle") }
                .accessibilityLabel("硬件信息").help("查看 GPU、电池和处理器负载")
                .disabled(state.status == nil)
                .popover(isPresented: $showHardware) {
                    if let status = state.status { hardware(status) }
                }
        }
    }

    private func select(_ position: Int) {
        guard samples.indices.contains(position) else { return }
        pinned = samples[position].id
    }

    private func summary(_ sample: MonitorSample, _ latest: MonitorSample, atPeak: Bool, compact: Bool) -> some View {
        let title = atPeak ? "峰值时的进程" : historical ? "该时刻的进程" : "占用最高的进程"
        return VStack(alignment: .leading, spacing: compact ? OrbitSpace.s8 : OrbitSpace.s12) {
            if metric == .network {
                HStack(spacing: 12) {
                    rate("下载", icon: "arrow.down.circle.fill", color: state.theme.viz(3), bytes: sample.network.rxBytesPerSec)
                    rate("上传", icon: "arrow.up.circle.fill", color: state.theme.viz(2), bytes: sample.network.txBytesPerSec)
                }.help("整机速率，随选中的采样变化")
            } else if let first = sample.processes(metric).first {
                Text(title).font(.system(size: TalosTheme.typeBodySm)).foregroundStyle(state.theme.textSecondary)
                HStack(spacing: 12) {
                    ProcessIcon(process: first, size: compact ? OrbitArtworkSize.compact : OrbitArtworkSize.tile)
                    VStack(alignment: .leading, spacing: 4) {
                        Text(first.name).font(.system(size: compact ? TalosTheme.typeTitleSm : TalosTheme.typeTitleMd, weight: .semibold))
                            .lineLimit(1).truncationMode(.middle)
                        Text("PID \(String(first.id))").font(.system(size: TalosTheme.typeBodySm)).foregroundStyle(state.theme.textSecondary)
                    }
                    Spacer(minLength: 0)
                    Text(metric == .cpu ? percent(first.cpuPercent) : memorySize(first.memoryBytes))
                        .font(.system(size: compact ? TalosTheme.typeTitleLg : TalosTheme.typeHeadlineMd,
                                      weight: .semibold, design: .rounded)).monospacedDigit().fixedSize()
                }.help(first.name)
            } else {
                Text("本次采样未提供进程记录").foregroundStyle(.secondary)
            }
            Divider()
            if historical {
                LabeledContent((state.isWatchingStatus ? "当前" : "暂停前") + " " + metric.measure,
                               value: latest.display(metric))
            }
            switch metric {
            case .cpu:
                LabeledContent("1 / 5 分钟负载", value: String(format: "%.2f / %.2f", sample.load1m, sample.load5m))
            case .memory:
                LabeledContent("该次内存占用", value: "\(memorySize(sample.memory.usedBytes)) / \(memorySize(sample.memory.totalBytes))")
                LabeledContent("已用交换空间", value: memorySize(sample.memory.swapUsedBytes))
            case .network:
                LabeledContent("主要接口", value: sample.network.activeInterface ?? "—")
            }
            HStack {
                Button { showSamples = true } label: {
                    Label("最近 \(samples.count) 次采样", systemImage: "tablecells")
                }.buttonStyle(.link)
                Spacer()
                Label(state.isWatchingStatus ? "每 \((Double(state.monitorIntervalMs) / 1000.0).formatted()) 秒采样" : "已暂停",
                      systemImage: state.isWatchingStatus ? "waveform.path.ecg" : "pause.circle").foregroundStyle(.secondary)
            }
        }.monospacedDigit().frame(maxWidth: .infinity, alignment: .leading)
    }

    private func rate(_ label: String, icon: String, color: Color, bytes: UInt64) -> some View {
        VStack(alignment: .leading, spacing: OrbitSpace.s4) {
            Label(label, systemImage: icon).foregroundStyle(color)
            Text(formatRate(bytes)).font(.system(size: TalosTheme.typeTitleLg, weight: .semibold, design: .rounded))
                .lineLimit(1).minimumScaleFactor(0.8)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func processTable(_ processes: [MonitorSample.Process]) -> some View {
        Table(processes) {
            TableColumn("进程名称") { item in
                HStack(spacing: 10) {
                    ProcessIcon(process: item, size: OrbitArtworkSize.table)
                    Text(item.name).lineLimit(1).truncationMode(.middle).help(item.name)
                }.padding(.vertical, 3)
            }
            TableColumn("PID") { Text(String($0.id)).foregroundStyle(.secondary).monospacedDigit() }.width(84)
            TableColumn(metric == .cpu ? "CPU ↓" : "CPU") {
                Text(percent($0.cpuPercent)).monospacedDigit()
            }.width(100)
            TableColumn(metric == .memory ? "内存 ↓" : "内存") {
                Text(memorySize($0.memoryBytes)).monospacedDigit()
            }.width(120)
        }
        .tableStyle(.inset(alternatesRowBackgrounds: true))
        .scrollContentBackground(.hidden)
    }

    private var networkTable: some View {
        Table(Array(samples.reversed()), selection: $pinned) {
            TableColumn("时间") { Text($0.clock).monospacedDigit() }
            TableColumn("主要接口") { Text($0.network.activeInterface ?? "—") }
            TableColumn("下载") { Text(formatRate($0.network.rxBytesPerSec)).monospacedDigit() }
            TableColumn("上传") { Text(formatRate($0.network.txBytesPerSec)).monospacedDigit() }
        }
        .tableStyle(.inset(alternatesRowBackgrounds: true))
        .scrollContentBackground(.hidden)
        .saturation(0)
    }

    private var sampleSheet: some View {
        VStack(spacing: 12) {
            HStack {
                Text("最近 \(samples.count) 次采样").font(.headline)
                Spacer()
                Button("完成") { showSamples = false }.keyboardShortcut(.cancelAction)
            }
            Table(Array(samples.reversed()), selection: $pinned) {
                TableColumn("时间") { Text($0.clock).monospacedDigit() }
                TableColumn("CPU") { Text(percent($0.cpuPercent)).monospacedDigit() }
                TableColumn("内存") { Text(percent($0.memory.usagePercent)).monospacedDigit() }
                TableColumn("下载") { Text(formatRate($0.network.rxBytesPerSec)).monospacedDigit() }
                TableColumn("上传") { Text(formatRate($0.network.txBytesPerSec)).monospacedDigit() }
            }
            .tableStyle(.inset(alternatesRowBackgrounds: true))
            .saturation(0)
            Label("选择采样后点“完成”回看", systemImage: "clock").font(.callout).foregroundStyle(.secondary)
        }.padding(20).frame(width: 640, height: 440)
    }

    private func hardware(_ snap: SystemStatusSnapshot) -> some View {
        let b = snap.battery
        return VStack(alignment: .leading, spacing: 10) {
            Text("最近一次硬件采样").font(.headline)
            LabeledContent("处理器", value: "\(snap.cpu.brand) · \(snap.cpu.logicalCores) 核")
            LabeledContent("GPU", value: snap.gpu.model ?? "—")
            LabeledContent("GPU 占用", value: snap.gpu.utilizationPercent.map(percent) ?? "—")
            LabeledContent("可用内存", value: memorySize(snap.memory.availableBytes))
            LabeledContent("可用磁盘", value: formatBytes(snap.disk.availableBytes))
            if b.present {
                Divider()
                LabeledContent(b.isCharging == true ? "充电中" : "电池", value: b.levelPercent.map(percent) ?? "—")
                LabeledContent("电池健康", value: b.healthPercent.map(percent) ?? "—")
                LabeledContent("充电循环", value: b.cycleCount.map { "\($0) 次" } ?? "—")
                if let temp = b.temperatureCelsius { LabeledContent("电池温度", value: String(format: "%.0f°C", temp)) }
            }
        }.padding(18).frame(width: 310)
    }
}

/// 与圆盘按同一采样顺序绘制，不为暂停间隔虚构数据点。
private struct NetworkTrend: View {
    let samples: [MonitorSample]
    let index: Int
    let theme: TalosTheme
    let select: (Int) -> Void

    var body: some View {
        let times = Set([0, samples.count / 2, samples.count - 1]).sorted().map(Double.init)
        let ceiling = max(2.0, samples.map { Double(max($0.network.rxBytesPerSec, $0.network.txBytesPerSec)) }.max() ?? 0)
        let selected = samples[index]
        Chart {
            ForEach(samples.indices, id: \.self) { position in
                let network = samples[position].network
                LineMark(x: .value("采样", Double(position)), y: .value("速率", Double(network.rxBytesPerSec)),
                         series: .value("方向", "下载"))
                    .foregroundStyle(theme.viz(3))
                    .lineStyle(StrokeStyle(lineWidth: 2.5, lineCap: .round, lineJoin: .round))
                LineMark(x: .value("采样", Double(position)), y: .value("速率", Double(network.txBytesPerSec)),
                         series: .value("方向", "上传"))
                    .foregroundStyle(theme.viz(2))
                    .lineStyle(StrokeStyle(lineWidth: 2, lineCap: .round, lineJoin: .round, dash: [5, 4]))
            }
            RuleMark(x: .value("选中时刻", Double(index)))
                .foregroundStyle(theme.textTertiary.opacity(0.65))
                .lineStyle(StrokeStyle(lineWidth: 1, dash: [2, 3]))
            PointMark(x: .value("采样", Double(index)), y: .value("下载", Double(selected.network.rxBytesPerSec)))
                .foregroundStyle(theme.viz(3)).symbolSize(75)
            PointMark(x: .value("采样", Double(index)), y: .value("上传", Double(selected.network.txBytesPerSec)))
                .foregroundStyle(theme.viz(2)).symbol(.diamond).symbolSize(45)
        }
        .chartXScale(domain: -0.5...(Double(samples.count) - 0.5))
        .chartYScale(domain: 0...(ceiling * 1.08), range: .plotDimension(startPadding: 5, endPadding: 0))
        .chartXAxis {
            AxisMarks(values: times) { value in
                if let x = value.as(Double.self), let position = Int(exactly: x), samples.indices.contains(position) {
                    AxisValueLabel(anchor: position == 0 ? .topLeading : position == samples.count - 1 ? .topTrailing : .top) {
                        Text(samples[position].clock).font(.caption.monospacedDigit())
                    }
                }
            }
        }
        .chartYAxis {
            AxisMarks(position: .leading, values: [0.0, ceiling / 2, ceiling]) { value in
                AxisGridLine().foregroundStyle(theme.borderDefault.opacity(0.6))
                if let bytes = value.as(Double.self) {
                    AxisValueLabel { Text(formatRate(UInt64(clamping: Int64(exactly: bytes.rounded()) ?? Int64.max))).monospacedDigit() }
                }
            }
        }
        .chartOverlay { proxy in
            GeometryReader { geo in
                if let frame = proxy.plotFrame {
                    let plot = geo[frame]
                    Rectangle().fill(.clear).contentShape(Rectangle())
                        .gesture(DragGesture(minimumDistance: 0).onChanged { input in
                            let x = min(max(0, input.location.x - plot.minX), plot.width)
                            if let position = proxy.value(atX: x, as: Double.self) {
                                select(min(max(0, Int(position.rounded())), samples.count - 1))
                            }
                        })
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .accessibilityLabel("整机网络趋势，实线下载，虚线上传")
        .accessibilityValue("\(selected.clock)，下载 \(formatRate(selected.network.rxBytesPerSec))，上传 \(formatRate(selected.network.txBytesPerSec))")
    }
}

private struct ProcessIcon: View {
    let process: MonitorSample.Process
    let size: CGFloat

    var body: some View {
        Group {
            // 旧 PID 可能已经被复用。找不到同名应用时显示中性图标。
            if let icon = InstalledArtwork.processIcon(pid: process.id, name: process.name) {
                Image(nsImage: icon).resizable().scaledToFit()
            } else {
                Image(systemName: "terminal").resizable().scaledToFit().foregroundStyle(.secondary)
            }
        }.frame(width: size, height: size).accessibilityHidden(true)
    }
}

private func percent(_ value: Double) -> String {
    value.rounded() == value ? String(format: "%.0f%%", value) : String(format: "%.1f%%", value)
}

private func memorySize(_ bytes: UInt64) -> String {
    ByteCountFormatter.string(fromByteCount: Int64(clamping: bytes), countStyle: .memory)
}

private extension MonitorMetric {
    var measure: String { self == .network ? "下载" : rawValue }
}

private extension MonitorSample {
    static let clockFormat: DateFormatter = {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.dateFormat = "HH:mm:ss"
        formatter.timeZone = .autoupdatingCurrent
        return formatter
    }()

    var clock: String { time.map(Self.clockFormat.string(from:)) ?? "—" }

    func display(_ metric: MonitorMetric) -> String {
        metric == .network ? formatRate(network.rxBytesPerSec) : percent(reading(metric))
    }
}

extension Array where Element == MonitorSample {
    func peak(for metric: MonitorMetric) -> MonitorSample? {
        // 并列峰值取最近一次，对应的榜单也必须来自同一条记录。
        reversed().max { $0.reading(metric) < $1.reading(metric) }
    }
}

/// 给显示和命中测试使用同一套角度。未采集的部分保持空白，不补零。
enum DialGeometry {
    static let start = 139.0 * Double.pi / 180
    static let step = 262.0 * Double.pi / 180 / Double(MonitorSample.capacity - 1)
    static let center = CGPoint(x: 136, y: 130)

    static func point(slot: Int, radius: CGFloat) -> CGPoint {
        let angle = start + Double(slot) * step
        return CGPoint(x: center.x + cos(angle) * radius, y: center.y + sin(angle) * radius)
    }

    static func index(at point: CGPoint, count: Int) -> Int? {
        let dx = point.x - center.x, dy = point.y - center.y
        guard (64...129).contains(hypot(dx, dy)) else { return nil }
        var angle = atan2(dy, dx) - start
        if angle < -step / 2 { angle += 2 * .pi }
        let index = Int((angle / step).rounded()) - (MonitorSample.capacity - count)
        return (0..<count).contains(index) ? index : nil
    }
}

private struct MonitorDial: View {
    let samples: [MonitorSample]
    let metric: MonitorMetric
    let index: Int
    let atPeak: Bool
    let compact: Bool
    let theme: TalosTheme
    let select: (Int) -> Void

    var body: some View {
        let sample = samples[index]
        // 保持绘制和命中使用同一组设计坐标，文字不随画布整体缩小。
        let scale: CGFloat = compact ? 216 / 272 : 1
        let limit = metric == .network ? max(1, samples.peak(for: metric)?.reading(metric) ?? 0) : 100
        ZStack {
            Canvas { context, _ in
                context.scaleBy(x: scale, y: scale)
                for slot in 0..<MonitorSample.capacity {
                    let position = slot - (MonitorSample.capacity - samples.count)
                    func segment(to radius: CGFloat, _ color: Color) {
                        var tick = Path()
                        tick.move(to: DialGeometry.point(slot: slot, radius: 72))
                        tick.addLine(to: DialGeometry.point(slot: slot, radius: radius))
                        context.stroke(tick, with: .color(color), style: StrokeStyle(lineWidth: 5, lineCap: .round))
                    }
                    segment(to: 112, .secondary.opacity(0.15))
                    guard samples.indices.contains(position) else { continue }
                    let level = min(max(samples[position].reading(metric) / limit, 0), 1)
                    let color = position == index ? theme.selectionFill : theme.viz(3).opacity(0.54 + 0.46 * level)
                    segment(to: 72 + 40 * level, color)
                    if position == index {
                        let dot = DialGeometry.point(slot: slot, radius: 121)
                        context.fill(Path(ellipseIn: CGRect(x: dot.x - 4, y: dot.y - 4, width: 8, height: 8)), with: .color(color))
                    }
                }
            }
            VStack(spacing: OrbitSpace.s4) {
                Text(metric.measure + (atPeak ? " 峰值" : "")).foregroundStyle(theme.textSecondary)
                Text(sample.display(metric))
                    .font(.system(size: metric == .network ? (compact ? 20 : 24) : (compact ? 28 : 32),
                                  weight: .semibold, design: .rounded).monospacedDigit())
                    .lineLimit(1).minimumScaleFactor(0.72)
                Text(sample.clock).monospacedDigit().foregroundStyle(theme.textSecondary)
            }.font(.system(size: TalosTheme.typeBodySm)).frame(width: compact ? 104 : 124)
            HStack {
                if samples.count > 1 { Text(samples.first?.clock ?? "—") }
                Spacer()
                Text(samples.last?.clock ?? "—")
            }.font(.system(size: TalosTheme.typeBodySm).monospacedDigit()).foregroundStyle(theme.textSecondary)
                .frame(width: 208 * scale).offset(y: 96 * scale)
        }
        .frame(width: 272 * scale, height: 248 * scale).contentShape(Rectangle())
        .gesture(DragGesture(minimumDistance: 0).onChanged { input in
            let point = CGPoint(x: input.location.x / scale, y: input.location.y / scale)
            if let position = DialGeometry.index(at: point, count: samples.count), position != index {
                select(position)
            }
        })
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(metric.measure)采样")
        .accessibilityValue("\(sample.clock)，\(sample.display(metric))，第 \(index + 1) 次，共 \(samples.count) 次")
        .accessibilityAdjustableAction { direction in
            switch direction {
            case .increment: select(index + 1)
            case .decrement: select(index - 1)
            @unknown default: break
            }
        }
    }
}
