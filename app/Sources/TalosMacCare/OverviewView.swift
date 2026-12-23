import AppKit
import IOKit
import SwiftUI

/// 用机型代替可能包含个人姓名的主机名。机型和启动宗卷名称均只读一次。
private enum DeviceInfo {
    static let model: String = {
        let service = IORegistryEntryFromPath(kIOMainPortDefault, "IODeviceTree:/product")
        guard service != 0 else { return "Mac" }
        defer { IOObjectRelease(service) }
        guard let value = IORegistryEntryCreateCFProperty(service, "product-name" as CFString, kCFAllocatorDefault, 0)?.takeRetainedValue() as? Data,
              let name = String(data: value.prefix { $0 != 0 }, encoding: .utf8),
              !name.isEmpty else { return "Mac" }
        return name.components(separatedBy: " (")[0]
    }()
    static let volume = (try? URL(fileURLWithPath: "/").resourceValues(forKeys: [.volumeNameKey]))?.volumeName ?? "启动磁盘"
}

private func ram(_ bytes: UInt64) -> String {
    ByteCountFormatter.string(fromByteCount: Int64(clamping: bytes), countStyle: .memory)
}

/// 先为设备身份、监测和 AI 摘要留出阅读空间，剩下的高度交给容量图。
private struct OverviewLayout {
    let inset, gap, header, panelInset, chartHeight, chartWidth, detailsHeight, aiWidth: CGFloat
    let compact: Bool

    init(size: CGSize) {
        let short = size.height < 652
        let pad = short ? OrbitSpace.s12 : OrbitSpace.s16
        let side = size.width < 820 ? OrbitSpace.s16 : OrbitSpace.s24
        let width = max(0, min(1000, size.width) - 2 * side)
        let deviceHeight: CGFloat = short ? 52 : 60
        let lower = min(252, max(212, (size.height * 0.36).rounded()))
        let usable = size.height - deviceHeight - side - lower - 5 * pad - 24
        compact = short
        header = deviceHeight
        inset = side
        panelInset = pad
        gap = pad
        detailsHeight = lower - 2 * pad
        aiWidth = min(312, max(232, (width * 0.35).rounded()))
        chartHeight = min(284, max(216, usable))
        chartWidth = max(0, (width - 3 * pad) * 0.49)
    }
}

struct OverviewView: View {
    @ObservedObject var state: AppState
    @State private var highlight: StorageSegment.Kind?
    private static let computer = NSImage(named: NSImage.computerName)

    var body: some View {
        GeometryReader { proxy in
            let layout = OverviewLayout(size: proxy.size)
            let t = state.theme
            ScrollView {
                VStack(alignment: .leading, spacing: layout.gap) {
                    deviceHeader(layout)
                    storage(layout)
                        .talosCard(t, padding: layout.panelInset)
                    HStack(alignment: .top, spacing: layout.gap) {
                        activity(layout)
                            .frame(maxWidth: .infinity, minHeight: layout.detailsHeight,
                                   idealHeight: layout.detailsHeight, alignment: .topLeading)
                            .talosCard(t, padding: layout.panelInset)
                        OverviewAiHealthCard(state: state, store: state.aiEcosystem)
                            .frame(maxWidth: .infinity, minHeight: layout.detailsHeight,
                                   idealHeight: layout.detailsHeight, alignment: .topLeading)
                            .talosCard(t, padding: layout.panelInset)
                            .frame(width: layout.aiWidth)
                    }
                }
                .foregroundStyle(t.textPrimary)
                .padding(.horizontal, layout.inset)
                .padding(.bottom, layout.inset)
                .frame(maxWidth: 1000)
                .frame(maxWidth: .infinity)
            }
        }
    }

    private func deviceHeader(_ layout: OverviewLayout) -> some View {
        HStack(spacing: OrbitSpace.s12) {
            OperationIcon(image: Self.computer, fallback: "desktopcomputer", size: 44, theme: state.theme)
            VStack(alignment: .leading, spacing: OrbitSpace.s4) {
                Text(DeviceInfo.model).font(.system(size: TalosTheme.typeTitleMd, weight: .semibold))
                Group {
                    if let snap = state.status {
                        Text("\(snap.cpu.brand) · \(ram(snap.memory.totalBytes)) · \(snap.osVersion)")
                    } else {
                        Text(state.isWatchingStatus ? "正在连接监测引擎…" : "实时监测未开启")
                    }
                }
                .font(.body).foregroundStyle(state.theme.textSecondary)
            }
            Spacer(minLength: OrbitSpace.s12)
            OrbitBlackHole(dark: state.isDarkMode)
                .frame(width: layout.header * 2, height: layout.header)
        }
    }

