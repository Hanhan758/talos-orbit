import SwiftUI

struct AppsView: View {
    @ObservedObject var state: AppState

    var body: some View {
        let t = state.theme
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                Picker("", selection: $state.appsSubTab) { ForEach(AppsSubTab.allCases) { Text($0.title).tag($0) } }
                    .pickerStyle(.segmented).frame(width: 500)
                Spacer()
                switch state.appsSubTab {
                case .uninstall:
                    TextField("搜索应用...", text: $state.appSearchText).textFieldStyle(.roundedBorder).frame(width: 150)
                    Picker("", selection: $state.appsBubbleMode) {
                        Image(systemName: "square.grid.3x3.fill").tag(false)
                        Image(systemName: "bubbles.and.sparkles.fill").tag(true)
                    }.pickerStyle(.segmented).frame(width: 84)
                    if !state.selectedAppPaths.isEmpty {
                        Button("卸载 \(state.selectedAppPaths.count) 项") { state.prepareUninstallConfirm() }.buttonStyle(.borderedProminent).disabled(state.isExecutingMutation)
                    }
                    Button { state.loadInstalledApps() } label: { Image(systemName: "arrow.clockwise") }.buttonStyle(.bordered)
                case .orphans:
                    if !state.selectedOrphanIds.isEmpty {
                        Button("清理 \(state.selectedOrphanIds.count) 项残留") { state.openOrphansConfirm() }.buttonStyle(.borderedProminent).disabled(state.isExecutingMutation)
                    }
                    Button(state.isScanningOrphans ? "扫描中..." : "扫描孤立残留") { state.scanOrphans() }.buttonStyle(.bordered).disabled(state.isScanningOrphans)
                case .devTools:
                    Button("检查全部更新") { state.appsSubTab = .updates; state.scanAppUpdates() }.buttonStyle(.borderedProminent)
                    Button { state.loadDevTools() } label: { Image(systemName: "arrow.clockwise") }.buttonStyle(.bordered)
                case .ports:
                    Label("仅允许 SIGTERM 停止当前用户非系统服务", systemImage: "shield.lefthalf.filled").font(.system(size: TalosTheme.typeLabelSm)).foregroundStyle(t.textTertiary)
                    Button { state.loadDevPorts() } label: { Image(systemName: "arrow.clockwise") }.buttonStyle(.bordered)
                case .startup:
                    Button { state.loadStartupItems() } label: { Image(systemName: "arrow.clockwise") }.buttonStyle(.bordered)
                case .updates:
                    Button(state.isScanningUpdates ? "检查中..." : "检查 Homebrew 更新") { state.scanAppUpdates() }.buttonStyle(.borderedProminent).disabled(state.isScanningUpdates)
                }
            }.padding(.horizontal, 22).padding(.vertical, 12)
            Divider().opacity(0.35)

