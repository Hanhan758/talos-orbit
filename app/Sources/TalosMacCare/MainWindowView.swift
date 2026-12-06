import AppKit
import SwiftUI

struct MainWindowView: View {
    @ObservedObject var state: AppState
    @State private var hoveredNav: SidebarPage?

    private let navPalette: [SidebarPage: Color] = [
        .cockpit: Color(hex: 0x38B6FF),
        .clean: Color(hex: 0xC86BFA),
        .disk: Color(hex: 0x2EC4B6),
        .apps: Color(hex: 0xFF8A4C),
        .settings: Color(hex: 0x748FFC),
    ]

    var body: some View {
        let t = state.theme
        NavigationSplitView {
            VStack(spacing: 0) {
                // 顶部品牌识别区
                HStack(spacing: 12) {
                    Image(nsImage: state.selectedIconVariant.appIconImage ?? NSApp.applicationIconImage)
                        .resizable()
                        .interpolation(.high)
                        .frame(width: 34, height: 34)
                        .clipShape(RoundedRectangle(cornerRadius: 9, style: .continuous))
                    VStack(alignment: .leading, spacing: 2) {
                        HStack(spacing: 6) {
                            Text("TALOS Orbit")
                                .font(.system(size: TalosTheme.typeTitleSm, weight: .bold))
                                .foregroundStyle(t.textPrimary)
                            Circle()
                                .fill(state.isWatchingStatus ? Color(hex: 0x52D17A) : t.textTertiary)
                                .frame(width: 7, height: 7)
                                .help(state.isWatchingStatus ? "实时遥测运行中" : "实时遥测已暂停")
                        }
                        Text("v2.2 · Rust 常驻")
                            .font(.system(size: TalosTheme.typeLabelSm, weight: .medium))
                            .foregroundStyle(t.textTertiary)
                    }
                    Spacer()
                }
                .padding(.horizontal, 16)
                .padding(.top, 18)
                .padding(.bottom, 16)

                // 主导航列表
                VStack(spacing: 6) {
                    ForEach(SidebarPage.primaryPages) { page in
                        sidebarRow(page: page, theme: t)
                    }
                }
                .padding(.horizontal, 12)

                Spacer(minLength: 0)

                // 后台执行环形进度胶囊
                if state.isExecutingMutation {
                    let ratio = state.activeProgress.map { Double($0.completed) / Double(max($0.total, 1)) } ?? 0.1
                    HStack(spacing: 10) {
                        CircularGaugeRing(value: ratio, primaryColor: t.accent, lineWidth: 4, centerTitle: "\(Int(ratio * 100))%", theme: t)
                            .frame(width: 38, height: 38)
                        VStack(alignment: .leading, spacing: 2) {
                            Text("执行中").font(.system(size: TalosTheme.typeLabelMd, weight: .semibold)).foregroundStyle(t.textPrimary)
                            Text(state.activeProgress?.currentTitle ?? "处理中...").font(.system(size: TalosTheme.typeLabelSm)).foregroundStyle(t.textTertiary).lineLimit(1)
                        }
                        Spacer()
                        Button("停") { state.cancelActiveMutation() }
                            .buttonStyle(.borderless)
                            .font(.system(size: TalosTheme.typeLabelSm, weight: .bold))
                            .foregroundStyle(t.attention)
                    }
                    .padding(10)
                    .background(t.raised)
                    .clipShape(RoundedRectangle(cornerRadius: TalosTheme.radiusControl, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: TalosTheme.radiusControl, style: .continuous).stroke(t.borderCurrent, lineWidth: 1))
                    .padding(.horizontal, 12)
                    .padding(.bottom, 10)
                }

                Divider().opacity(0.35).padding(.horizontal, 12)

                // 底部固定区：设置入口 + 快捷明暗切换
                HStack(spacing: 8) {
                    sidebarRow(page: .settings, theme: t)

                    Button {
                        withAnimation(.easeInOut(duration: 0.2)) {
                            state.isDarkMode.toggle()
                        }
                    } label: {
                        Image(systemName: state.isDarkMode ? "moon.fill" : "sun.max.fill")
                            .font(.system(size: 15, weight: .semibold))
                            .foregroundStyle(state.isDarkMode ? Color(hex: 0xF7C948) : Color(hex: 0xFF8A4C))
                            .frame(width: TalosTheme.controlMd, height: TalosTheme.controlMd)
                            .background(t.raised.opacity(0.75))
                            .clipShape(RoundedRectangle(cornerRadius: TalosTheme.radiusControl, style: .continuous))
                            .overlay(RoundedRectangle(cornerRadius: TalosTheme.radiusControl, style: .continuous).stroke(t.borderSubtle, lineWidth: 1))
                    }
                    .buttonStyle(.plain)
                    .help(state.isDarkMode ? "切换为浅色主题" : "切换为深色主题")
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 12)
            }
            .navigationSplitViewColumnWidth(min: 228, ideal: 244, max: 268)
        } detail: {
            VStack(spacing: 0) {
                if let gate = state.gateStatus, gate.locked {
                    HStack(spacing: 8) {
                        Image(systemName: "lock.trianglebadge.exclamationmark.fill").foregroundStyle(t.attention)
                        Text(gate.reason ?? "存在未结算修改占用，仅开放只读功能。").font(.system(size: TalosTheme.typeLabelSm)).foregroundStyle(t.textPrimary)
                        Spacer()
                    }
                    .padding(.horizontal, 20).padding(.vertical, 8).background(t.attentionSurface)
                }

                if let err = state.bannerError {
                    HStack(spacing: 8) {
                        Image(systemName: "exclamationmark.circle.fill").foregroundStyle(t.attention)
                        Text(err).font(.system(size: TalosTheme.typeLabelSm)).foregroundStyle(t.textPrimary).lineLimit(2)
                        Spacer()
                        Button("关闭") { state.bannerError = nil }.buttonStyle(.borderless).font(.system(size: TalosTheme.typeLabelSm))
                    }
                    .padding(.horizontal, 20).padding(.vertical, 8).background(t.raised)
                }

                if let toast = state.toastMessage {
                    HStack(spacing: 8) {
                        Image(systemName: "checkmark.circle.fill").foregroundStyle(Color(hex: 0x2EC4B6))
                        Text(toast).font(.system(size: TalosTheme.typeLabelSm)).foregroundStyle(t.textPrimary)
                        Spacer()
                        Button("好") { state.toastMessage = nil }.buttonStyle(.borderless).font(.system(size: TalosTheme.typeLabelSm))
                    }
                    .padding(.horizontal, 20).padding(.vertical, 8).background(t.subtle)
                }

                Group {
                    switch state.selectedPage {
                    case .cockpit: OverviewView(state: state)
                    case .clean: CleanView(state: state)
                    case .disk: DiskView(state: state)
                    case .apps: AppsView(state: state)
                    case .settings: SettingsView(state: state)
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
            .background(t.canvas)
        }
        .preferredColorScheme(state.isDarkMode ? .dark : .light)
        .sheet(item: $state.pendingConfirmPlan) { plan in
            PlanConfirmationSheet(
                plan: plan, selectedIds: state.pendingConfirmIds, theme: t,
                onCancel: { state.pendingConfirmPlan = nil; state.pendingConfirmIds = [] },
                onConfirm: { state.confirmAndExecutePendingPlan() }
            )
        }
        .sheet(item: $state.latestExecutionSummary) { summary in
            ExecutionResultSheet(summary: summary, theme: t, onClose: { state.latestExecutionSummary = nil })
        }
    }

    @ViewBuilder
    private func sidebarRow(page: SidebarPage, theme t: TalosTheme) -> some View {
        let isSelected = state.selectedPage == page
        let isHover = hoveredNav == page
        let accent = navPalette[page] ?? t.accent

        Button {
            withAnimation(.spring(response: 0.26, dampingFraction: 0.84)) {
                state.selectedPage = page
            }
        } label: {
            HStack(spacing: 10) {
                // 左侧微指示条
                RoundedRectangle(cornerRadius: 2, style: .continuous)
                    .fill(isSelected ? accent : Color.clear)
                    .frame(width: 3, height: 18)

                // 图标底座
                ZStack {
                    RoundedRectangle(cornerRadius: 7, style: .continuous)
                        .fill(isSelected ? accent : (isHover ? accent.opacity(0.18) : t.sunken.opacity(0.75)))
                        .frame(width: 26, height: 26)
                    Image(systemName: page.symbolName)
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(isSelected ? .white : accent)
                }

                Text(page.title)
                    .font(.system(size: TalosTheme.typeLabelLg, weight: isSelected ? .semibold : .medium))
                    .foregroundStyle(isSelected ? t.textPrimary : t.textSecondary)

                Spacer(minLength: 0)

                // 轻量化实时数据角标
                if let badge = sidebarBadge(for: page) {
                    Text(badge)
                        .font(.system(size: 11, weight: .semibold, design: .rounded).monospacedDigit())
                        .padding(.horizontal, 7)
                        .padding(.vertical, 2)
                        .background(isSelected ? accent.opacity(0.22) : t.sunken)
                        .foregroundStyle(isSelected ? accent : t.textTertiary)
                        .clipShape(Capsule())
                }
            }
            .padding(.leading, 4)
            .padding(.trailing, 10)
            .frame(height: TalosTheme.controlMd)
            .background(
                isSelected ? accent.opacity(0.14) : (isHover ? t.raised.opacity(0.65) : Color.clear)
            )
            .clipShape(RoundedRectangle(cornerRadius: TalosTheme.radiusControl, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: TalosTheme.radiusControl, style: .continuous)
                    .stroke(isSelected ? accent.opacity(0.35) : Color.clear, lineWidth: 1)
            )
        }
        .buttonStyle(.plain)
        .onHover { inside in
            hoveredNav = inside ? page : (hoveredNav == page ? nil : hoveredNav)
        }
    }

    private func sidebarBadge(for page: SidebarPage) -> String? {
        switch page {
        case .clean:
            if let p = state.cleanPlan, p.totalBytes > 0 { return formatBytes(p.totalBytes) }
            return nil
        case .apps:
            return state.devPorts.isEmpty ? nil : "\(state.devPorts.count)"
        default:
            return nil
        }
    }
}

/// 全新设置页（外观、遥测采样频率、安全护栏与审计日志、关于）
struct SettingsView: View {
    @ObservedObject var state: AppState

    var body: some View {
        let t = state.theme
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                Text("设置")
                    .font(.system(size: TalosTheme.typeHeadlineMd, weight: .bold))
                    .foregroundStyle(t.textPrimary)

                // 1. 外观与显示
                settingsCard(title: "外观与显示", symbol: "paintbrush.fill", color: Color(hex: 0xC86BFA), theme: t) {
                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("界面主题").font(.system(size: TalosTheme.typeBodyMd, weight: .medium)).foregroundStyle(t.textPrimary)
                            Text("遵循 TALOS 语义令牌，支持深色与浅色模式即时切换").font(.system(size: TalosTheme.typeLabelSm)).foregroundStyle(t.textTertiary)
                        }
                        Spacer()
                        Picker("", selection: $state.isDarkMode) {
                            Text("深色").tag(true)
                            Text("浅色").tag(false)
                        }
                        .pickerStyle(.segmented)
                        .frame(width: 150)
                    }

                    Divider().opacity(0.35)

                    VStack(alignment: .leading, spacing: 10) {
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text("TalosBall 应用图标形态").font(.system(size: TalosTheme.typeBodyMd, weight: .medium)).foregroundStyle(t.textPrimary)
                                Text("点击即时切换 Dock 图标、侧边栏图标与顶部菜单栏 TalosBall 迷你形态").font(.system(size: TalosTheme.typeLabelSm)).foregroundStyle(t.textTertiary)
                            }
                            Spacer()
                            Toggle("菜单栏同步", isOn: $state.useTalosBallMenuBarIcon)
                                .toggleStyle(.switch)
                                .font(.system(size: TalosTheme.typeLabelSm, weight: .medium))
                                .foregroundStyle(t.textSecondary)
                        }

                        LazyVGrid(columns: [GridItem(.adaptive(minimum: 112, maximum: 148), spacing: 10)], spacing: 10) {
                            ForEach(AppIconVariant.allCases) { variant in
                                let selected = state.selectedIconVariant == variant
                                Button {
                                    withAnimation(.spring(response: 0.24, dampingFraction: 0.82)) {
                                        state.selectedIconVariant = variant
                                    }
                                    state.toastMessage = "已切换为「\(variant.title)」图标形态。"
                                } label: {
                                    VStack(spacing: 6) {
                                        if let img = variant.appIconImage {
                                            Image(nsImage: img)
                                                .resizable()
                                                .interpolation(.high)
                                                .frame(width: 56, height: 56)
                                                .shadow(color: selected ? Color(hex: 0x38B6FF).opacity(0.35) : .clear, radius: 8, y: 2)
                                        }
                                        Text(variant.title)
                                            .font(.system(size: TalosTheme.typeLabelMd, weight: selected ? .bold : .medium))
                                            .foregroundStyle(selected ? t.textPrimary : t.textSecondary)
                                        Text(variant.subtitle)
                                            .font(.system(size: 10))
                                            .foregroundStyle(t.textTertiary)
                                            .lineLimit(1)
                                    }
                                    .frame(maxWidth: .infinity)
                                    .padding(.vertical, 10)
                                    .padding(.horizontal, 6)
                                    .background(selected ? Color(hex: 0x38B6FF).opacity(0.14) : t.sunken.opacity(0.55))
                                    .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                                    .overlay(
                                        RoundedRectangle(cornerRadius: 12, style: .continuous)
                                            .stroke(selected ? Color(hex: 0x38B6FF).opacity(0.75) : t.borderSubtle, lineWidth: selected ? 1.5 : 1)
                                    )
                                }
                                .buttonStyle(.plain)
                            }
                        }
                    }
                }

