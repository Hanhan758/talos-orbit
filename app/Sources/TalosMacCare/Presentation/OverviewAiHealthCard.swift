import SwiftUI

/// 保护容量与可清理的安全缓存分列。操作仍通过原有的 AI 清理确认流程。
struct OverviewAiHealthCard: View {
    @ObservedObject var state: AppState
    @ObservedObject var store: AiEcosystemStore

    var body: some View {
        let t = state.theme
        let summary = store.summary
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: OrbitSpace.s8) {
                Text("AI 生态空间").font(.headline)
                Spacer(minLength: 0)
                Button { state.selectedPage = .ai } label: {
                    HStack(spacing: OrbitSpace.s4) {
                        Text("查看")
                        Image(systemName: "chevron.right")
                    }
                }.buttonStyle(.link).font(.callout).help("查看 AI 应用和资产")
            }
            Spacer(minLength: OrbitSpace.s8)
            switch store.phase {
            case .idle:
                Label("未检查", systemImage: "circle")
                    .foregroundStyle(t.textSecondary)
            case .scanning:
                HStack(spacing: OrbitSpace.s8) {
                    ProgressView().controlSize(.small)
                    Text("正在扫描 AI 应用…").foregroundStyle(t.textSecondary)
                }
            case .failed(let message):
                VStack(alignment: .leading, spacing: OrbitSpace.s8) {
                    Label("扫描失败", systemImage: "exclamationmark.triangle").foregroundStyle(t.attention)
                    Text(displayPath(message)).font(.callout).foregroundStyle(t.textSecondary)
                        .lineLimit(2).help(displayPath(message))
                }
            case .loaded:
                appPreview(count: summary.appCount)
                Spacer(minLength: OrbitSpace.s8)
                VStack(spacing: OrbitSpace.s8) {
                    amount("可清理", bytes: summary.safeCacheBytes, symbol: "sparkles")
                    Button { state.selectedPage = .ai } label: {
                        amount("已保护", bytes: summary.protectedBytes, symbol: "lock.fill")
                    }
                    .buttonStyle(.plain).help("查看 AI 资产保护范围")
                }
            }
            Spacer(minLength: OrbitSpace.s8)
            if case .loaded = store.phase {
                Button("核对 AI 缓存…") { state.openSafeAiCleanupConfirm() }
                    .buttonStyle(.bordered)
                    .disabled(summary.safeCacheBytes == 0 || state.isExecutingMutation || state.gateStatus?.locked == true)
                    .help("仅核对可安全重建的缓存，保留记忆与模型。确认后移入废纸篓。")
                    .frame(minHeight: TalosTheme.controlSm)
            } else if !store.phase.isScanning {
                Button("重新检查") { state.auditAiAssets() }
                    .disabled(state.isExecutingMutation)
                    .frame(minHeight: TalosTheme.controlSm)
            }
        }
    }

    private func appPreview(count: Int) -> some View {
        let profiles = store.allProfiles.sorted { $0.totalBytes > $1.totalBytes }.prefix(3)
        return HStack(spacing: OrbitSpace.s8) {
            ForEach(profiles) { profile in
                AiAppIconView(profile: profile, dark: state.isDarkMode, size: OrbitArtworkSize.compact)
                    .help("\(profile.displayName) · \(formatBytes(profile.totalBytes))")
            }
            Spacer(minLength: 0)
            Text("\(count) 个应用").font(.callout.monospacedDigit())
                .foregroundStyle(state.theme.textSecondary).fixedSize()
        }
    }

    private func amount(_ label: String, bytes: UInt64, symbol: String) -> some View {
        HStack(spacing: OrbitSpace.s8) {
            Label(label, systemImage: symbol).font(.body).foregroundStyle(state.theme.textSecondary)
            Spacer(minLength: 0)
            Text(formatBytes(bytes)).fixedSize()
                .font(.system(size: TalosTheme.typeTitleSm, weight: .semibold, design: .rounded).monospacedDigit())
        }
        .contentShape(Rectangle())
    }
}
