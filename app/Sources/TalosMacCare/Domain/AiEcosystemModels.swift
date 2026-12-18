import SwiftUI

/// AI 生态六大品类（与 Rust `registry::AiCategory` 严格同构）
enum AiCategory: String, Codable, CaseIterable, Identifiable {
    case vendorDesktop
    case aiIde
    case cliAgent
    case localHarness
    case localModel
    case hiddenRuntime

    var id: String { rawValue }

    var title: String {
        switch self {
        case .vendorDesktop: "厂商桌面端"
        case .aiIde: "AI 编程 IDE"
        case .cliAgent: "终端智能体"
        case .localHarness: "本地 Agent"
        case .localModel: "本地模型"
        case .hiddenRuntime: "隐形运行时"
        }
    }

    var subtitle: String {
        switch self {
        case .vendorDesktop: "豆包、ChatGPT、Claude、Kimi、DeepSeek、元宝等客户端"
        case .aiIde: "Cursor、Windsurf、Trae、Antigravity、Kiro 等 AI 编辑器"
        case .cliAgent: "Claude Code、Codex、Gemini CLI、OpenCode 等命令行助手"
        case .localHarness: "DeepSeek Harness、WorkBuddy、OpenClaw、Cherry Studio 等"
        case .localModel: "Ollama、LM Studio、HuggingFace、ComfyUI 等本地权重引擎"
        case .hiddenRuntime: "AI 自动下载的 Playwright / Puppeteer 等临时浏览器与缓存"
        }
    }

    var symbolName: String {
        switch self {
        case .vendorDesktop: "bubble.left.and.text.bubble.right"
        case .aiIde: "chevron.left.forwardslash.chevron.right"
        case .cliAgent: "terminal"
        case .localHarness: "cpu"
        case .localModel: "cube"
        case .hiddenRuntime: "globe"
        }
    }

    var tint: Color {
        switch self {
        case .vendorDesktop: .blue
        case .aiIde: .purple
        case .cliAgent: .indigo
        case .localHarness: .teal
        case .localModel: .pink
        case .hiddenRuntime: .orange
        }
    }
}

/// 三色安全分级（与 Rust `registry::SafetyTier` 严格同构）
enum SafetyTier: String, Codable, CaseIterable, Identifiable {
    case safeCache
    case reviewSlim
    case protectedAsset

    var id: String { rawValue }

    var title: String {
        switch self {
        case .safeCache: "放心清"
        case .reviewSlim: "可瘦身"
        case .protectedAsset: "已锁定"
        }
    }

    var plainDescription: String {
        switch self {
        case .safeCache: "纯界面缓存与运行日志，移入废纸篓后重开软件自动恢复，不影响任何聊天记录。"
        case .reviewSlim: "AI 自动拉起的临时浏览器或大体积可重建缓存，可按需勾选释放。"
        case .protectedAsset: "聊天记忆、个人知识库、模型权重与密钥配置，已由 Orbit 永久锁定保护。"
        }
    }

    var symbolName: String {
        switch self {
        case .safeCache: "checkmark.shield.fill"
        case .reviewSlim: "sparkles"
        case .protectedAsset: "lock.fill"
        }
    }

    var canSelectForClean: Bool { self != .protectedAsset }

    func color(in theme: TalosTheme) -> Color {
        switch self {
        case .safeCache: theme.success
        case .reviewSlim: theme.attention
        case .protectedAsset: theme.textSecondary
        }
    }
}

/// 聚合内的单条 AI 存储明细（值对象）
struct AiStorageItem: Identifiable, Decodable, Hashable {
    let id: String
    let ruleId: String
    let title: String
    let plainHint: String
    let path: String
    let bytes: UInt64
    let tier: SafetyTier
    let protected: Bool
}

/// 领域聚合根：以“用户认识的 AI 应用”为单位收拢散落各处的隐藏目录
struct AiAppProfile: Identifiable, Decodable, Hashable {
    let id: String
    let displayName: String
    let vendor: String
    let category: AiCategory
    let iconSymbol: String
    let isHeuristic: Bool
    let safeCacheBytes: UInt64
    let reviewSlimBytes: UInt64
    let protectedBytes: UInt64
    let totalBytes: UInt64
    let items: [AiStorageItem]

    var cleanableBytes: UInt64 { safeCacheBytes + reviewSlimBytes }

    var dominantTier: SafetyTier {
        if safeCacheBytes > 0 { return .safeCache }
        if reviewSlimBytes > 0 { return .reviewSlim }
        return .protectedAsset
    }
}

/// 生态总览统计值对象
struct AiEcosystemSummary: Equatable {
    let appCount: Int
    let heuristicAppCount: Int
    let safeCacheBytes: UInt64
    let reviewSlimBytes: UInt64
    let protectedBytes: UInt64
    let totalBytes: UInt64

    var cleanableBytes: UInt64 { safeCacheBytes + reviewSlimBytes }

    static let empty = AiEcosystemSummary(
        appCount: 0, heuristicAppCount: 0, safeCacheBytes: 0, reviewSlimBytes: 0, protectedBytes: 0, totalBytes: 0
    )

    init(
        appCount: Int, heuristicAppCount: Int, safeCacheBytes: UInt64,
        reviewSlimBytes: UInt64, protectedBytes: UInt64, totalBytes: UInt64
    ) {
        self.appCount = appCount
        self.heuristicAppCount = heuristicAppCount
        self.safeCacheBytes = safeCacheBytes
        self.reviewSlimBytes = reviewSlimBytes
        self.protectedBytes = protectedBytes
        self.totalBytes = totalBytes
    }

    init(report: AiAssetAuditReport) {
        let profiles = report.resolvedProfiles
        self.appCount = profiles.count
        self.heuristicAppCount = profiles.filter(\.isHeuristic).count
        self.safeCacheBytes = report.safeCacheBytes ?? profiles.reduce(0) { $0 + $1.safeCacheBytes }
        self.reviewSlimBytes = report.reviewSlimBytes ?? profiles.reduce(0) { $0 + $1.reviewSlimBytes }
        self.protectedBytes = report.protectedBytes
        self.totalBytes = report.totalBytes
    }
}

/// 纯领域策略：将 AI 生态视图中的选择精准映射到 `cleanPlan` 的合法候选 ID（永远排除红区与受保护项）。
enum AiCleanupPolicy {
    /// 选出整机全部「🟢 放心清」的 AI 缓存计划项 ID
    static func safeAiCleanIds(in plan: PlanPayload) -> Set<String> {
        Set(plan.items.compactMap { item in
            guard !item.protected, item.group == "智能体开发缓存" else { return nil }
            if let tier = item.metadata?.safetyTier {
                return tier == SafetyTier.safeCache.rawValue ? item.id : nil
            }
            return item.selectedByDefault ? item.id : nil
        })
    }

    /// 选出某个 AI 应用（或指定单条规则）在 `cleanPlan` 中对应的可清理项 ID
    static func matchingCleanIds(in plan: PlanPayload, appId: String, ruleId: String? = nil, tier: SafetyTier? = nil) -> Set<String> {
        Set(plan.items.compactMap { item in
            guard !item.protected else { return nil }
            if let itemAppId = item.metadata?.appId, itemAppId != appId { return nil }
            if item.metadata?.appId == nil { return nil }
            if let ruleId, item.metadata?.ruleId != ruleId { return nil }
            if let tier, item.metadata?.safetyTier != tier.rawValue { return nil }
            return item.id
        })
    }
}