                // 2. 遥测与菜单栏 HUD
                settingsCard(title: "遥测与性能", symbol: "gauge.with.dots.needle.33percent", color: Color(hex: 0x38B6FF), theme: t) {
                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("后台实时遥测").font(.system(size: TalosTheme.typeBodyMd, weight: .medium)).foregroundStyle(t.textPrimary)
                            Text("与顶部菜单栏 Orbit 迷你 HUD 共享同一份 Rust 遥测流").font(.system(size: TalosTheme.typeLabelSm)).foregroundStyle(t.textTertiary)
                        }
                        Spacer()
                        Toggle("", isOn: Binding(
                            get: { state.isWatchingStatus },
                            set: { $0 ? state.startLiveMonitor() : state.stopLiveMonitor() }
                        ))
                        .toggleStyle(.switch)
                        .labelsHidden()
                    }

                    Divider().opacity(0.35)

                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("采样刷新间隔").font(.system(size: TalosTheme.typeBodyMd, weight: .medium)).foregroundStyle(t.textPrimary)
                            Text("更长间隔可进一步降低后台能耗").font(.system(size: TalosTheme.typeLabelSm)).foregroundStyle(t.textTertiary)
                        }
                        Spacer()
                        Picker("", selection: Binding(
                            get: { state.monitorIntervalMs },
                            set: { state.updateMonitorInterval($0) }
                        )) {
                            Text("1 秒").tag(1000)
                            Text("2.5 秒").tag(2500)
                            Text("5 秒").tag(5000)
                        }
                        .pickerStyle(.segmented)
                        .frame(width: 210)
                    }

                    Divider().opacity(0.35)

                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("刷新全站预热缓存").font(.system(size: TalosTheme.typeBodyMd, weight: .medium)).foregroundStyle(t.textPrimary)
                            Text("重新扫描空间气泡、已安装应用、开发工具与监听端口").font(.system(size: TalosTheme.typeLabelSm)).foregroundStyle(t.textTertiary)
                        }
                        Spacer()
                        Button("立即刷新") {
                            state.loadInstalledApps()
                            state.loadDevTools()
                            state.loadDevPorts()
                            state.scanClean()
                            state.toastMessage = "已触发全站后台刷新。"
                        }
                        .buttonStyle(.bordered)
                    }
                }

                // 3. 安全底座与审计日志
                settingsCard(title: "安全护栏与审计", symbol: "shield.checkered", color: Color(hex: 0x2EC4B6), theme: t) {
                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("修改通道状态").font(.system(size: TalosTheme.typeBodyMd, weight: .medium)).foregroundStyle(t.textPrimary)
                            Text(state.gateStatus?.locked == true ? "当前存在未结算修改占用" : "通道空闲 · HMAC-SHA256 签名计划与 1800s 时效校验已启用")
                                .font(.system(size: TalosTheme.typeLabelSm)).foregroundStyle(t.textTertiary)
                        }
                        Spacer()
                        Circle()
                            .fill(state.gateStatus?.locked == true ? t.attention : Color(hex: 0x52D17A))
                            .frame(width: 10, height: 10)
                    }

                    Divider().opacity(0.35)

                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("AI 资产与活跃项目硬保护").font(.system(size: TalosTheme.typeBodyMd, weight: .medium)).foregroundStyle(t.textPrimary)
                            Text("记忆库、对话历史、Skills/配置、凭据与本地大模型权重永久受黑名单保护；7 天内活跃项目默认不勾选")
                                .font(.system(size: TalosTheme.typeLabelSm)).foregroundStyle(t.textTertiary)
                        }
                        Spacer()
                    }

                    Divider().opacity(0.35)

                    VStack(alignment: .leading, spacing: 8) {
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text("用户自定义保护目录").font(.system(size: TalosTheme.typeBodyMd, weight: .medium)).foregroundStyle(t.textPrimary)
                                Text("除硬编码 AI 黑名单外，以下目录同样在扫描与执行阶段双重跳过")
                                    .font(.system(size: TalosTheme.typeLabelSm)).foregroundStyle(t.textTertiary)
                            }
                            Spacer()
                            Button("添加目录") { state.addCustomProtectedPath() }
                                .buttonStyle(.bordered)
                        }
                        if state.customProtectedPaths.isEmpty {
                            Text("暂未添加自定义保护目录")
                                .font(.system(size: TalosTheme.typeLabelSm))
                                .foregroundStyle(t.textTertiary)
                        } else {
                            ForEach(state.customProtectedPaths, id: \.self) { path in
                                HStack(spacing: 8) {
                                    Image(systemName: "folder.badge.gearshape").foregroundStyle(Color(hex: 0x2EC4B6))
                                    Text(path)
                                        .font(.system(size: TalosTheme.typeLabelSm, design: .monospaced))
                                        .foregroundStyle(t.textSecondary)
                                        .lineLimit(1)
                                        .truncationMode(.middle)
                                    Spacer()
                                    Button("移除") { state.removeCustomProtectedPath(path) }
                                        .buttonStyle(.borderless)
                                        .font(.system(size: TalosTheme.typeLabelSm))
                                        .foregroundStyle(t.attention)
                                }
                                .padding(.horizontal, 10).padding(.vertical, 6)
                                .background(t.sunken.opacity(0.6))
                                .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                            }
                        }
                    }

                    Divider().opacity(0.35)

                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("链式哈希审计日志").font(.system(size: TalosTheme.typeBodyMd, weight: .medium)).foregroundStyle(t.textPrimary)
                            Text("~/Library/Application Support/TALOS Orbit/private/journals")
                                .font(.system(size: TalosTheme.typeLabelSm, design: .monospaced)).foregroundStyle(t.textTertiary)
                        }
                        Spacer()
                        Button("在 Finder 中打开") {
                            let url = URL(fileURLWithPath: NSHomeDirectory())
                                .appendingPathComponent("Library/Application Support/TALOS Orbit/private/journals")
                            try? FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
                            NSWorkspace.shared.open(url)
                        }
                        .buttonStyle(.bordered)
                    }
                }

                // 4. Homebrew 与终端 CLI
                settingsCard(title: "Homebrew 分发与终端 CLI", symbol: "terminal.fill", color: Color(hex: 0xFF8A4C), theme: t) {
                    VStack(alignment: .leading, spacing: 6) {
                        Text("一行安装 / 升级（同时自动注册 `orbit` 终端命令）")
                            .font(.system(size: TalosTheme.typeBodyMd, weight: .medium)).foregroundStyle(t.textPrimary)
                        Text("brew tap Hanhan758/talos-orbit https://github.com/Hanhan758/talos-orbit && brew install --cask talos-orbit")
                            .font(.system(size: TalosTheme.typeLabelSm, design: .monospaced))
                            .foregroundStyle(t.textSecondary)
                            .textSelection(.enabled)
                        Text("常用终端命令：orbit status · orbit clean --dry-run · orbit orphans --dry-run · orbit ai-audit · orbit ports")
                            .font(.system(size: TalosTheme.typeLabelSm, design: .monospaced))
                            .foregroundStyle(t.textTertiary)
                            .textSelection(.enabled)
                    }
                }

                // 5. 关于 TALOS Orbit
                HStack(spacing: 14) {
                    Image(nsImage: NSApp.applicationIconImage)
                        .resizable()
                        .frame(width: 44, height: 44)
                        .clipShape(RoundedRectangle(cornerRadius: 11, style: .continuous))
                    VStack(alignment: .leading, spacing: 2) {
                        Text("TALOS Orbit 2.2.1")
                            .font(.system(size: TalosTheme.typeTitleSm, weight: .bold))
                            .foregroundStyle(t.textPrimary)
                        Text("AI 时代开发者专属原生 Mac 管家 · SwiftUI + Rust 单二进制引擎 (arm64)")
                            .font(.system(size: TalosTheme.typeLabelSm))
                            .foregroundStyle(t.textTertiary)
                    }
                    Spacer()
                }
                .padding(16)
                .background(t.raised)
                .clipShape(RoundedRectangle(cornerRadius: TalosTheme.radiusSurface, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: TalosTheme.radiusSurface, style: .continuous).stroke(t.borderSubtle, lineWidth: 1))
            }
            .padding(24)
        }
    }

    @ViewBuilder
    private func settingsCard<Content: View>(title: String, symbol: String, color: Color, theme t: TalosTheme, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 8) {
                Image(systemName: symbol).foregroundStyle(color)
                Text(title).font(.system(size: TalosTheme.typeTitleSm, weight: .semibold)).foregroundStyle(t.textPrimary)
            }
            content()
        }
        .padding(16)
        .background(t.raised)
        .clipShape(RoundedRectangle(cornerRadius: TalosTheme.radiusSurface, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: TalosTheme.radiusSurface, style: .continuous).stroke(t.borderSubtle, lineWidth: 1))
    }
}

