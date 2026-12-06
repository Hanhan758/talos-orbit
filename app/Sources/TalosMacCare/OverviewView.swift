import SwiftUI

struct OverviewView: View {
    @ObservedObject var state: AppState

    var body: some View {
        let t = state.theme
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                if let snap = state.status {
                    // 1. 驾驶舱头部：TalosBall 原生多状态 + 一键智能体检
                    HStack(spacing: 18) {
                        let em = state.isExecutingMutation ? "32" : (snap.highCpuAlert ? "17" : (state.isScanningClean || state.isScanningArtifacts ? "40" : "02"))
                        TalosBallWebView(isDark: state.isDarkMode, emotion: em, active: true).frame(width: 96, height: 96)

                        VStack(alignment: .leading, spacing: 4) {
                            HStack(spacing: 8) {
                                Text(snap.hostName).font(.system(size: TalosTheme.typeHeadlineMd, weight: .bold)).foregroundStyle(t.textPrimary)
                                if snap.highCpuAlert {
                                    Label("高负载", systemImage: "flame.fill").font(.caption2.weight(.semibold))
                                        .padding(.horizontal, 8).padding(.vertical, 3).background(t.attentionSurface).foregroundStyle(t.attention).clipShape(Capsule())
                                }
                            }
                            Text("\(snap.cpu.brand) · \(snap.cpu.logicalCores) 核 · 磁盘余 \(formatBytes(snap.disk.availableBytes))")
                                .font(.system(size: TalosTheme.typeBodySm)).foregroundStyle(t.textSecondary)
                        }
                        Spacer()

                        if let cp = state.cleanPlan {
                            quickPill("缓存 \(formatBytes(cp.totalBytes))", color: Color(hex: 0xC86BFA), theme: t) { state.selectedPage = .clean }
                        }
                        if let ap = state.artifactsPlan, ap.totalBytes > 0 {
                            quickPill("产物 \(formatBytes(ap.totalBytes))", color: Color(hex: 0xF7C948), theme: t) { state.selectedPage = .disk; state.diskMode = .artifacts }
                        }
                        Button { state.runSmartCheckup() } label: {
                            Label(state.isScanningClean || state.isScanningArtifacts ? "体检中..." : "一键智能体检", systemImage: "sparkles")
                        }
                        .buttonStyle(.borderedProminent).disabled(state.isScanningClean || state.isScanningArtifacts)
                    }
                    .talosCard(t, padding: 16, radius: 18)

                    // 2. 四联 Sensei 半圆弧形刻度表盘
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 195), spacing: 14)], spacing: 14) {
                        SenseiArcGauge(value: snap.cpu.usagePercent / 100, title: "CPU", displayValue: String(format: "%.0f%%", snap.cpu.usagePercent), subtitle: "负载 \(String(format: "%.2f / %.2f", snap.cpu.loadAvg1m, snap.cpu.loadAvg5m))", accentColor: t.accent, theme: t)
                        SenseiArcGauge(value: (snap.gpu.utilizationPercent ?? 0) / 100, title: "GPU", displayValue: snap.gpu.utilizationPercent.map { "\(Int($0))%" } ?? "--", subtitle: snap.gpu.model ?? "Apple GPU", accentColor: Color(hex: 0xFF8A5B), theme: t)
                        SenseiArcGauge(value: snap.memory.usagePercent / 100, title: "内存", displayValue: String(format: "%.0f%%", snap.memory.usagePercent), subtitle: "\(formatBytes(snap.memory.usedBytes)) / \(formatBytes(snap.memory.totalBytes))", accentColor: Color(hex: 0x2EC4B6), theme: t)

                        let bSub = [snap.battery.healthPercent.map { String(format: "健康 %.0f%%", $0) }, snap.battery.cycleCount.map { "\($0)次循环" }, snap.battery.temperatureCelsius.map { String(format: "%.0f°C", $0) }].compactMap { $0 }.joined(separator: " · ")
                        SenseiArcGauge(
                            value: snap.battery.present ? (snap.battery.levelPercent ?? 0) / 100 : snap.disk.usagePercent / 100,
                            title: snap.battery.present ? (snap.battery.isCharging == true ? "充电中" : "电池") : "磁盘",
                            displayValue: snap.battery.present ? (snap.battery.levelPercent.map { "\(Int($0))%" } ?? "--") : String(format: "%.0f%%", snap.disk.usagePercent),
                            subtitle: snap.battery.present ? (bSub.isEmpty ? "健康正常" : bSub) : "余 \(formatBytes(snap.disk.availableBytes))",
                            accentColor: Color(hex: 0xF7C948), theme: t
                        )
                    }

                    // 3. 三路平滑示波器
                    HStack(spacing: 14) {
                        oscCard("CPU 示波", String(format: "%.1f%%", snap.cpu.usagePercent), padded(state.cpuHistory, snap.cpu.usagePercent), nil, 100, t.accent, t)
                        oscCard("内存示波", formatBytes(snap.memory.usedBytes), padded(state.memHistory, snap.memory.usagePercent), nil, 100, Color(hex: 0x2EC4B6), t)
                        let netMax = max((state.rxHistory + state.txHistory).max() ?? 100, 64)
                        oscCard("网络吞吐", "↓ \(formatRate(snap.network.rxBytesPerSec))", padded(state.rxHistory, Double(snap.network.rxBytesPerSec) / 1024), padded(state.txHistory, Double(snap.network.txBytesPerSec) / 1024), netMax, Color(hex: 0xC86BFA), t)
                    }

                    // 4. Top 8 多彩进程圆环矩阵
                    VStack(alignment: .leading, spacing: 12) {
                        HStack {
                            Text("活跃进程圆环矩阵").font(.system(size: TalosTheme.typeTitleSm, weight: .semibold)).foregroundStyle(t.textPrimary)
                            Spacer()
                            Picker("", selection: $state.processSortByCPU) { Text("CPU").tag(true); Text("内存").tag(false) }
                                .pickerStyle(.segmented).frame(width: 120)
                        }
                        let list = Array((state.processSortByCPU ? snap.topCpuProcesses : snap.topMemoryProcesses).prefix(8))
                        let maxV = state.processSortByCPU ? max(list.map(\.cpuPercent).max() ?? 100, 10) : max(Double(list.map(\.memoryBytes).max() ?? 1), 1)
                        LazyVGrid(columns: [GridItem(.adaptive(minimum: 205), spacing: 12)], spacing: 12) {
                            ForEach(Array(list.enumerated()), id: \.element.id) { idx, proc in
                                let ratio = min(max((state.processSortByCPU ? proc.cpuPercent : Double(proc.memoryBytes)) / maxV, 0.08), 1)
                                HStack(spacing: 12) {
                                    CircularGaugeRing(value: ratio, primaryColor: TalosTheme.richPalette[idx % TalosTheme.richPalette.count], lineWidth: 5, centerTitle: state.processSortByCPU ? String(format: "%.0f%%", proc.cpuPercent) : compactMB(proc.memoryBytes), theme: t).frame(width: 48, height: 48)
                                    VStack(alignment: .leading, spacing: 3) {
                                        Text(proc.name).font(.system(size: TalosTheme.typeBodyMd, weight: .semibold)).foregroundStyle(t.textPrimary).lineLimit(1)
                                        Text("PID \(proc.pid) · \(formatBytes(proc.memoryBytes))").font(.system(size: TalosTheme.typeLabelSm).monospacedDigit()).foregroundStyle(t.textTertiary).lineLimit(1)
                                    }
                                    Spacer(minLength: 0)
                                }
                                .padding(12).background(t.sunken).clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                                .help("\(proc.name) (PID \(proc.pid))\nCPU: \(String(format: "%.1f%%", proc.cpuPercent)) · 内存: \(formatBytes(proc.memoryBytes))")
                            }
                        }
                    }
                    .talosCard(t)
                } else {
                    TalosBallLoadingView(title: "正在连接 Rust 实时遥测引擎...", isDark: state.isDarkMode, emotion: "05", active: true, ballSize: 156, accent: t.accent, theme: t)
                        .frame(maxWidth: .infinity, minHeight: 420)
                }
            }.padding(22)
        }
    }

    private func quickPill(_ title: String, color: Color, theme t: TalosTheme, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 6) {
                Circle().fill(color).frame(width: 8, height: 8)
                Text(title).font(.system(size: TalosTheme.typeLabelSm, weight: .semibold).monospacedDigit())
            }.padding(.horizontal, 10).padding(.vertical, 6).background(t.sunken).clipShape(Capsule())
        }.buttonStyle(.plain)
    }

    private func oscCard(_ title: String, _ value: String, _ s1: [Double], _ s2: [Double]?, _ maxV: Double, _ color: Color, _ t: TalosTheme) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text(title).font(.system(size: TalosTheme.typeLabelSm, weight: .semibold)).foregroundStyle(t.textSecondary)
                Spacer()
                Text(value).font(.system(size: TalosTheme.typeBodyMd, weight: .bold).monospacedDigit()).foregroundStyle(t.textPrimary).contentTransition(.numericText())
            }
            RealtimeAreaChart(series: s1, secondarySeries: s2, maxValue: maxV, primaryColor: color, theme: t).frame(height: 62)
        }.talosCard(t, padding: 14)
    }

    private func padded(_ raw: [Double], _ fb: Double) -> [Double] { raw.count >= 2 ? raw : [fb, fb] }
    private func compactMB(_ b: UInt64) -> String { let g = Double(b) / 1_073_741_824; return g >= 1 ? String(format: "%.1fG", g) : String(format: "%.0fM", Double(b) / 1_048_576) }
}
