import Foundation
import SwiftUI

/// AI 生态管家领域 Store（单一状态所有者）
/// 独立持有 AI 生态体检状态机、品类/三色筛选、选中应用卡片，与底层引擎和确认门禁解耦。
@MainActor
final class AiEcosystemStore: ObservableObject {
    @Published private(set) var phase: LoadPhase<AiAssetAuditReport> = .idle
    @Published var selectedCategory: AiCategory? = nil
    @Published var selectedTier: SafetyTier? = nil
    @Published var selectedAppId: String? = nil
    @Published var searchText: String = ""
    @Published var showRawPaths: Bool = false
    /// Mole 式「所见即所选」：默认仅预选安全缓存（safeCache），绝不包含受保护资产
    @Published var selectedRuleIds: Set<String> = []

    var report: AiAssetAuditReport? { phase.value }

    var summary: AiEcosystemSummary {
        guard let report else { return .empty }
        return AiEcosystemSummary(report: report)
    }

    var allProfiles: [AiAppProfile] {
        report?.resolvedProfiles ?? []
    }

    var categoryCounts: [AiCategory: Int] {
        Dictionary(grouping: allProfiles, by: \.category).mapValues(\.count)
    }

    var filteredProfiles: [AiAppProfile] {
        let query = searchText.trimmingCharacters(in: .whitespacesAndNewlines)
        return allProfiles.filter { profile in
            if let cat = selectedCategory, profile.category != cat { return false }
            if let tier = selectedTier {
                let matchesTier: Bool
                switch tier {
                case .safeCache: matchesTier = profile.safeCacheBytes > 0
                case .reviewSlim: matchesTier = profile.reviewSlimBytes > 0
                case .protectedAsset: matchesTier = profile.protectedBytes > 0
                }
                if !matchesTier { return false }
            }
            if !query.isEmpty {
                let hitName = profile.displayName.localizedCaseInsensitiveContains(query)
                let hitVendor = profile.vendor.localizedCaseInsensitiveContains(query)
                let hitItem = profile.items.contains { $0.title.localizedCaseInsensitiveContains(query) }
                if !hitName && !hitVendor && !hitItem { return false }
            }
            return true
        }
    }

    var selectedProfile: AiAppProfile? {
        if let id = selectedAppId, let found = filteredProfiles.first(where: { $0.id == id }) {
            return found
        }
        return filteredProfiles.first
    }

    func reset() {
        phase = .idle
        selectedRuleIds.removeAll()
        selectedAppId = nil
    }

    func markScanning() {
        phase = .scanning(message: "正在扫描全部 AI 桌面端、智能体与本地模型占用…")
    }

    func apply(report: AiAssetAuditReport) {
        phase = .loaded(report)
        // 默认预选所有「放心清」安全缓存，保护项永不预选
        selectedRuleIds = Set(
            report.resolvedProfiles
                .flatMap(\.items)
                .filter { $0.tier == .safeCache && !$0.protected }
                .map(\.ruleId)
        )
        if selectedAppId == nil || !report.resolvedProfiles.contains(where: { $0.id == selectedAppId }) {
            selectedAppId = report.resolvedProfiles.first?.id
        }
    }

    var selectedCleanableItems: [AiStorageItem] {
        allProfiles
            .flatMap(\.items)
            .filter { !$0.protected && $0.tier.canSelectForClean && selectedRuleIds.contains($0.ruleId) }
    }

    var selectedCleanableBytes: UInt64 {
        selectedCleanableItems.reduce(0) { $0 + $1.bytes }
    }

    var selectedItemCount: Int {
        selectedCleanableItems.count
    }

    func cleanableItems(in profile: AiAppProfile) -> [AiStorageItem] {
        profile.items.filter { !$0.protected && $0.tier.canSelectForClean }
    }

    func isAppSelected(_ profile: AiAppProfile) -> Bool {
        let eligible = cleanableItems(in: profile)
        guard !eligible.isEmpty else { return false }
        return eligible.contains { selectedRuleIds.contains($0.ruleId) }
    }

    func isAppFullySelected(_ profile: AiAppProfile) -> Bool {
        let eligible = cleanableItems(in: profile)
        guard !eligible.isEmpty else { return false }
        return eligible.allSatisfy { selectedRuleIds.contains($0.ruleId) }
    }

    func toggleAppSelection(_ profile: AiAppProfile) {
        let eligible = cleanableItems(in: profile)
        guard !eligible.isEmpty else { return }
        if isAppSelected(profile) {
            for item in eligible { selectedRuleIds.remove(item.ruleId) }
        } else {
            for item in eligible { selectedRuleIds.insert(item.ruleId) }
        }
    }

    func toggleItemSelection(_ item: AiStorageItem) {
        guard !item.protected, item.tier.canSelectForClean else { return }
        if !selectedRuleIds.insert(item.ruleId).inserted {
            selectedRuleIds.remove(item.ruleId)
        }
    }

    func selectSafePreset() {
        selectedRuleIds = Set(
            allProfiles
                .flatMap(\.items)
                .filter { $0.tier == .safeCache && !$0.protected }
                .map(\.ruleId)
        )
    }

    func clearSelection() {
        selectedRuleIds.removeAll()
    }

    func markFailed(_ message: String) {
        phase = .failed(message)
    }

    func toggleTier(_ tier: SafetyTier) {
        selectedTier = (selectedTier == tier) ? nil : tier
    }

    func toggleCategory(_ category: AiCategory) {
        selectedCategory = (selectedCategory == category) ? nil : category
    }

    func resetFilters() {
        selectedCategory = nil
        selectedTier = nil
        searchText = ""
    }
}
