import AppKit
import SwiftUI

struct CleanView: View {
    @ObservedObject var state: AppState
    @State private var showAiAudit = false
    private let legend: [(String, Color)] = [("智能体开发缓存", Color(hex: 0xB28DFF)), ("开发者工具缓存", Color(hex: 0x5B9BFF)), ("系统与应用缓存", Color(hex: 0x4ECDC4))]

    var body: some View {
        let t = state.theme
        VStack(spacing: 0) {
            if showAiAudit {
                aiAuditPane(t)
            } else if let plan = state.cleanPlan, !state.isScanningClean {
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
                    Button {
                        showAiAudit = true
                        if state.aiAudit == nil { state.auditAiAssets() }
                    } label: {
                        Label("AI 资产体检", systemImage: "cpu.fill")
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    .help("只读盘点本机大模型权重、Agent 记忆库（永久保护）与可清理缓存占比")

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

    @ViewBuilder
    private func aiAuditPane(_ t: TalosTheme) -> some View {
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                Button {
                    showAiAudit = false
                } label: {
                    Label("返回空间气泡", systemImage: "chevron.left")
                }
                .buttonStyle(.bordered)
                .controlSize(.small)

                Text("AI 资产全景体检（只读）")
                    .font(.system(size: TalosTheme.typeTitleSm, weight: .bold))
                    .foregroundStyle(t.textPrimary)
                Spacer()
                Button(state.isAuditingAi ? "体检中..." : "重新体检") { state.auditAiAssets() }
                    .buttonStyle(.borderedProminent)
                    .controlSize(.small)
                    .disabled(state.isAuditingAi)
            }
            .padding(.horizontal, 22).padding(.vertical, 12)
            Divider().opacity(0.35)

            if state.isAuditingAi {
                TalosBallLoadingView(title: "正在盘点本机大模型权重、Agent 记忆库与缓存...", isDark: state.isDarkMode, emotion: "40", ballSize: 156, accent: Color(hex: 0xB28DFF), theme: t)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if let report = state.aiAudit {
                ScrollView {
                    VStack(alignment: .leading, spacing: 16) {
                        HStack(spacing: 14) {
                            auditMetricCard(title: "永久受保护资产", value: formatBytes(report.protectedBytes), subtitle: "模型权重 / 记忆库 / 配置（绝不误删）", color: Color(hex: 0x2EC4B6), theme: t)
                            auditMetricCard(title: "可安全释放 AI 缓存", value: formatBytes(report.cleanableBytes), subtitle: "浏览器内核 / 渲染缓存 / 运行日志", color: Color(hex: 0xC86BFA), theme: t)
                            auditMetricCard(title: "AI 资产总占用", value: formatBytes(report.totalBytes), subtitle: "共发现 \(report.items.count) 处资产目录", color: Color(hex: 0x38B6FF), theme: t)
                        }

                        if report.items.isEmpty {
                            Text("暂未在本机检测到常见 AI 模型权重或智能体缓存目录。")
                                .font(.system(size: TalosTheme.typeBodyMd))
                                .foregroundStyle(t.textSecondary)
                                .padding(.top, 20)
                        } else {
                            LazyVGrid(columns: [GridItem(.adaptive(minimum: 320), spacing: 12)], spacing: 12) {
                                ForEach(report.items) { item in
                                    let accent = item.protected ? Color(hex: 0x2EC4B6) : Color(hex: 0xC86BFA)
                                    VStack(alignment: .leading, spacing: 8) {
                                        HStack(spacing: 8) {
                                            Image(systemName: item.protected ? "lock.shield.fill" : "bubbles.and.sparkles.fill")
                                                .foregroundStyle(accent)
                                            Text(item.name)
                                                .font(.system(size: TalosTheme.typeBodyMd, weight: .semibold))
                                                .foregroundStyle(t.textPrimary)
                                                .lineLimit(1)
                                            Spacer()
                                            Text(formatBytes(item.bytes))
                                                .font(.system(size: TalosTheme.typeLabelMd, weight: .bold, design: .rounded).monospacedDigit())
                                                .foregroundStyle(accent)
                                        }
                                        Text(item.note)
                                            .font(.system(size: TalosTheme.typeLabelSm))
                                            .foregroundStyle(t.textSecondary)
                                            .lineLimit(2)
                                        HStack {
                                            Text(item.path)
                                                .font(.system(size: 11, design: .monospaced))
                                                .foregroundStyle(t.textTertiary)
                                                .lineLimit(1)
                                                .truncationMode(.middle)
                                            Spacer()
                                            Button("定位") {
                                                NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: item.path)])
                                            }
                                            .buttonStyle(.borderless)
                                            .font(.system(size: TalosTheme.typeLabelSm, weight: .medium))
                                        }
                                    }
                                    .talosCard(t, padding: 14)
                                }
                            }
                        }
                    }
                    .padding(22)
                }
            } else {
                VStack(spacing: 14) {
                    Text("点击「重新体检」盘点本机 AI 资产与可清理缓存").foregroundStyle(t.textSecondary)
                    Button("开始体检") { state.auditAiAssets() }.buttonStyle(.borderedProminent)
                }.frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
    }

    private func auditMetricCard(title: String, value: String, subtitle: String, color: Color, theme t: TalosTheme) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title).font(.system(size: TalosTheme.typeLabelSm, weight: .semibold)).foregroundStyle(t.textSecondary)
            Text(value).font(.system(size: 24, weight: .bold, design: .rounded).monospacedDigit()).foregroundStyle(color)
            Text(subtitle).font(.system(size: TalosTheme.typeLabelSm)).foregroundStyle(t.textTertiary).lineLimit(1)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .talosCard(t, padding: 14)
    }
}
