import AppKit
import SwiftUI

struct DiskView: View {
    @ObservedObject var state: AppState
    @State private var hoveredSliceId: String?

    var body: some View {
        let t = state.theme
        VStack(spacing: 0) {
            HStack(spacing: 14) {
                Picker("", selection: $state.diskMode) { ForEach(DiskSubMode.allCases) { Text($0.title).tag($0) } }
                    .pickerStyle(.segmented).frame(width: 240)
                if state.diskMode == .sunburst {
                    Button { state.chooseDiskDirectory() } label: { Label("目录", systemImage: "folder") }.buttonStyle(.bordered)
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: 6) {
                            ForEach(Array(state.diskTrail.enumerated()), id: \.offset) { idx, p in
                                if idx > 0 { Image(systemName: "chevron.right").font(.caption2).foregroundStyle(t.textTertiary) }
                                Button(URL(fileURLWithPath: p).lastPathComponent.isEmpty ? "/" : URL(fileURLWithPath: p).lastPathComponent) { state.scanDisk(path: p) }
                                    .buttonStyle(.plain)
                                    .font(.system(size: TalosTheme.typeLabelSm, weight: idx == state.diskTrail.count - 1 ? .bold : .regular))
                                    .foregroundStyle(idx == state.diskTrail.count - 1 ? t.textPrimary : t.textSecondary)
                            }
                        }
                    }
                    Spacer()
                    if state.isScanningDisk { Button("停止") { state.cancelDiskScan() }.buttonStyle(.bordered) }
                    else { Button("扫描") { state.scanDisk(path: state.diskPath) }.buttonStyle(.borderedProminent) }
                } else {
                    Spacer()
                    Label("7 天内活跃项目默认不勾选", systemImage: "clock.badge.checkmark").font(.system(size: TalosTheme.typeLabelSm)).foregroundStyle(t.attention)
                    Button(state.isScanningArtifacts ? "探测中..." : "扫描构建产物") { state.scanBuildArtifacts() }.buttonStyle(.borderedProminent).disabled(state.isScanningArtifacts)
                }
            }
            .padding(.horizontal, 22).padding(.vertical, 12)
            Divider().opacity(0.35)