    private func storage(_ layout: OverviewLayout) -> some View {
        let disk = state.status?.disk
        let t = state.theme
        return VStack(alignment: .leading, spacing: layout.gap) {
            HStack(spacing: OrbitSpace.s12) {
                Text(disk?.mountPoint == "/" ? DeviceInfo.volume : "本机磁盘")
                    .font(.system(size: TalosTheme.typeTitleMd, weight: .semibold))
                    .lineLimit(1).truncationMode(.middle)
                if let disk, disk.totalBytes > 0 {
                    Text("共 \(formatBytes(disk.totalBytes))")
                        .monospacedDigit().foregroundStyle(t.textSecondary)
                }
                Spacer(minLength: 0)
                Button { state.openInsight(.growth) } label: {
                    Label("存储体检", systemImage: "chart.xyaxis.line")
                }
                .buttonStyle(.link).help("查看增长趋势、会话分析、重复文件与保护范围")
                pageLink(.disk(.sunburst), title: "磁盘地图")
            }
            .frame(minHeight: 24)
            if let disk, disk.totalBytes > 0 {
                let segments = StorageSegment.distribution(disk: disk, apps: state.installedApps, plan: state.cleanPlan)
                HStack(spacing: layout.gap) {
                    StorageRing(segments: segments, highlight: $highlight) { state.selectedPage = $0 }
                        .frame(width: layout.chartWidth, height: layout.chartHeight)
                    VStack(spacing: OrbitSpace.s8) {
                        VStack(spacing: 0) {
                            ForEach(segments.reversed()) { segment in
                                storageRow(segment, compact: layout.compact)
                            }
                        }
                        .help("应用与缓存按扫描结果估算，其他已用为扣除已统计项目后的容量。")
                        Divider()
                        selectedCaches
                    }
                    .frame(maxWidth: .infinity)
                }
                .onChange(of: segments.map(\.id)) { _, _ in highlight = nil }
            } else {
                VStack(spacing: OrbitSpace.s12) {
                    Label("尚未获取磁盘容量", systemImage: "internaldrive")
                    if state.isWatchingStatus {
                        ProgressView().controlSize(.small)
                    } else {
                        Button("恢复监测") { state.startLiveMonitor() }
                    }
                }.frame(maxWidth: .infinity, minHeight: layout.chartHeight)
            }
        }
    }

    @ViewBuilder private func storageRow(_ segment: StorageSegment, compact: Bool) -> some View {
        let selected = highlight == segment.id
        let t = state.theme
        let row = HStack(spacing: OrbitSpace.s12) {
            Circle().fill(segment.id.color.gradient).frame(width: 12, height: 12)
            Text(segment.id.rawValue)
            Spacer()
            Text(formatBytes(segment.bytes)).monospacedDigit().fontWeight(.medium)
            Image(systemName: "chevron.right").font(.callout)
                .foregroundStyle(selected ? t.selectionInk : t.textSecondary)
                .opacity(segment.id.page == nil ? 0 : 1)
        }
        .font(.system(size: TalosTheme.typeBodyMd))
        .padding(.horizontal, OrbitSpace.s12)
        .frame(minHeight: compact ? TalosTheme.controlSm : 40)
        .contentShape(Rectangle())
        .foregroundStyle(selected ? t.selectionInk : t.textPrimary)
        .background(selected ? t.selectionFill : .clear, in: RoundedRectangle(cornerRadius: TalosTheme.radiusControl))
        .onHover { inside in
            if inside { highlight = segment.id }
            else if highlight == segment.id { highlight = nil }
        }
        if let page = segment.id.page {
            Button { state.selectedPage = page } label: { row }.buttonStyle(.plain)
        } else { row }
    }

    private var selectedCaches: some View {
        let t = state.theme
        let items = state.cleanPlan?.items.filter { !$0.protected && state.selectedCleanIds.contains($0.id) } ?? []
        let bytes = items.reduce(UInt64(0)) { $0 + $1.bytes }
        return HStack(spacing: OrbitSpace.s12) {
            if state.isScanningClean {
                ProgressView().controlSize(.small)
                Text("正在扫描缓存…").foregroundStyle(t.textSecondary)
                Spacer()
            } else if state.cleanPlan == nil {
                Text("缓存尚未统计").foregroundStyle(t.textSecondary)
                Spacer()
                Button("扫描缓存") { state.scanClean() }
                    .buttonStyle(OrbitPrimaryButton(theme: t)).disabled(state.isExecutingMutation)
            } else if items.isEmpty {
                Text("未选清理项").foregroundStyle(t.textSecondary)
                Spacer()
                Button("查看缓存") { state.selectedPage = .clean }
                    .buttonStyle(OrbitPrimaryButton(theme: t))
            } else {
                VStack(alignment: .leading, spacing: OrbitSpace.s4) {
                    Text("已选缓存 · \(items.count) 项").font(.callout).foregroundStyle(t.textSecondary)
                    Text(formatBytes(bytes))
                        .font(.system(size: TalosTheme.typeTitleLg, weight: .semibold, design: .rounded).monospacedDigit())
                }
                Spacer(minLength: 0)
                Button("核对清理…") { state.openCleanConfirm() }
                    .buttonStyle(OrbitPrimaryButton(theme: t)).fixedSize()
                    .disabled(state.isExecutingMutation || state.gateStatus?.locked == true)
                    .help("查看勾选明细和清理影响，确认后移入废纸篓")
            }
        }
        .padding(.horizontal, OrbitSpace.s12)
        .frame(minHeight: 48)
    }

