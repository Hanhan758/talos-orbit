import SwiftUI

struct CleanView: View {
    @ObservedObject var state: AppState
    private let legend: [(String, Color)] = [("智能体开发缓存", Color(hex: 0xB28DFF)), ("开发者工具缓存", Color(hex: 0x5B9BFF)), ("系统与应用缓存", Color(hex: 0x4ECDC4))]

    var body: some View {
        let t = state.theme
        VStack(spacing: 0) {
            if let plan = state.cleanPlan, !state.isScanningClean {
                let chosen = plan.items.filter { state.selectedCleanIds.contains($0.id) && !$0.protected }
                let chosenBytes = chosen.reduce(UInt64(0)) { $0 + $1.bytes }

                HStack(spacing: 12) {
                    ForEach(legend, id: \.0) { name, color in
                        let bytes = plan.items.filter { ($0.group ?? "系统与应用缓存") == name }.reduce(UInt64(0)) { $0 + $1.bytes }
                        HStack(spacing: 6) {
                            Circle().fill(color).frame(width: 9, height: 9)
                            Text(name).font(.system(size: TalosTheme.typeLabelSm, weight: .medium)).foregroundStyle(t.textSecondary)
                            Text(formatBytes(bytes)).font(.system(size: TalosTheme.typeLabelSm, weight: .bold).monospacedDigit()).foregroundStyle(t.textPrimary)
                        }
                        .padding(.horizontal, 10).padding(.vertical, 5).background(t.raised).clipShape(Capsule())
                    }
                    Spacer()
                    Label("资产黑名单已启用", systemImage: "shield.checkered").font(.system(size: TalosTheme.typeLabelSm)).foregroundStyle(t.accent)
                        .help("严禁触碰记忆库、对话历史、Skills/配置、凭据与本地大模型权重，统一走废纸篓可恢复")
                    Button("重新扫描") { state.scanClean() }.buttonStyle(.bordered).controlSize(.small)
                }
                .padding(.horizontal, 22).padding(.vertical, 12)

                if plan.items.isEmpty {
                    VStack(spacing: 12) {
                        Image(systemName: "checkmark.seal.fill").font(.system(size: 48)).foregroundStyle(Color(hex: 0x4ECDC4))
                        Text("当前没有发现可安全释放的缓存气泡").font(.headline).foregroundStyle(t.textSecondary)
                    }.frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    let bubbles = plan.items.enumerated().map { idx, item in
                        BubbleNode(id: item.id, title: item.title, subtitle: item.group ?? "缓存", bytes: item.bytes, color: TalosTheme.richPalette[idx % TalosTheme.richPalette.count], selected: state.selectedCleanIds.contains(item.id), protected: item.protected, helpText: "\(item.title)\n分类：\(item.group ?? "缓存")\n大小：\(formatBytes(item.bytes))\n\(item.reason ?? "")", iconPath: nil)
                    }
                    BubbleStageView(
                        nodes: bubbles, totalBytes: chosenBytes,
                        subtitle: "已点亮 \(chosen.count) / \(plan.items.count) 枚彩色球（移入废纸篓可恢复）",
                        actionTitle: "确认清理", disabled: chosen.isEmpty || state.isExecutingMutation, theme: t,
                        onTap: { if state.selectedCleanIds.contains($0.id) { state.selectedCleanIds.remove($0.id) } else { state.selectedCleanIds.insert($0.id) } },
                        onAction: { state.openCleanConfirm() }
                    )
                }
            } else {
                VStack(spacing: 22) {
                    TalosBallLoadingView(title: state.isScanningClean ? "正在探测智能体与开发者空间气泡..." : "探测可安全释放的缓存气泡宇宙", isDark: state.isDarkMode, emotion: state.isScanningClean ? "40" : "03", active: true, ballSize: 176, accent: Color(hex: 0xC86BFA), theme: t)
                    Button(state.isScanningClean ? "扫描中..." : "开始空间扫描") { state.scanClean() }.buttonStyle(.borderedProminent).controlSize(.large).disabled(state.isScanningClean)
                }.frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
    }
}