            if state.diskMode == .sunburst { sunburstPane(t) } else { artifactsPane(t) }
        }
        .onChange(of: state.diskMode) { _, m in if m == .artifacts && state.artifactsPlan == nil { state.scanBuildArtifacts() } }
    }

    @ViewBuilder
    private func sunburstPane(_ t: TalosTheme) -> some View {
        if let res = state.diskResult, !res.entries.isEmpty {
            let slices = buildSlices(res.entries, total: res.totalBytes)
            let centerName = URL(fileURLWithPath: res.rootPath).lastPathComponent.isEmpty ? "/" : URL(fileURLWithPath: res.rootPath).lastPathComponent
            HStack(spacing: 20) {
                ZStack(alignment: .bottomLeading) {
                    SunburstWheelView(centerTitle: centerName, centerBytes: formatBytes(res.totalBytes), canGoUp: state.diskTrail.count > 1, slices: slices, hoveredId: $hoveredSliceId, onCenterTap: { state.goUpDiskDirectory() }, onSliceTap: { if $0.isDir { state.scanDisk(path: $0.path) } }, theme: t).padding(16)
                    if !state.selectedDiskPaths.isEmpty {
                        Button { state.prepareDiskTrashConfirm() } label: {
                            VStack(spacing: 3) {
                                Image(systemName: "trash.circle.fill").font(.title2)
                                Text("\(state.selectedDiskPaths.count) 项").font(.caption2.weight(.bold))
                            }
                            .frame(width: 74, height: 74).background(t.accent).foregroundStyle(t.accentText).clipShape(Circle())
                            .shadow(color: t.accent.opacity(0.45), radius: 14, x: 0, y: 6)
                        }.buttonStyle(.plain).padding(24)
                    }
                }.talosCard(t, padding: 0, radius: 18)

                ScrollView {
                    VStack(spacing: 6) {
                        ForEach(Array(res.entries.prefix(24).enumerated()), id: \.element.id) { idx, e in
                            let color = TalosTheme.richPalette[idx % TalosTheme.richPalette.count]
                            let inBasket = state.selectedDiskPaths.contains(e.path)
                            HStack(spacing: 10) {
                                Circle().fill(color).frame(width: 10, height: 10)
                                Text(e.name).font(.system(size: TalosTheme.typeBodySm, weight: .medium)).foregroundStyle(t.textPrimary).lineLimit(1)
                                Spacer()
                                Text(formatBytes(e.bytes)).font(.system(size: TalosTheme.typeLabelSm, weight: .semibold).monospacedDigit()).foregroundStyle(t.textSecondary)
                                Button { NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: e.path)]) } label: { Image(systemName: "magnifyingglass").font(.caption2) }.buttonStyle(.borderless)
                                Button {
                                    guard !e.protected && !state.isExecutingMutation else { return }
                                    if inBasket { state.selectedDiskPaths.remove(e.path) } else { state.selectedDiskPaths.insert(e.path) }
                                } label: {
                                    Image(systemName: inBasket ? "checkmark.circle.fill" : "plus.circle").foregroundStyle(e.protected ? t.textTertiary.opacity(0.4) : (inBasket ? t.accent : t.textSecondary))
                                }.buttonStyle(.borderless).disabled(e.protected)
                            }
                            .padding(.horizontal, 12).padding(.vertical, 8)
                            .background(hoveredSliceId == e.id ? t.sunken : .clear)
                            .clipShape(RoundedRectangle(cornerRadius: TalosTheme.radiusControl, style: .continuous))
                            .onHover { hoveredSliceId = $0 ? e.id : (hoveredSliceId == e.id ? nil : hoveredSliceId) }
                            .onTapGesture { if e.isDir { state.scanDisk(path: e.path) } }
                        }
                    }.padding(12)
                }.frame(width: 280).talosCard(t, padding: 0, radius: 18)
            }.padding(20)
        } else {
            VStack(spacing: 20) {
                TalosBallLoadingView(title: state.isScanningDisk ? "正在全核遍历目录生成旭日轮盘..." : "点击生成主目录交互式旭日轮盘", isDark: state.isDarkMode, emotion: state.isScanningDisk ? "40" : "02", active: true, ballSize: 168, accent: Color(hex: 0x2EC4B6), theme: t)
                Button(state.isScanningDisk ? "扫描中..." : "生成主目录旭日轮盘") { state.scanDisk(path: state.diskPath) }.buttonStyle(.borderedProminent).controlSize(.large).disabled(state.isScanningDisk)
            }.frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    @ViewBuilder
    private func artifactsPane(_ t: TalosTheme) -> some View {
        if let plan = state.artifactsPlan, !state.isScanningArtifacts {
            if plan.items.isEmpty {
                VStack(spacing: 12) {
                    Image(systemName: "checkmark.seal.fill").font(.system(size: 46)).foregroundStyle(Color(hex: 0x4ECDC4))
                    Text("开发目录非常干净，未发现大于 1 MB 的构建产物").font(.headline).foregroundStyle(t.textSecondary)
                }.frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                let chosen = plan.items.filter { state.selectedArtifactIds.contains($0.id) }
                let bubbles = plan.items.enumerated().map { idx, item in
                    BubbleNode(id: item.id, title: item.title, subtitle: item.category, bytes: item.bytes, color: TalosTheme.richPalette[idx % TalosTheme.richPalette.count], selected: state.selectedArtifactIds.contains(item.id), protected: item.protected, helpText: "\(item.title) (\(item.category))\n大小：\(formatBytes(item.bytes))\n\(item.reason ?? "")", iconPath: nil)
                }
                BubbleStageView(
                    nodes: bubbles, totalBytes: chosen.reduce(0) { $0 + $1.bytes },
                    subtitle: "已选 \(chosen.count) 处构建产物（7 天内活跃项目默认不勾选）",
                    actionTitle: "移入废纸篓", disabled: chosen.isEmpty || state.isExecutingMutation, theme: t,
                    onTap: { if state.selectedArtifactIds.contains($0.id) { state.selectedArtifactIds.remove($0.id) } else { state.selectedArtifactIds.insert($0.id) } },
                    onAction: { state.openArtifactsConfirm() }
                )
            }
        } else {
            TalosBallLoadingView(title: "正在全核扫描开发目录中的 target / node_modules / .venv ...", isDark: state.isDarkMode, emotion: "30", active: true, ballSize: 164, accent: Color(hex: 0xF7C948), theme: t).frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    private func buildSlices(_ entries: [DiskEntry], total: UInt64) -> [SunburstSlice] {
        guard total > 0 else { return [] }
        var angle = 0.0, out: [SunburstSlice] = []
        for (idx, e) in entries.prefix(16).enumerated() {
            let sweep = Double(e.bytes) / Double(total) * 360.0
            if sweep < 2.2 { continue }
            out.append(SunburstSlice(id: e.id, name: e.name, path: e.path, bytes: e.bytes, isDir: e.isDir, percent: e.percentOfParent, color: TalosTheme.richPalette[idx % TalosTheme.richPalette.count], startAngle: angle, endAngle: angle + sweep))
            angle += sweep
        }
        let rem = entries.dropFirst(out.count).reduce(UInt64(0)) { $0 + $1.bytes }
        if angle < 358 && rem > 0 {
            out.append(SunburstSlice(id: "__others__", name: "其余小文件", path: "", bytes: rem, isDir: false, percent: Double(rem) / Double(total) * 100, color: Color(hex: 0x5C6470), startAngle: angle, endAngle: 360))
        }
        return out
    }
}
