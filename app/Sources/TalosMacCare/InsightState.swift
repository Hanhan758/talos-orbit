import AppKit
import Foundation

enum InsightTab: String, CaseIterable, Identifiable {
    case growth = "增长趋势", ai = "AI 深查", projects = "项目状态", copies = "重复文件", backups = "库与备份", protection = "保护中心"
    var id: Self { self }
    var symbol: String {
        switch self {
        case .growth: "chart.xyaxis.line"
        case .ai: "sparkles"
        case .projects: "point.3.connected.trianglepath.dotted"
        case .copies: "square.on.square"
        case .backups: "externaldrive.badge.checkmark"
        case .protection: "lock.shield"
        }
    }
    var operation: String {
        switch self {
        case .growth: "growth-scan"
        case .ai: "ai-depth"
        case .projects: "projects-audit"
        case .copies: "duplicates-plan"
        case .backups: "backup-audit"
        case .protection: ""
        }
    }
    var detail: String {
        switch self {
        case .growth: "跟踪常用目录或所选文件夹的占用变化"
        case .ai: "分析近期会话的图片、音频与重复内容，追溯编辑器快照来源"
        case .projects: "检查本地 Git 工作树、未提交改动和合入状态"
        case .copies: "按内容核对副本，使用 APFS 共享相同数据块"
        case .backups: "核查数据库、备份与交付清单，不读取数据库记录"
        case .protection: "内置保护和自定义目录共同约束清理与去重"
        }
    }
    var needsFolder: Bool { self == .projects || self == .copies }
    var scoped: Bool { needsFolder || self == .growth || self == .backups }
}
/// 引擎提供原始数值，避免从本地化文案和已舍入的容量推算图形。
struct InsightMetrics: Decodable {
    let recentBytes, fileCount, rawBytes, packedBytes: UInt64?
    let analyzedFiles, eligibleFiles, textBytes, imageBytes, audioBytes: UInt64?
    let duplicateBytes, compactedBytes, compactedDuplicateBytes: UInt64?
    let packCount, parsedPacks, temporaryBytes, codexBytes, archiveBytes, claudeBytes: UInt64?
}

struct InsightRow: Decodable {
    let title, detail, category, path, level: String
    let bytes: UInt64
    let delta: Int64?
    var metrics: InsightMetrics? = nil
}
struct GrowthPreferences: Decodable, Equatable {
    let recording: Bool
    let keepDays: Int
}
struct GrowthPoint: Decodable {
    let day: String
    let bytes: UInt64
}
struct InsightReport: Decodable {
    let items: [InsightRow]
    let notes: [String]
    let series: [GrowthPoint]?
    let cancelled: Bool?
}
struct InsightState {
    var tab = InsightTab.growth
    var reports: [InsightTab: InsightReport] = [:]
    var folders: [InsightTab: String] = [:]
    var days = 7
    var minimum = 1
    var verify = false
    var job: String?
    var activeTab: InsightTab?
    var duplicatePlan: PlanPayload?
    var selected = Set<String>()
    var report: InsightReport? { reports[tab] }
    var folder: String? { folders[tab] }
    var eligible: [PlanItem] { duplicatePlan?.items.filter { !$0.protected && $0.bytes > 0 } ?? [] }
    mutating func invalidateCopies() { duplicatePlan = nil; selected = [] }
    mutating func setFolder(_ path: String?) {
        folders[tab] = path
        reports[tab] = nil
        if tab == .copies { invalidateCopies() }
    }
    var payload: [String: Any] {
        var p: [String: Any] = [:]
        if let folder { p["path"] = folder }
        switch tab {
        case .growth: p["days"] = days
        case .backups: p["standardLocations"] = folder == nil; p["verifyHashes"] = folder != nil && verify
        case .copies: p["minBytes"] = minimum * 1024 * 1024
        default: break
        }
        return p
    }
}

