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

struct OverviewView: View {
    @ObservedObject var state: AppState
    @State private var highlight: StorageSegment.Kind?
    private static let computer = NSImage(named: NSImage.computerName)

    var body: some View {
        GeometryReader { proxy in
            let compact = proxy.size.height < 650 || proxy.size.width < 800
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    deviceHeader(compact: compact)
                    Divider()
                    if let disk = state.status?.disk, disk.totalBytes > 0 {
                        storage(disk, compact: compact)
                    } else {
                        VStack(spacing: 16) {
                            Label("尚未获取磁盘容量", systemImage: "internaldrive")
                            if state.isWatchingStatus {
                                ProgressView().controlSize(.small)
                            } else {
                                Button("恢复监测") { state.startLiveMonitor() }
                            }
                        }.frame(maxWidth: .infinity, minHeight: 230)
                    }
                    Divider()
                    OverviewAiHealthCard(state: state, store: state.aiEcosystem)
                    Divider()
                    activity(compact: compact)
                    Divider()
                    footer
                }
                .padding(.horizontal, compact ? 24 : 32)
                .padding(.bottom, 16)
                .frame(maxWidth: 1000)
                .frame(maxWidth: .infinity)
            }
        }
    }

    private func deviceHeader(compact: Bool) -> some View {
        HStack(spacing: 14) {
            if let icon = Self.computer {
                Image(nsImage: icon).resizable().interpolation(.high).scaledToFit()
                    .frame(width: 65, height: 65).accessibilityHidden(true)
            }
            VStack(alignment: .leading, spacing: 5) {
                Text(DeviceInfo.model).font(.system(size: 23, weight: .semibold))
                if let snap = state.status {
                    Text("\(snap.cpu.brand)  ·  \(ram(snap.memory.totalBytes))  ·  \(snap.osVersion)")
                        .foregroundStyle(.secondary)
                } else {
                    Text(state.isWatchingStatus ? "正在连接监测引擎…" : "实时监测未开启").foregroundStyle(.secondary)
                }
            }
            Spacer(minLength: 12)
            OrbitBlackHole(dark: state.isDarkMode)
                .frame(width: compact ? 188 : 216, height: compact ? 94 : 108)
        }.frame(height: compact ? 94 : 108)
    }

    private func storage(_ disk: DiskMetric, compact: Bool) -> some View {
        let segments = StorageSegment.distribution(disk: disk, apps: state.installedApps, plan: state.cleanPlan)
        let width: CGFloat = compact ? 268 : 316
        return VStack(alignment: .leading, spacing: 0) {
            HStack {
                Label(disk.mountPoint == "/" ? DeviceInfo.volume : "本机磁盘", systemImage: "internaldrive").font(.headline)
                Text(formatBytes(disk.totalBytes)).foregroundStyle(.secondary)
                Spacer()
                pageLink(.disk(.sunburst), title: "磁盘地图")
            }
            .padding(.top, compact ? 14 : 20)
            HStack(spacing: compact ? 20 : 32) {
                StorageRing(segments: segments, highlight: $highlight) { state.selectedPage = $0 }
                    .frame(width: width, height: width * 0.85)
                VStack(spacing: 10) {
                    VStack(spacing: 0) {
                        ForEach(segments.reversed()) { segment in
                            if segment.id != segments.last?.id {
                                Divider().padding(.leading, 20)
                            }
                            storageRow(segment, selected: highlight == segment.id)
                        }
                    }
                    .help("应用与缓存为扫描估算值，其他已用为扣除已统计项目后的容量。")
                    selectedCaches
                }
                .frame(maxWidth: .infinity)
            }
            .frame(minHeight: compact ? 237 : 283)
            .onChange(of: segments.map(\.id)) { _, _ in highlight = nil }
        }
    }

    @ViewBuilder
    private func storageRow(_ segment: StorageSegment, selected: Bool) -> some View {
        let row = HStack(spacing: 10) {
            Circle().fill(segment.id.color.gradient).frame(width: 10, height: 10)
            Text(segment.id.rawValue)
            Spacer()
            Text(formatBytes(segment.bytes)).monospacedDigit().fontWeight(.medium)
            Image(systemName: "chevron.right").font(.caption.weight(.semibold)).foregroundStyle(.tertiary)
                .opacity(segment.id.page == nil ? 0 : 1)
        }
        .padding(.horizontal, 6).frame(minHeight: 39).contentShape(Rectangle())
        .background(selected ? segment.id.color.opacity(0.12) : .clear, in: RoundedRectangle(cornerRadius: 8))
        .onHover { inside in
            if inside { highlight = segment.id }
            else if highlight == segment.id { highlight = nil }
        }
        if let page = segment.id.page {
            Button { state.selectedPage = page } label: { row }.buttonStyle(.plain)
        } else { row }
    }

    private var selectedCaches: some View {
        let items = state.cleanPlan?.items.filter { !$0.protected && state.selectedCleanIds.contains($0.id) } ?? []
        let bytes = items.reduce(UInt64(0)) { $0 + $1.bytes }
        return HStack(spacing: 9) {
            Image(systemName: "checklist").foregroundStyle(Color.accentColor)
            if state.isScanningClean {
                Text("正在扫描缓存和日志…").foregroundStyle(.secondary)
                Spacer()
                ProgressView().controlSize(.small)
            } else if state.cleanPlan == nil {
                Text("缓存尚未统计").foregroundStyle(.secondary)
                Spacer()
                Button("扫描缓存") { state.scanClean() }.disabled(state.isExecutingMutation)
            } else if items.isEmpty {
                Text("未选清理项").foregroundStyle(.secondary)
                Spacer()
                Button("查看缓存") { state.selectedPage = .clean }
            } else {
                Text("已选 \(items.count) 项，\(formatBytes(bytes))").monospacedDigit().fontWeight(.medium)
                Spacer()
                Button("核对所选…") { state.openCleanConfirm() }
                    .buttonStyle(.borderedProminent)
                    .disabled(state.isExecutingMutation || state.gateStatus?.locked == true)
                    .help("先查看勾选明细和清理影响，确认后才会移入废纸篓")
            }
        }
        .padding(.vertical, 8)
    }

    private func pageLink(_ page: SidebarPage, title: String) -> some View {
        Button { state.selectedPage = page } label: {
            HStack(spacing: 6) {
                Text(title)
                Image(systemName: "chevron.right").font(.caption.weight(.semibold))
            }
        }.buttonStyle(.link)
    }

    private func activity(compact: Bool) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text("系统活动").font(.headline)
                if !state.isWatchingStatus {
                    Button { state.startLiveMonitor() } label: {
                        Label("已暂停 · 恢复监测", systemImage: "play.circle")
                    }.buttonStyle(.link).help("目前显示最近一次采样")
                } else if let snap = state.status {
                    if snap.highCpuAlert {
                        Label("CPU 高负载", systemImage: "flame.fill").foregroundStyle(state.theme.attention)
                    } else {
                        HStack(spacing: 5) {
                            Circle().fill(.green).frame(width: 6, height: 6)
                            Text("实时").font(.callout).foregroundStyle(.secondary)
                        }
                    }
                }
                Spacer()
                pageLink(.monitor, title: "查看进程")
            }.padding(.top, compact ? 14 : 18)
            if let snap = state.status {
                HStack(spacing: compact ? 12 : 18) {
                    let peak = state.cpuHistory.max() ?? snap.cpu.usagePercent
                    dial("CPU", snap.cpu.usagePercent, .blue, "cpu", String(format: "峰值 %.0f%%", peak), .cpu)
                    dial("内存", snap.memory.usagePercent, .purple, "memorychip",
                         "\(ram(snap.memory.usedBytes)) / \(ram(snap.memory.totalBytes))", .memory)
                    dial("GPU", snap.gpu.utilizationPercent, .orange, "square.3.layers.3d",
                         snap.gpu.model ?? "图形处理器", nil)
                    if snap.battery.present {
                        let health = snap.battery.healthPercent.map { String(format: "健康度 %.0f%%", $0) } ?? "无健康数据"
                        dial(snap.battery.isCharging == true ? "充电中" : "电池", snap.battery.levelPercent, .green,
                             "battery.75percent", health, nil)
                    }
                }
                .padding(.top, compact ? 16 : 24).padding(.bottom, compact ? 18 : 26)
            }
        }
    }

    private func dial(_ name: String, _ percent: Double?, _ color: Color, _ icon: String,
                      _ note: String, _ metric: MonitorMetric?) -> some View {
        let fraction = min(max(0, (percent ?? 0) / 100), 1)
        let label = HStack(spacing: 12) {
            ZStack {
                Circle().stroke(Color.secondary.opacity(0.16), lineWidth: 6.5)
                if fraction > 0 {
                    Circle().trim(from: 0, to: fraction)
                        .stroke(AngularGradient(colors: [color.opacity(0.67), color], center: .center,
                                                startAngle: .zero, endAngle: .degrees(360 * fraction)),
                                style: StrokeStyle(lineWidth: 6.5, lineCap: .round))
                        .rotationEffect(.degrees(-90))
                }
                Image(systemName: icon).symbolRenderingMode(.hierarchical)
                    .font(.system(size: 19, weight: .medium)).foregroundStyle(color)
            }.frame(width: 52, height: 52)
            VStack(alignment: .leading, spacing: 2) {
                Text(name).font(.callout).foregroundStyle(.secondary)
                Text(percent.map { String(format: "%.0f%%", $0) } ?? "—")
                    .font(.system(size: 19, weight: .semibold, design: .rounded).monospacedDigit())
                Text(note).font(.caption).foregroundStyle(.secondary).lineLimit(2)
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
                } label: { label }.buttonStyle(.plain).help("查看\(name)历史与进程")
            } else { label.help(note) }
        }
    }

    private var footer: some View {
        HStack {
            Button { state.selectedPage = .ai } label: {
                Image(systemName: "lock.shield").foregroundStyle(.green)
                Text(state.aiAudit.map { "已排除 \(formatBytes($0.protectedBytes)) 的 AI 资产" } ?? "查看 AI 资产保护范围")
            }
            Spacer()
            Button { state.openInsight(.growth) } label: {
                Label("存储体检", systemImage: "chart.xyaxis.line")
            }.help("查看增长趋势、会话分析、重复文件与保护范围")
            Spacer()
            if let network = state.status?.network {
                Button {
                    state.monitorMetric = .network
                    state.selectedPage = .monitor
                } label: {
                    HStack(spacing: 8) {
                        Image(systemName: "arrow.down").foregroundStyle(Color.accentColor)
                        Text(formatRate(network.rxBytesPerSec))
                        Image(systemName: "arrow.up").foregroundStyle(Color.accentColor).padding(.leading, 8)
                        Text(formatRate(network.txBytesPerSec))
                    }.monospacedDigit()
                }.help("查看网络监测")
            }
        }.font(.callout).foregroundStyle(.secondary).buttonStyle(.plain).padding(.top, 14)
    }
}
