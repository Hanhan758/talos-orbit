import AppKit
import SwiftUI

/// L3 器官层：「AI 生态管家」
/// 默认采用 3 砖 Bento 仪表盘 + 全宽 Bento 磁贴网格（支持切换星轨视图），
/// 所有详细明细均采用「点击内容按需展开」交互，彻底告别常驻长条文本列表。
struct AiEcosystemView: View {
    @ObservedObject var state: AppState
    @ObservedObject var store: AiEcosystemStore
    @State private var viewMode: AiViewMode = .bento
    @State private var inspectedProfile: AiAppProfile?

    private var mutationsBlocked: Bool {
        state.isExecutingMutation || state.gateStatus?.locked == true
    }

    var body: some View {
        let t = state.theme
        VStack(alignment: .leading, spacing: 0) {
            switch store.phase {
            case .idle:
                StoragePlaceholder(title: "尚未检查 AI 应用", scanning: false, theme: t)
            case .scanning(let msg):
                StoragePlaceholder(title: msg, scanning: true, theme: t)
            case .failed(let msg):
                VStack(spacing: OrbitSpace.s16) {
                    ContentUnavailableView("AI 生态扫描失败", systemImage: "exclamationmark.triangle", description: Text(msg))
                    Button("重扫") { state.auditAiAssets() }.buttonStyle(OrbitPrimaryButton(theme: t))
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            case .loaded:
                GeometryReader { proxy in
                    loadedContent(size: proxy.size, theme: t)
                        .frame(width: proxy.size.width, height: proxy.size.height, alignment: .topLeading)
                }
            }
        }
        .frame(minWidth: 0, maxWidth: .infinity, maxHeight: .infinity)
        .foregroundStyle(t.textPrimary)
        .sheet(item: $inspectedProfile) { profile in
            AiAppDetailSheet(store: store, profile: profile, isDark: state.isDarkMode, theme: t) {
                inspectedProfile = nil
            }
        }
        .toolbar {
            ToolbarItemGroup(placement: .primaryAction) {
                Picker("视图", selection: $viewMode) {
                    ForEach(AiViewMode.allCases) { mode in
                        Text(mode.rawValue).tag(mode)
                    }
                }
                .pickerStyle(.segmented)
                .frame(width: 112)
                .help("切换磁贴或星轨视图")

                Button { state.openInsight(.ai) } label: {
                    Label("AI 深查", systemImage: "waveform.and.magnifyingglass")
                }
                .help("分析会话媒体占比")

                Button {
                    state.auditAiAssets()
                    state.scanClean()
                } label: {
                    Label("重扫", systemImage: "arrow.clockwise")
                }
                .disabled(store.phase.isScanning || state.isExecutingMutation)
                .help("重新扫描")
            }
        }
        .onAppear {
            if case .idle = store.phase { state.auditAiAssets() }
            if state.cleanPlan == nil && !state.isScanningClean { state.scanClean() }
        }
    }

    // MARK: - 响应式器官骨架

    @ViewBuilder
    private func loadedContent(size: CGSize, theme t: TalosTheme) -> some View {
        let summary = store.summary
        let w = size.width
        let compact = w < 720
        let hPad: CGFloat = compact ? OrbitSpace.s12 : OrbitSpace.s20

        if summary.appCount == 0 {
            ContentUnavailableView(
                "未发现本机 AI 应用",
                systemImage: "sparkles.rectangle.stack",
                description: Text("安装主流 AI 桌面端、IDE 或智能体后自动识别。")
            )
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            ZStack {
                VStack(spacing: 0) {
                    AiBentoTopDashboard(store: store, summary: summary, theme: t, blocked: mutationsBlocked,
                                        cleaning: state.isCleaningAI, review: state.openSelectedAiCleanupConfirm)
                        .padding(.horizontal, hPad)
                        .padding(.top, compact ? OrbitSpace.s12 : OrbitSpace.s16)
                        .padding(.bottom, OrbitSpace.s12)

                    compactFilterTissue(compact: compact, theme: t)
                        .padding(.horizontal, hPad)
                        .padding(.bottom, OrbitSpace.s12)

                    Group {
                        switch viewMode {
                        case .bento:
                            AiBentoGridView(store: store, isDark: state.isDarkMode, width: w, theme: t, readOnly: mutationsBlocked) { profile in
                                inspectedProfile = profile
                            }
                        case .orbit:
                            AiOrbitRadialView(store: store, isDark: state.isDarkMode, theme: t) { profile in
                                inspectedProfile = profile
                            }
                        }
                    }
                    .frame(minWidth: 0, maxWidth: .infinity, maxHeight: .infinity)
                }
                .frame(minWidth: 0, maxWidth: .infinity, maxHeight: .infinity)

                if state.isCleaningAI {
                    cleaningOverlayTissue(theme: t)
                        .transition(.opacity)
                }
            }
            .frame(minWidth: 0, maxWidth: .infinity, maxHeight: .infinity)
            .animation(.easeInOut(duration: 0.2), value: state.isCleaningAI)
        }
    }

    // MARK: - L2 组织：极简单色筛选条

    private func compactFilterTissue(compact: Bool, theme t: TalosTheme) -> some View {
        let counts = store.categoryCounts
        let filtered = store.selectedCategory != nil || store.selectedTier != nil || !store.searchText.isEmpty
        let visibleRules = Set(store.filteredProfiles.flatMap(\.items).map(\.ruleId))
        let hidden = filtered ? store.selectedCleanableItems.filter { !visibleRules.contains($0.ruleId) }.count : 0
        return HStack(spacing: OrbitSpace.s12) {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: OrbitSpace.s4) {
                    categoryChip(title: "全部", count: store.allProfiles.count, active: store.selectedCategory == nil, theme: t) {
                        store.selectedCategory = nil
                    }
                    ForEach(AiCategory.allCases) { cat in
                        if let count = counts[cat], count > 0 {
                            categoryChip(title: cat.title, count: count, active: store.selectedCategory == cat, theme: t) {
                                store.toggleCategory(cat)
                            }
                        }
                    }
                }.fixedSize()
                Picker("应用分类", selection: $store.selectedCategory) {
                    Text("全部 \(store.allProfiles.count)").tag(nil as AiCategory?)
                    ForEach(AiCategory.allCases) { cat in
                        if let count = counts[cat], count > 0 {
                            Text("\(cat.title) \(count)").tag(Optional(cat))
                        }
                    }
                }
                .labelsHidden().pickerStyle(.menu).fixedSize()
            }
            if filtered {
                Button(hidden > 0 ? "重置 · 另选 \(hidden) 项" : "重置") { store.resetFilters() }
                    .buttonStyle(.borderless).font(.callout).fixedSize()
                    .help("显示全部应用，保留现有勾选")
            }
            Spacer(minLength: 0)
            TextField("搜索应用", text: $store.searchText)
                .textFieldStyle(.roundedBorder)
                .frame(width: compact ? 124 : 148)
        }
    }

    private func categoryChip(title: String, count: Int, active: Bool, theme t: TalosTheme, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: OrbitSpace.s4) {
                Text(title).font(.system(size: TalosTheme.typeLabelSm, weight: active ? .semibold : .regular)).lineLimit(1)
                Text("\(count)")
                    .font(.caption2.monospacedDigit())
                    .foregroundStyle(active ? t.primaryText.opacity(0.8) : t.textTertiary)
            }
            .padding(.horizontal, OrbitSpace.s8).padding(.vertical, OrbitSpace.s4)
            .background(active ? t.selectionFill : .clear, in: Capsule())
            .foregroundStyle(active ? t.selectionInk : t.textPrimary)
        }
        .buttonStyle(.plain)
    }

    // MARK: - L2 组织：清理执行中 TalosBall 动效浮层

    private func cleaningOverlayTissue(theme t: TalosTheme) -> some View {
        let progress = state.activeProgress
        return ZStack {
            Rectangle()
                .fill(.ultraThinMaterial)
                .ignoresSafeArea()
            VStack(spacing: OrbitSpace.s16) {
                TalosBallWebView(isDark: state.isDarkMode, emotion: "40", active: true)
                    .frame(width: 148, height: 148)
                    .allowsHitTesting(false)
                Text(state.activity?.title ?? "正在清理 AI 缓存")
                    .font(.headline)
                if let progress, progress.total > 0 {
                    Text(displayPath(state.activity?.detail ?? "正在处理…"))
                        .font(.callout)
                        .foregroundStyle(t.textSecondary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .frame(maxWidth: 340)
                    ProgressView(value: Double(min(progress.completed, progress.total)), total: Double(progress.total))
                        .frame(width: 240)
                    Text("\(min(progress.completed, progress.total)) / \(progress.total)")
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(t.textSecondary)
                } else {
                    ProgressView().controlSize(.small)
                }
                Button("停止") { state.cancelActiveMutation() }
                    .disabled(state.activity?.canCancel != true)
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    .padding(.top, OrbitSpace.s4)
            }
            .padding(OrbitSpace.s24)
            .talosCard(t, padding: 0)
        }
    }
}