@MainActor
extension AppState {
    func openInsight(_ tab: InsightTab, path: String? = nil) {
        if insights.job != nil && (insights.activeTab != tab || path != nil) { stopInsight() }
        insights.tab = tab
        if let path { insights.setFolder(path) }
        selectedPage = .insights
    }
    func chooseInsightFolder() {
        let dialog = NSOpenPanel()
        dialog.canChooseFiles = false
        dialog.canChooseDirectories = true
        dialog.allowsMultipleSelection = false
        dialog.showsHiddenFiles = true
        dialog.prompt = "选择目录"
        if dialog.runModal() == .OK, let url = dialog.url { insights.setFolder(url.path) }
    }
    func stopInsight() {
        if let id = insights.job { engine.cancelJob(id: id) }
        insights.job = nil
        insights.activeTab = nil
    }
    func runInsight(automatic: Bool = false, historyOnly: Bool = false) {
        guard insights.job == nil else { return }
        let tab = automatic ? InsightTab.growth : insights.tab
        guard tab != .protection, !tab.needsFolder || insights.folders[tab] != nil else { return }
        let id = "insight-" + UUID().uuidString
        var payload: [String: Any] = automatic ? ["automatic": true, "days": insights.days] : insights.payload
        if historyOnly { payload["historyOnly"] = true }
        if tab == .copies { insights.invalidateCopies() }
        insights.job = id
        insights.activeTab = tab
        bannerError = nil
        Task {
            defer {
                if insights.job == id { insights.job = nil; insights.activeTab = nil }
            }
            do {
                if tab == .copies {
                    let plan: PlanPayload = try await engine.run(operation: tab.operation, jobId: id, payload: payload)
                    guard insights.job == id else { return }
                    insights.duplicatePlan = plan
                } else {
                    let report: InsightReport = try await engine.run(operation: tab.operation, jobId: id, payload: payload)
                    guard insights.job == id, report.cancelled != true else { return }
                    if !automatic || insights.folders[.growth] == nil { insights.reports[tab] = report }
                }
            } catch {
                if insights.job == id { bannerError = error.localizedDescription }
            }
        }
    }
    func loadGrowthPreferences() {
        Task {
            do { growthPreferences = try await engine.run(operation: "growth-settings") }
            catch { bannerError = error.localizedDescription }
        }
    }
    func changeGrowth(recording: Bool? = nil, keepDays: Int? = nil, clear: Bool = false) {
        guard let settings = growthPreferences, !isUpdatingHistory, !isExecutingMutation, insights.activeTab != .growth else { return }
        let options: [String: Any] = ["recording": recording ?? settings.recording, "keepDays": keepDays ?? settings.keepDays]
        let params: [String: Any] = clear ? ["confirmClear": true] : ["preferences": options]
        historyAction = clear ? "正在清除容量历史…" : "正在保存记录设置…"
        isUpdatingHistory = true
        Task {
            defer { isUpdatingHistory = false; historyAction = nil }
            do {
                growthPreferences = try await engine.run(operation: clear ? "growth-clear" : "growth-save", payload: params)
                insights.reports[.growth] = nil
                toastMessage = clear ? "已清除 Orbit 容量历史，原文件未变。" : "已更新容量记录设置。"
            } catch { bannerError = error.localizedDescription; loadGrowthPreferences() }
        }
    }
    func scheduleGrowth() {
        samplingTask?.cancel()
        samplingTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(3))
            while !Task.isCancelled {
                guard self != nil else { return }
                if self?.isExecutingMutation == false && self?.insights.job == nil && self?.isUpdatingHistory == false && self?.growthPreferences != nil {
                    self?.runInsight(automatic: true)
                }
                try? await Task.sleep(for: .seconds(900))
            }
        }
    }
    func confirmDuplicates() {
        if let plan = insights.duplicatePlan, plan.kind == "deduplicate", plan.effect == "deduplicate" {
            presentConfirmation(plan, selection: insights.selected.intersection(Set(insights.eligible.map(\.id))))
        }
    }
}