/// 菜单栏常驻迷你 HUD
struct MenuBarHUDView: View {
    @ObservedObject var state: AppState
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        let t = state.theme
        VStack(spacing: 14) {
            HStack {
                Text("TALOS Orbit").font(.subheadline.weight(.bold)).foregroundStyle(t.textPrimary)
                Spacer()
                if let snap = state.status {
                    Text("↓\(formatRate(snap.network.rxBytesPerSec))").font(.caption2.monospacedDigit()).foregroundStyle(t.textSecondary)
                }
            }
            if let snap = state.status {
                HStack(spacing: 12) {
                    VStack(spacing: 4) {
                        CircularGaugeRing(value: snap.cpu.usagePercent / 100.0, primaryColor: t.accent, lineWidth: 5, centerTitle: "\(Int(snap.cpu.usagePercent))%", theme: t).frame(width: 56, height: 56)
                        Text("CPU").font(.caption2).foregroundStyle(t.textTertiary)
                    }
                    VStack(spacing: 4) {
                        CircularGaugeRing(value: snap.memory.usagePercent / 100.0, primaryColor: Color(hex: 0x4ECDC4), lineWidth: 5, centerTitle: "\(Int(snap.memory.usagePercent))%", theme: t).frame(width: 56, height: 56)
                        Text("内存").font(.caption2).foregroundStyle(t.textTertiary)
                    }
                    VStack(spacing: 4) {
                        CircularGaugeRing(value: snap.disk.usagePercent / 100.0, primaryColor: Color(hex: 0xB28DFF), lineWidth: 5, centerTitle: "\(Int(snap.disk.usagePercent))%", theme: t).frame(width: 56, height: 56)
                        Text("磁盘").font(.caption2).foregroundStyle(t.textTertiary)
                    }
                }
            } else {
                TalosBallLoadingView(title: "", isDark: state.isDarkMode, emotion: "05", active: true, ballSize: 72, accent: t.accent, theme: t).padding(.vertical, 6)
            }
            Divider().opacity(0.35)
            HStack(spacing: 8) {
                Button("打开主窗口") { NSApp.activate(ignoringOtherApps: true); openWindow(id: "main-window") }.buttonStyle(.borderedProminent).controlSize(.small)
                Button("查端口") { state.selectedPage = .apps; state.appsSubTab = .ports; state.loadDevPorts(); NSApp.activate(ignoringOtherApps: true); openWindow(id: "main-window") }.buttonStyle(.bordered).controlSize(.small)
                Spacer()
                Button("退出") { state.shutdown(); NSApp.terminate(nil) }.buttonStyle(.borderless).font(.caption).foregroundStyle(t.textTertiary)
            }
        }
        .padding(14).frame(width: 248).background(t.canvas)
    }
}