    private func pageLink(_ page: SidebarPage, title: String) -> some View {
        Button {
            if page == .monitor && state.monitorMetric == .network { state.monitorMetric = .cpu }
            state.selectedPage = page
        } label: {
            HStack(spacing: OrbitSpace.s4) {
                Text(title)
                Image(systemName: "chevron.right")
            }
        }.buttonStyle(.link).fixedSize()
    }

    private func activity(_ layout: OverviewLayout) -> some View {
        let t = state.theme
        return VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: OrbitSpace.s8) {
                Text("系统活动").font(.headline)
                if !state.isWatchingStatus {
                    Button { state.startLiveMonitor() } label: {
                        Label("已暂停 · 恢复", systemImage: "play.circle")
                    }.buttonStyle(.link).help("已暂停，显示上次采样")
                } else if let snap = state.status {
                    if snap.highCpuAlert {
                        Label("CPU 高负载", systemImage: "flame.fill").foregroundStyle(t.attention)
                    } else {
                        Label("实时", systemImage: "waveform.path.ecg").foregroundStyle(t.textSecondary)
                    }
                }
                Spacer(minLength: 0)
                pageLink(.monitor, title: "查看进程")
            }.font(.callout)
            if let snap = state.status {
                Spacer(minLength: OrbitSpace.s8)
                HStack(spacing: layout.gap) {
                    let peak = state.cpuHistory.max() ?? snap.cpu.usagePercent
                    dial("CPU", snap.cpu.usagePercent, t.viz(3), "cpu", String(format: "峰值 %.0f%%", peak), .cpu)
                    dial("内存", snap.memory.usagePercent, t.viz(1), "memorychip",
                         "\(ram(snap.memory.usedBytes)) / \(ram(snap.memory.totalBytes))", .memory)
                }
                Spacer(minLength: OrbitSpace.s8)
                HStack(spacing: layout.gap) {
                    dial("GPU", snap.gpu.utilizationPercent, t.viz(4), "square.3.layers.3d",
                         snap.gpu.model ?? "图形处理器", nil)
                    if snap.battery.present {
                        let health = snap.battery.healthPercent.map { String(format: "健康度 %.0f%%", $0) } ?? "无健康数据"
                        dial(snap.battery.isCharging == true ? "充电中" : "电池", snap.battery.levelPercent, t.viz(2),
                             "battery.75percent", health, nil)
                    }
                }
                Spacer(minLength: OrbitSpace.s8)
                network(snap.network)
            } else {
                Spacer()
                Text(state.isWatchingStatus ? "正在采样…" : "监测已暂停")
                    .font(.body).foregroundStyle(t.textSecondary)
                Spacer()
            }
        }
    }

    private func dial(_ name: String, _ percent: Double?, _ color: Color, _ icon: String,
                      _ note: String, _ metric: MonitorMetric?) -> some View {
        let fraction = min(max(0, (percent ?? 0) / 100), 1)
        let label = HStack(spacing: OrbitSpace.s12) {
            ZStack {
                Circle().stroke(state.theme.borderSubtle, lineWidth: 4)
                if fraction > 0 {
                    Circle().trim(from: 0, to: fraction)
                        .stroke(color, style: StrokeStyle(lineWidth: 4, lineCap: .round))
                        .rotationEffect(.degrees(-90))
                }
                Image(systemName: icon).font(.system(size: TalosTheme.iconCompact, weight: .medium))
                    .foregroundStyle(state.theme.textSecondary)
            }.frame(width: 40, height: 40)
            VStack(alignment: .leading, spacing: OrbitSpace.s4) {
                HStack(alignment: .firstTextBaseline, spacing: OrbitSpace.s8) {
                    Text(name).font(.body)
                    Text(percent.map { String(format: "%.0f%%", $0) } ?? "—")
                        .font(.system(size: TalosTheme.typeTitleSm, weight: .semibold, design: .rounded).monospacedDigit())
                }
                Text(note).font(.callout).foregroundStyle(state.theme.textSecondary)
                    .lineLimit(1).truncationMode(.middle)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
        return Group {
            if let metric {
                Button {
                    state.monitorMetric = metric
                    state.selectedPage = .monitor
                } label: { label }.buttonStyle(.plain).help("\(note) · 查看\(name)历史与进程")
            } else { label.help(note) }
        }
    }

    private func network(_ network: NetworkMetric) -> some View {
        Button {
            state.monitorMetric = .network
            state.selectedPage = .monitor
        } label: {
            HStack(spacing: OrbitSpace.s12) {
                Label("网络", systemImage: "network")
                Spacer(minLength: 0)
                Label(formatRate(network.rxBytesPerSec), systemImage: "arrow.down")
                Label(formatRate(network.txBytesPerSec), systemImage: "arrow.up")
                Image(systemName: "chevron.right")
            }
            .font(.callout.monospacedDigit()).foregroundStyle(state.theme.textSecondary)
            .frame(minHeight: TalosTheme.controlSm).contentShape(Rectangle())
        }
        .buttonStyle(.plain).help("查看网络监测")
    }
}