            switch state.appsSubTab {
            case .uninstall: uninstallPane(t)
            case .orphans: orphansPane(t)
            case .devTools: devToolsPane(t)
            case .ports: portsPane(t)
            case .startup: startupPane(t)
            case .updates: updatesPane(t)
            }
        }
        .onAppear { if state.installedApps.isEmpty { state.loadInstalledApps() } }
        .onChange(of: state.appsSubTab) { _, tab in
            if tab == .orphans && state.orphansPlan == nil { state.scanOrphans() }
            else if tab == .devTools && state.devTools.isEmpty { state.loadDevTools() }
            else if tab == .ports { state.loadDevPorts() }
            else if tab == .startup && state.startupEntries.isEmpty { state.loadStartupItems() }
            else if tab == .updates && state.updatesPlan == nil { state.scanAppUpdates() }
        }
    }

    @ViewBuilder
    private func orphansPane(_ t: TalosTheme) -> some View {
        if state.isScanningOrphans {
            TalosBallLoadingView(title: "正在比对 ~/Library 与已安装应用 Bundle ID...", isDark: state.isDarkMode, emotion: "40", ballSize: 156, theme: t).frame(maxWidth: .infinity, maxHeight: .infinity)
        } else if let plan = state.orphansPlan {
            if plan.items.isEmpty {
                VStack(spacing: 12) {
                    Image(systemName: "checkmark.seal.fill").font(.system(size: 46)).foregroundStyle(Color(hex: 0x2EC4B6))
                    Text("未检测到已卸载应用的孤立残留").font(.headline).foregroundStyle(t.textSecondary)
                    Text("系统组件、已安装应用与 AI 敏感目录均已自动排除保护").font(.system(size: TalosTheme.typeLabelSm)).foregroundStyle(t.textTertiary)
                }.frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollView {
                    VStack(alignment: .leading, spacing: 12) {
                        HStack {
                            Text("发现 \(plan.items.count) 处疑似已卸载应用残留 · 合计 \(formatBytes(plan.totalBytes))")
                                .font(.system(size: TalosTheme.typeLabelMd, weight: .semibold)).foregroundStyle(t.textSecondary)
                            Spacer()
                            Button("全选") { state.selectedOrphanIds = Set(plan.items.filter { !$0.protected }.map(\.id)) }.buttonStyle(.borderless).font(.system(size: TalosTheme.typeLabelSm))
                            Button("清空选择") { state.selectedOrphanIds.removeAll() }.buttonStyle(.borderless).font(.system(size: TalosTheme.typeLabelSm))
                        }
                        LazyVGrid(columns: [GridItem(.adaptive(minimum: 300), spacing: 12)], spacing: 12) {
                            ForEach(plan.items) { item in
                                let sel = state.selectedOrphanIds.contains(item.id)
                                VStack(alignment: .leading, spacing: 8) {
                                    HStack(spacing: 8) {
                                        Image(systemName: sel ? "checkmark.circle.fill" : "circle")
                                            .foregroundStyle(sel ? t.accent : t.textTertiary)
                                        Text(item.title)
                                            .font(.system(size: TalosTheme.typeBodySm, weight: .semibold))
                                            .foregroundStyle(t.textPrimary)
                                            .lineLimit(1)
                                        Spacer()
                                        Text(formatBytes(item.bytes))
                                            .font(.system(size: TalosTheme.typeLabelSm, weight: .bold).monospacedDigit())
                                            .padding(.horizontal, 8).padding(.vertical, 2)
                                            .background(t.sunken).foregroundStyle(t.textSecondary).clipShape(Capsule())
                                    }
                                    if let path = item.path {
                                        Text(path)
                                            .font(.system(size: 11, design: .monospaced))
                                            .foregroundStyle(t.textTertiary)
                                            .lineLimit(1)
                                            .truncationMode(.middle)
                                    }
                                }
                                .talosCard(t, padding: 14, border: sel ? t.accent : nil, lineWidth: sel ? 1.6 : 1)
                                .onTapGesture {
                                    guard !item.protected && !state.isExecutingMutation else { return }
                                    if sel { state.selectedOrphanIds.remove(item.id) } else { state.selectedOrphanIds.insert(item.id) }
                                }
                                .help(item.reason ?? "")
                            }
                        }
                    }.padding(22)
                }
            }
        } else {
            VStack(spacing: 14) {
                Text("扫描过去直接拖入废纸篓卸载后遗留在 ~/Library 的孤立残留").foregroundStyle(t.textSecondary)
                Button("开始扫描") { state.scanOrphans() }.buttonStyle(.borderedProminent)
            }.frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    @ViewBuilder
    private func uninstallPane(_ t: TalosTheme) -> some View {
        let filtered = state.installedApps.filter {
            state.appSearchText.isEmpty || $0.name.localizedCaseInsensitiveContains(state.appSearchText) || $0.bundleId.localizedCaseInsensitiveContains(state.appSearchText)
        }.sorted { $0.bytes > $1.bytes }

        if state.isLoadingApps {
            TalosBallLoadingView(title: "正在全核扫描本机应用与真实图标...", isDark: state.isDarkMode, emotion: "40", ballSize: 156, theme: t).frame(maxWidth: .infinity, maxHeight: .infinity)
        } else if state.appsBubbleMode {
            let chosen = filtered.filter { state.selectedAppPaths.contains($0.path) }
            let bubbles = filtered.enumerated().map { idx, a in
                BubbleNode(id: a.path, title: a.name, subtitle: a.version, bytes: max(a.bytes, 1024), color: TalosTheme.richPalette[idx % TalosTheme.richPalette.count], selected: state.selectedAppPaths.contains(a.path), protected: a.protected, helpText: "\(a.name) (v\(a.version)) · \(formatBytes(a.bytes))\n\(a.protectedReason ?? "点击彩色球切换卸载")", iconPath: a.path)
            }
            BubbleStageView(
                nodes: bubbles, totalBytes: chosen.reduce(0) { $0 + $1.bytes },
                subtitle: "已点亮 \(chosen.count) 个应用（移入废纸篓并保护共享数据）",
                actionTitle: "确认卸载", disabled: chosen.isEmpty || state.isExecutingMutation, theme: t,
                onTap: { if state.selectedAppPaths.contains($0.id) { state.selectedAppPaths.remove($0.id) } else { state.selectedAppPaths.insert($0.id) } },
                onAction: { state.prepareUninstallConfirm() }
            )
        } else {
            ScrollView {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 148), spacing: 14)], spacing: 14) {
                    ForEach(filtered) { app in
                        let sel = state.selectedAppPaths.contains(app.path)
                        VStack(spacing: 10) {
                            ZStack(alignment: .topTrailing) {
                                AppFileIconView(path: app.path, size: 54).frame(maxWidth: .infinity)
                                if app.running { Circle().fill(Color(hex: 0x2EC4B6)).frame(width: 9, height: 9).help("运行中已保护") }
                                else if app.protected { Image(systemName: "lock.fill").font(.caption2).foregroundStyle(t.attention) }
                                else if sel { Image(systemName: "checkmark.circle.fill").foregroundStyle(t.accent) }
                            }
                            VStack(spacing: 3) {
                                Text(app.name).font(.system(size: TalosTheme.typeBodySm, weight: .semibold)).foregroundStyle(t.textPrimary).lineLimit(1)
                                Text(formatBytes(app.bytes)).font(.system(size: TalosTheme.typeLabelSm, weight: .bold).monospacedDigit())
                                    .padding(.horizontal, 8).padding(.vertical, 2).background(t.sunken).foregroundStyle(t.textSecondary).clipShape(Capsule())
                            }
                        }
                        .talosCard(t, padding: 14, border: sel ? t.accent : nil, lineWidth: sel ? 1.8 : 1)
                        .onTapGesture {
                            guard !app.protected && !state.isExecutingMutation else { return }
                            withAnimation(.spring(response: 0.25, dampingFraction: 0.8)) {
                                if sel { state.selectedAppPaths.remove(app.path) } else { state.selectedAppPaths.insert(app.path) }
                            }
                        }
                        .help(app.protectedReason ?? "\(app.bundleId) · v\(app.version)")
                    }
                }.padding(22)
            }
        }
    }

    @ViewBuilder
    private func devToolsPane(_ t: TalosTheme) -> some View {
        if state.isLoadingDevTools {
            TalosBallLoadingView(title: "正在并行探测本机编程工具与可用更新...", isDark: state.isDarkMode, emotion: "40", ballSize: 156, theme: t).frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            ScrollView {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 250), spacing: 14)], spacing: 14) {
                    ForEach(Array(state.devTools.enumerated()), id: \.element.id) { idx, tool in
                        let accent = TalosTheme.richPalette[idx % TalosTheme.richPalette.count]
                        VStack(alignment: .leading, spacing: 10) {
                            HStack(spacing: 12) {
                                DevToolLogoView(toolId: tool.id, fallbackSymbol: "terminal.fill", fallbackColor: accent, theme: t)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(tool.name).font(.system(size: TalosTheme.typeBodyMd, weight: .bold)).foregroundStyle(t.textPrimary)
                                    Text(tool.category).font(.system(size: TalosTheme.typeLabelSm)).foregroundStyle(t.textTertiary)
                                }
                                Spacer()
                                if tool.hasUpdate, let latest = tool.latestVersion {
                                    Button("升至 \(latest)") { state.appsSubTab = .updates; state.scanAppUpdates() }.buttonStyle(.borderedProminent).controlSize(.mini)
                                }
                            }
                            HStack {
                                Text("v\(tool.version)").font(.system(size: TalosTheme.typeLabelMd, weight: .semibold, design: .monospaced)).foregroundStyle(accent)
                                Spacer()
                                Text(tool.manager).font(.system(size: TalosTheme.typeLabelSm, weight: .medium)).padding(.horizontal, 8).padding(.vertical, 2).background(t.sunken).foregroundStyle(t.textSecondary).clipShape(Capsule())
                            }
                        }
                        .talosCard(t, padding: 14, border: tool.hasUpdate ? accent : nil, lineWidth: tool.hasUpdate ? 1.5 : 1)
                        .help("路径：\(tool.path)\n管理方式：\(tool.manager)")
                    }
                }.padding(22)
            }
        }
    }

    @ViewBuilder
    private func portsPane(_ t: TalosTheme) -> some View {
        if state.isLoadingPorts {
            TalosBallLoadingView(title: "正在探测本机监听端口与开发进程...", isDark: state.isDarkMode, emotion: "16", ballSize: 156, theme: t).frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            ScrollView {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 260), spacing: 14)], spacing: 14) {
                    ForEach(Array(state.devPorts.enumerated()), id: \.element.id) { idx, item in
                        let c = TalosTheme.richPalette[idx % TalosTheme.richPalette.count]
                        VStack(alignment: .leading, spacing: 10) {
                            HStack {
                                Text(":\(item.port)").font(.system(size: TalosTheme.typeTitleLg, weight: .bold, design: .rounded).monospacedDigit()).foregroundStyle(c)
                                Text(item.category).font(.system(size: TalosTheme.typeLabelSm, weight: .semibold)).padding(.horizontal, 8).padding(.vertical, 3).background(c.opacity(0.16)).foregroundStyle(c).clipShape(Capsule())
                                Spacer()
                                if item.manageable {
                                    Button("停止") { state.stopDevProcess(pid: item.pid) }.buttonStyle(.bordered).controlSize(.mini).tint(t.attention)
                                } else {
                                    Image(systemName: "lock.fill").font(.caption).foregroundStyle(t.textTertiary)
                                }
                            }
                            HStack {
                                Text(item.processName).font(.system(size: TalosTheme.typeBodyMd, weight: .semibold)).foregroundStyle(t.textPrimary).lineLimit(1)
                                Spacer()
                                Text("PID \(item.pid) · \(formatBytes(item.memoryBytes))").font(.system(size: TalosTheme.typeLabelSm).monospacedDigit()).foregroundStyle(t.textTertiary)
                            }
                        }
                        .talosCard(t, padding: 14)
                        .help("\(item.address):\(item.port)\n\(item.commandLine ?? item.processName)\n\(item.reason)")
                    }
                }.padding(22)
            }
        }
    }

    @ViewBuilder
    private func startupPane(_ t: TalosTheme) -> some View {
        if state.isLoadingStartup {
            TalosBallLoadingView(title: "正在核查当前用户域 LaunchAgent 启动项...", isDark: state.isDarkMode, emotion: "30", ballSize: 156, theme: t).frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            ScrollView {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 260), spacing: 12)], spacing: 12) {
                    ForEach(state.startupEntries) { entry in
                        HStack(spacing: 12) {
                            Circle().fill(entry.enabled ? Color(hex: 0x2EC4B6) : t.textTertiary.opacity(0.35)).frame(width: 9, height: 9)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(entry.label).font(.system(size: TalosTheme.typeBodySm, weight: .semibold)).foregroundStyle(t.textPrimary).lineLimit(1)
                                Text(entry.programExists ? (entry.enabled ? "已启用" : "已停用") : "目标缺失").font(.system(size: TalosTheme.typeLabelSm)).foregroundStyle(entry.programExists ? t.textTertiary : t.attention)
                            }
                            Spacer()
                            if entry.manageable {
                                Toggle("", isOn: Binding(get: { entry.enabled }, set: { state.prepareStartupToggle(entry: entry, enable: $0) })).toggleStyle(.switch).labelsHidden().disabled(state.isExecutingMutation)
                            } else {
                                Image(systemName: "lock.fill").font(.caption).foregroundStyle(t.textTertiary)
                            }
                        }.talosCard(t, padding: 14).help(entry.reason)
                    }
                }.padding(22)
            }
        }
    }

    @ViewBuilder
    private func updatesPane(_ t: TalosTheme) -> some View {
        if let plan = state.updatesPlan {
            if plan.items.isEmpty {
                VStack(spacing: 12) {
                    Image(systemName: "checkmark.seal.fill").font(.system(size: 44)).foregroundStyle(Color(hex: 0x2EC4B6))
                    Text("桌面应用与编程工具均为最新版本").font(.headline).foregroundStyle(t.textSecondary)
                }.frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                VStack(spacing: 0) {
                    ScrollView {
                        LazyVGrid(columns: [GridItem(.adaptive(minimum: 250), spacing: 14)], spacing: 14) {
                            ForEach(plan.items) { item in
                                let sel = state.selectedUpdateIds.contains(item.id)
                                HStack(spacing: 12) {
                                    Image(systemName: "shippingbox.fill").font(.title2).foregroundStyle(sel ? t.accent : t.textSecondary)
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text(item.title).font(.system(size: TalosTheme.typeBodySm, weight: .semibold)).foregroundStyle(t.textPrimary).lineLimit(1)
                                        Text(item.category).font(.system(size: TalosTheme.typeLabelSm)).foregroundStyle(t.textTertiary)
                                    }
                                    Spacer()
                                    Image(systemName: sel ? "checkmark.circle.fill" : "circle").foregroundStyle(sel ? t.accent : t.textTertiary)
                                }
                                .talosCard(t, padding: 14, border: sel ? t.accent : nil, lineWidth: sel ? 1.5 : 1)
                                .onTapGesture { if sel { state.selectedUpdateIds.remove(item.id) } else { state.selectedUpdateIds.insert(item.id) } }
                            }
                        }.padding(22)
                    }
                    HStack {
                        Spacer()
                        Button("更新已选 \(state.selectedUpdateIds.count) 项") { state.openUpdatesConfirm() }.buttonStyle(.borderedProminent).disabled(state.selectedUpdateIds.isEmpty || state.isExecutingMutation)
                    }.padding(.horizontal, 22).padding(.vertical, 12).background(t.raised)
                }
            }
        } else {
            TalosBallLoadingView(title: "正在核查桌面应用与编程工具可用更新...", isDark: state.isDarkMode, emotion: "36", ballSize: 156, theme: t).frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }
}