private struct PlanConfirmationSheet: View {
    let plan: PlanPayload; let selectedIds: [String]; let theme: TalosTheme
    let onCancel: () -> Void; let onConfirm: () -> Void
    var body: some View {
        let items = plan.items.filter { selectedIds.contains($0.id) }
        let bytes = items.reduce(UInt64(0)) { $0 + $1.bytes }
        VStack(alignment: .leading, spacing: 14) {
            Text("确认签名执行计划").font(.title3.weight(.semibold)).foregroundStyle(theme.textPrimary)
            Text(plan.effectSummary).font(.subheadline).foregroundStyle(theme.textSecondary)
            Text("计划 \(plan.planId.prefix(12))... · 共 \(items.count) 项\(bytes > 0 ? " · \(formatBytes(bytes))" : "")").font(.caption.monospaced()).foregroundStyle(theme.textTertiary)
            ScrollView {
                VStack(alignment: .leading, spacing: 6) {
                    ForEach(items) { item in
                        HStack {
                            Text(item.title).font(.subheadline).foregroundStyle(theme.textPrimary)
                            Spacer()
                            if item.bytes > 0 { Text(formatBytes(item.bytes)).font(.caption.monospacedDigit()).foregroundStyle(theme.textSecondary) }
                        }.padding(.vertical, 3)
                        Divider().opacity(0.25)
                    }
                }
            }.frame(maxHeight: 240)
            HStack { Spacer(); Button("取消", action: onCancel).buttonStyle(.bordered); Button("确认执行", action: onConfirm).buttonStyle(.borderedProminent) }
        }.padding(22).frame(width: 500).background(theme.canvas)
    }
}

