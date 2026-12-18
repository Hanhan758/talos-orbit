import SwiftUI

/// 首页「AI 生态空间」组织卡（L1 细胞 + L0 语义令牌 + 4px 节奏）
struct OverviewAiHealthCard: View {
    @ObservedObject var state: AppState
    @ObservedObject var store: AiEcosystemStore

    var body: some View {
        let t = state.theme
        let summary = store.summary
        HStack(spacing: OrbitSpace.s16) {
            VStack(alignment: .leading, spacing: OrbitSpace.s4) {
                HStack(spacing: OrbitSpace.s8) {
                    OrbitSafetyDotCell(tier: summary.safeCacheBytes > 0 ? .safeCache : .protectedAsset, theme: t)
                    Text("AI 生态空间").font(.headline)
                    if case .loaded = store.phase {
                        Text("· \(summary.appCount) 个应用")
                            .font(.callout)
                            .foregroundStyle(t.textSecondary)
                    }
                }
                switch store.phase {
                case .idle, .scanning:
                    HStack(spacing: OrbitSpace.s8) {
                        ProgressView().controlSize(.mini)
                        Text("正在扫描本机 AI 应用缓存与记忆…")
                            .font(.callout)
                            .foregroundStyle(t.textSecondary)
                    }
                case .failed(let msg):
                    Text(msg).font(.caption).foregroundStyle(t.attention).lineLimit(1)
                case .loaded:
                    HStack(spacing: OrbitSpace.s12) {
                        HStack(spacing: OrbitSpace.s4) {
                            Text("可清理").font(.callout).foregroundStyle(t.textSecondary)
                            OrbitNumericBytesCell(
                                bytes: summary.safeCacheBytes,
                                font: .callout.weight(.semibold),
                                color: t.textPrimary
                            )
                        }
                        Label("已锁定 \(formatBytes(summary.protectedBytes))", systemImage: "lock.fill")
                            .font(.callout)
                            .foregroundStyle(t.textSecondary)
                            .monospacedDigit()
                    }
                }
            }
            .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)

            HStack(spacing: OrbitSpace.s8) {
                Button("查看") { state.selectedPage = .ai }
                    .buttonStyle(.bordered)
                    .controlSize(.regular)

                Button {
                    state.openSafeAiCleanupConfirm()
                } label: {
                    Label("清理", systemImage: "sparkles")
                }
                .buttonStyle(.borderedProminent)
                .controlSize(.regular)
                .disabled(summary.safeCacheBytes == 0 || state.isExecutingMutation || state.gateStatus?.locked == true)
                .help("仅清理可安全重建的 AI 界面与运行日志缓存，自动跳过记忆与模型")
            }
            .fixedSize()
        }
        .padding(.vertical, OrbitSpace.s16)
    }
}