private struct ExecutionResultSheet: View {
    let summary: ExecutionSummary; let theme: TalosTheme; let onClose: () -> Void
    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("执行结果汇总").font(.title3.weight(.semibold)).foregroundStyle(theme.textPrimary)
            HStack(spacing: 14) {
                Text("完成 \(summary.succeeded)"); Text("跳过 \(summary.skipped)"); Text("失败 \(summary.failed)")
                if summary.reclaimedBytes > 0 { Text("释放 \(formatBytes(summary.reclaimedBytes))").fontWeight(.semibold) }
            }.font(.subheadline).foregroundStyle(theme.textSecondary)
            ScrollView {
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(summary.results) { item in
                        VStack(alignment: .leading, spacing: 2) {
                            HStack {
                                Text(item.title).font(.subheadline.weight(.medium)).foregroundStyle(theme.textPrimary)
                                Spacer()
                                Text(item.statusLabel).font(.caption.weight(.medium)).foregroundStyle(item.status == "success" ? Color(hex: 0x4ECDC4) : theme.attention)
                            }
                            Text(item.message).font(.caption).foregroundStyle(theme.textTertiary)
                        }.padding(.vertical, 3)
                        Divider().opacity(0.25)
                    }
                }
            }.frame(maxHeight: 260)
            Text("链式审计日志：\(summary.journalPath)").font(.caption2.monospaced()).foregroundStyle(theme.textTertiary).lineLimit(2)
            HStack { Spacer(); Button("完成", action: onClose).buttonStyle(.borderedProminent) }
        }.padding(22).frame(width: 540).background(theme.canvas)
    }
}
