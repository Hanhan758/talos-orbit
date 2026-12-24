import AppKit
import Foundation
import SwiftUI

enum AppIconVariant: String, CaseIterable, Identifiable {
    case ring
    case orbit
    case classic
    case happy
    case radar
    case gem
    case wedge

    var id: String { rawValue }

    var title: String {
        switch self {
        case .ring: return "TALOS 环"
        case .orbit: return "经典星轨"
        case .classic: return "纯净待机"
        case .happy: return "微笑守护"
        case .radar: return "扫描巡检"
        case .gem: return "菱形晶核"
        case .wedge: return "三角先锋"
        }
    }

    var subtitle: String {
        switch self {
        case .ring: return "正式标志 · 单色"
        case .orbit: return "Orbit 星环 · 奶油白球"
        case .classic: return "原版极简炭黑"
        case .happy: return "笑眼 · 暖光微腮"
        case .radar: return "圆睁 · 科技青环"
        case .gem: return "Gem 晶核 · 紫电环"
        case .wedge: return "Wedge 轮廓 · 琥珀光"
        }
    }

    private static var appImageCache: [AppIconVariant: NSImage] = [:]
    private static var menuBarImageCache: [AppIconVariant: NSImage] = [:]

    var appIconImage: NSImage? {
        if let cached = Self.appImageCache[self] { return cached }
        guard let url = Self.locateIconURL(fileName: "icon-\(rawValue).png"),
              let img = NSImage(contentsOf: url) else { return nil }
        Self.appImageCache[self] = img
        return img
    }

    var menuBarIconImage: NSImage? {
        if let cached = Self.menuBarImageCache[self] { return cached }
        guard let url = Self.locateIconURL(fileName: "menubar-\(rawValue).png"),
              let img = NSImage(contentsOf: url) else { return nil }
        img.isTemplate = true
        img.size = NSSize(width: 18, height: 18)
        Self.menuBarImageCache[self] = img
        return img
    }

    static func locateIconURL(fileName: String) -> URL? {
        if let res = Bundle.main.resourceURL {
            let bundled = res.appendingPathComponent("AppIcons/\(fileName)")
            if FileManager.default.fileExists(atPath: bundled.path) { return bundled }
        }
        let devPath = URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
            .appendingPathComponent("Resources/AppIcons/\(fileName)")
        if FileManager.default.fileExists(atPath: devPath.path) { return devPath }
        return nil
    }
}

enum OrbitAppearance: String, CaseIterable, Identifiable {
    case system, light, dark

    var id: String { rawValue }
    var label: String {
        switch self {
        case .system: "跟随系统"
        case .light: "浅色"
        case .dark: "深色"
        }
    }

    var scheme: ColorScheme? {
        switch self {
        case .system: nil
        case .light: .light
        case .dark: .dark
        }
    }

    static var saved: Self {
        let defaults = UserDefaults.standard
        return resolve(preference: defaults.string(forKey: "orbit.appearance"),
                       legacyDark: defaults.object(forKey: "orbit.isDarkMode") as? Bool)
    }

    static func resolve(preference: String?, legacyDark: Bool?) -> Self {
        if let preference, let choice = Self(rawValue: preference) { return choice }
        if let legacyDark { return legacyDark ? .dark : .light }
        return .light
    }
}

enum OrbitPermissionBoundary {
    /// 被动权限状态检测绝不触碰受 TCC 弹窗保护的用户个人目录。
    static let neverPassivelyProbedUserFolders = ["Documents", "Desktop", "Downloads"]

    /// 通过受 TCC 完全磁盘访问保护的 `~/Library/Safari`（回退 `~/Library/Mail`）执行无弹窗被动可读性检测。
    static func detectFullDiskAccess(homeDirectory: String = NSHomeDirectory()) -> Bool {
        let fm = FileManager.default
        let candidates = [
            homeDirectory + "/Library/Safari",
            homeDirectory + "/Library/Mail",
        ]
        for path in candidates {
            var isDir: ObjCBool = false
            guard fm.fileExists(atPath: path, isDirectory: &isDir), isDir.boolValue else {
                continue
            }
            return (try? fm.contentsOfDirectory(atPath: path)) != nil
        }
        return false
    }

    static func locatePrivacyWhitepaperURL(
        bundle: Bundle = .main,
        workingDirectory: String = FileManager.default.currentDirectoryPath
    ) -> URL? {
        let fm = FileManager.default
        if let bundled = bundle.url(forResource: "PRIVACY", withExtension: "md"),
           fm.isReadableFile(atPath: bundled.path) {
            return bundled
        }
        var dir = URL(fileURLWithPath: workingDirectory)
        for _ in 0..<4 {
            let candidate = dir.appendingPathComponent("PRIVACY.md")
            if fm.isReadableFile(atPath: candidate.path) {
                return candidate
            }
            dir.deleteLastPathComponent()
        }
        return nil
    }
}

@MainActor
final class AppState: ObservableObject {
    let engine = EngineClient()
    @Published var insights = InsightState()
    @Published var aiEcosystem = AiEcosystemStore()
    var samplingTask: Task<Void, Never>?

    @Published var selectedPage: SidebarPage = .cockpit {
        didSet { if selectedPage != oldValue { confirmationTicket = nil } }
    }
    @Published var appearance = OrbitAppearance.saved {
        didSet { UserDefaults.standard.set(appearance.rawValue, forKey: "orbit.appearance") }
    }
    @Published var systemScheme: ColorScheme = NSApp?.effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua ? .dark : .light
    var isDarkMode: Bool { (appearance.scheme ?? systemScheme) == .dark }

    @Published var selectedIconVariant: AppIconVariant = {
        let raw = UserDefaults.standard.string(forKey: "orbit.iconVariant") ?? AppIconVariant.ring.rawValue
        return AppIconVariant(rawValue: raw) ?? .ring
    }() {
        didSet {
            UserDefaults.standard.set(selectedIconVariant.rawValue, forKey: "orbit.iconVariant")
            applyAppIcon()
        }
    }
    @Published var useTalosBallMenuBarIcon: Bool = UserDefaults.standard.object(forKey: "orbit.useTalosBallMenuBarIcon") as? Bool ?? true {
        didSet { UserDefaults.standard.set(useTalosBallMenuBarIcon, forKey: "orbit.useTalosBallMenuBarIcon") }
    }
    @Published var haloPulseEnabled: Bool = UserDefaults.standard.object(forKey: "orbit.haloPulseEnabled") as? Bool ?? true {
        didSet { UserDefaults.standard.set(haloPulseEnabled, forKey: "orbit.haloPulseEnabled") }
    }
    var haloPulseSocketOverride: String?
    private var haloPulseDeduplicator = HaloPulseDeduplicator()
    @Published private(set) var hasFullDiskAccess: Bool = OrbitPermissionBoundary.detectFullDiskAccess()
    var theme: TalosTheme { TalosTheme.load(isDark: isDarkMode) }

    func refreshPermissionStatus() {
        hasFullDiskAccess = OrbitPermissionBoundary.detectFullDiskAccess()
    }

    func openSystemPrivacyPane(_ anchor: String) {
        guard let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?\(anchor)") else {
            return
        }
        if !NSWorkspace.shared.open(url) {
            bannerError = "未能直接打开系统设置，请前往「系统设置 → 隐私与安全性」查看。"
        }
    }

    @discardableResult
    func emitHaloPulse(mood: String, text: String) -> Bool {
        guard haloPulseEnabled else { return false }
        return HaloPulseBroadcaster.send(mood: mood, text: text, socketPath: haloPulseSocketOverride)
    }

    func applyAppIcon() {
        // 默认主题使用包内 ICNS，让 Dock 和 Finder 采用相同的系统外观。
        if selectedIconVariant == .ring {
            NSApplication.shared.applicationIconImage = nil
        } else if let img = selectedIconVariant.appIconImage {
            NSApplication.shared.applicationIconImage = img
        }
    }

    @Published var gateStatus: GateStatus?
    @Published var bannerError: String?
    @Published var toastMessage: String?
    @Published var noticeMessage: String?

    @Published var status: SystemStatusSnapshot?
    @Published private(set) var monitorSamples: [MonitorSample] = []
    var cpuHistory: [Double] { monitorSamples.map(\.cpuPercent) }
    var memHistory: [Double] { monitorSamples.map(\.memory.usagePercent) }
    var rxHistory: [Double] { monitorSamples.map { Double($0.network.rxBytesPerSec) / 1024 } }
    var txHistory: [Double] { monitorSamples.map { Double($0.network.txBytesPerSec) / 1024 } }
    @Published var isWatchingStatus = false
    private var monitorSession: UUID?
    @Published var isRefreshingStatus = false
    @Published var monitorIntervalMs: Int = {
        let saved = UserDefaults.standard.integer(forKey: "orbit.monitorIntervalMs")
        return (1000...15000).contains(saved) ? saved : 2500
    }() {
        didSet { UserDefaults.standard.set(monitorIntervalMs, forKey: "orbit.monitorIntervalMs") }
    }
    @Published var monitorMetric: MonitorMetric = .cpu

    @Published var cleanPlan: PlanPayload?
    @Published var selectedCleanIds: Set<String> = []
    @Published var isScanningClean = false {
        didSet { if !isScanningClean { noticeMessage = nil } }
    }
    // 单一状态所有者：aiAudit 从 AiEcosystemStore 派生，避免双状态源漂移。
    var aiAudit: AiAssetAuditReport? { aiEcosystem.report }
    @Published var isAuditingAi = false
    @Published var customProtectedPaths: [String] = []
    @Published private(set) var savingProtection = false
    @Published var growthPreferences: GrowthPreferences?
    @Published var isUpdatingHistory = false
    @Published var historyAction: String?
    var settingsActivity: String? {
        if savingProtection { return "正在保存保护目录…" }
        return isUpdatingHistory ? historyAction : nil
    }

    var diskMode: DiskSubMode {
        if case .disk(let mode) = selectedPage { return mode }
        return .sunburst
    }
    @Published var diskPath = NSHomeDirectory()
    @Published var diskTrail = [NSHomeDirectory()]
    @Published var diskResult: DiskScanResult?
    @Published var isScanningDisk = false
    @Published var diskScanJobId: String?
    @Published var selectedDiskPaths: Set<String> = [] {
        didSet { if selectedDiskPaths != oldValue { confirmationTicket = nil } }
    }

    @Published var artifactsPlan: PlanPayload?
    @Published var selectedArtifactIds: Set<String> = []
    @Published var isScanningArtifacts = false

    var appsSubTab: AppsSubTab {
        get {
            if case .apps(let tab) = selectedPage { return tab }
            return .uninstall
        }
        set { selectedPage = .apps(newValue) }
    }
    @Published var appsBubbleMode = false
    @Published var installedApps: [InstalledApp] = []
    @Published var selectedAppPaths: Set<String> = [] {
        didSet { if selectedAppPaths != oldValue { confirmationTicket = nil } }
    }
    @Published var isLoadingApps = false
    @Published var appSearchText = ""
    @Published var orphansPlan: PlanPayload?
    @Published var selectedOrphanIds: Set<String> = []
    @Published var isScanningOrphans = false

    @Published var devTools: [DevToolEntry] = []
    @Published var isLoadingDevTools = false
    @Published var devPorts: [DevPortEntry] = []
    @Published var isLoadingPorts = false
    @Published var startupEntries: [StartupEntry] = []
    @Published var isLoadingStartup = false
    @Published var updatesPlan: PlanPayload? {
        didSet {
            updateReport = updatesPlan.map(UpdateReport.init)
            selectedUpdateIds.removeAll()
            mergeUpdatesIntoDevTools()
        }
    }
    private(set) var updateReport: UpdateReport?
    @Published var selectedUpdateIds: Set<String> = []
    @Published var isScanningUpdates = false

    private var confirmationTicket: UUID? {
        didSet { if confirmationTicket == nil { preparingAction = nil } }
    }
    @Published private(set) var preparingAction: String?
    private(set) var pendingOperation: OperationKind = .other
    @Published var pendingConfirmPlan: PlanPayload?
    @Published var pendingConfirmIds: [String] = []
    @Published private(set) var activity: MutationActivity?
    var isExecutingMutation: Bool { activity != nil }
    var activeMutationJobId: String? { activity?.jobID }
    var activeProgress: ProgressEvent? { activity?.progress }
    var isCleaningAI: Bool { activity?.operation == .aiClean }
    private(set) var resultActivity: MutationActivity?
    @Published var latestExecutionSummary: ExecutionSummary? {
        didSet { if latestExecutionSummary == nil { resultActivity = nil } }
    }

    private var didBootstrap = false

    func bootstrap() {
        guard !didBootstrap else { return }
        didBootstrap = true
        applyAppIcon()
        refreshGateStatus()
        startLiveMonitor()
        scheduleGrowth()
        // 优先获取首页的缓存统计，再预加载其余只读列表。
        Task {
            try? await Task.sleep(nanoseconds: 250_000_000)
            loadUserSettings()
            scanClean()
            auditAiAssets()
            loadInstalledApps()
            loadDevPorts()
            loadGrowthPreferences()
        }
    }

    func shutdown() { samplingTask?.cancel(); engine.terminateAll() }
    func refreshGateStatus() { Task { if let gs: GateStatus = try? await engine.run(operation: "gate-status") { gateStatus = gs } } }
    func runSmartCheckup() { scanClean(); auditAiAssets(); scanBuildArtifacts(); loadDevPorts() }

    private func fetch<T: Decodable>(_ op: String, payload: [String: Any] = [:], flag: ReferenceWritableKeyPath<AppState, Bool>, onSuccess: @escaping (T) -> Void) {
        guard !self[keyPath: flag] else { return }
        self[keyPath: flag] = true; bannerError = nil
        Task {
            defer { self[keyPath: flag] = false }
            do { onSuccess(try await engine.run(operation: op, payload: payload)) }
            catch { bannerError = error.localizedDescription }
        }
    }

    private var canPresentConfirmation: Bool {
        pendingConfirmPlan == nil && latestExecutionSummary == nil && !savingProtection && !isExecutingMutation && gateStatus?.locked != true
    }

    func presentConfirmation(_ plan: PlanPayload, selection: Set<String>? = nil, aiCleanup: Bool = false) {
        guard canPresentConfirmation else { return }
        confirmationTicket = nil
        noticeMessage = nil
        let ids = plan.items.filter { !$0.protected && (selection?.contains($0.id) ?? true) }.map(\.id)
        guard !ids.isEmpty else {
            bannerError = "没有可操作的项目，请刷新列表后重新选择。"
            return
        }
        pendingOperation = OperationKind(kind: plan.kind, effect: plan.effect, aiCleanup: aiCleanup)
        pendingConfirmIds = ids
        pendingConfirmPlan = plan
    }

    private func prepareConfirm(_ op: String, payload: [String: Any]) {
        guard canPresentConfirmation else { return }
        // 仅接受最后一次请求。切页或修改勾选后，即使恢复原选择也不重用旧回包。
        let ticket = UUID()
        confirmationTicket = ticket
        preparingAction = switch op {
        case "uninstall-plan": "正在核对卸载项目…"
        case "disk-trash-plan": "正在核对所选文件…"
        case "startup-plan": "正在核对启动项…"
        default: "正在核对操作…"
        }
        bannerError = nil
        Task {
            guard confirmationTicket == ticket else { return }
            defer { if confirmationTicket == ticket { confirmationTicket = nil } }
            do {
                let plan: PlanPayload = try await engine.run(operation: op, payload: payload)
                guard confirmationTicket == ticket else { return }
                presentConfirmation(plan)
            } catch {
                if confirmationTicket == ticket { bannerError = error.localizedDescription }
            }
        }
    }

    // 1. 遥测
    func refreshStatusOnce() { fetch("status", flag: \.isRefreshingStatus) { self.recordStatus($0) } }
    func startLiveMonitor() {
        guard !isWatchingStatus else { return }
        // 切换采样间隔时，上一条监测流可能稍后才发出停止通知。
        let session = UUID()
        monitorSession = session
        isWatchingStatus = true
        engine.startStatusWatch(intervalMs: monitorIntervalMs, onSnapshot: { [weak self] snapshot in
            Task { @MainActor in
                guard let self, self.monitorSession == session else { return }
                self.recordStatus(snapshot)
            }
        }, onStop: { [weak self] in
            Task { @MainActor in
                guard let self, self.monitorSession == session else { return }
                self.monitorSession = nil
                self.isWatchingStatus = false
                self.bannerError = EngineClient.cachedEngineBinary == nil
                    ? "未找到监测引擎，请检查应用是否完整。"
                    : "实时监测已中断，请重新连接。"
            }
        })
    }
    func updateMonitorInterval(_ ms: Int) {
        monitorIntervalMs = ms
        if isWatchingStatus {
            stopLiveMonitor()
            startLiveMonitor()
        }
    }
    func stopLiveMonitor() {
        monitorSession = nil
        engine.stopStatusWatch()
        isWatchingStatus = false
    }
    func recordStatus(_ s: SystemStatusSnapshot) {
        var samples = monitorSamples
        if samples.count == MonitorSample.capacity { samples.removeFirst() }
        samples.append(MonitorSample(s))
        monitorSamples = samples
        status = s
    }

    // 2. 空间气泡
    func scanClean() {
        guard !isScanningClean else { return }
        cleanPlan = nil
        selectedCleanIds.removeAll()
        fetch("clean-plan", flag: \.isScanningClean) { (p: PlanPayload) in
            self.applyCleanPlanResult(p)
        }
    }
    func applyCleanPlanResult(_ p: PlanPayload) {
        cleanPlan = p
        let defaultSafe = p.items.filter { $0.selectedByDefault && !$0.protected }
        selectedCleanIds = Set(defaultSafe.map(\.id))
        let safeBytes = defaultSafe.reduce(UInt64(0)) { $0 + $1.bytes }
        if haloPulseDeduplicator.shouldNotifyCleanableCache(defaultSafeBytes: safeBytes) {
            emitHaloPulse(mood: "remind", text: "Orbit 发现超过 5 GB 可安全释放缓存")
        }
    }
    func openCleanConfirm() {
        guard let p = cleanPlan else { return }
        presentConfirmation(p, selection: selectedCleanIds)
    }
    func auditAiAssets() {
        guard !isAuditingAi else { return }
        aiEcosystem.markScanning()
        isAuditingAi = true
        bannerError = nil
        Task {
            defer { isAuditingAi = false }
            do {
                let r: AiAssetAuditReport = try await engine.run(operation: "ai-assets-audit")
                self.aiEcosystem.apply(report: r)
            } catch {
                self.bannerError = error.localizedDescription
                self.aiEcosystem.markFailed(error.localizedDescription)
            }
        }
    }

    /// 一键 AI 减负：仅选中整机「🟢 放心清」的 AI 缓存，经由统一确认门禁执行
    func openSafeAiCleanupConfirm() {
        guard let plan = cleanPlan else {
            scanClean()
            noticeMessage = "正在刷新缓存，请稍后再试。"
            return
        }
        let ids = AiCleanupPolicy.safeAiCleanIds(in: plan)
        guard !ids.isEmpty else {
            noticeMessage = "暂无可安全清理的 AI 缓存。"
            return
        }
        presentConfirmation(plan, selection: ids, aiCleanup: true)
    }

    /// 按用户在 AI 生态管家中勾选的规则项发起清理确认（经由单一权威门禁）
    func openSelectedAiCleanupConfirm() {
        guard let plan = cleanPlan else {
            scanClean()
            noticeMessage = "正在刷新缓存，请稍后再试。"
            return
        }
        let wantedRules = aiEcosystem.selectedRuleIds
        let ids = Set(plan.items.compactMap { item -> String? in
            guard !item.protected, let ruleId = item.metadata?.ruleId, wantedRules.contains(ruleId) else { return nil }
            return item.id
        })
        guard !ids.isEmpty else {
            noticeMessage = "请先勾选可清理的缓存。"
            return
        }
        presentConfirmation(plan, selection: ids, aiCleanup: true)
    }

    /// 针对单个 AI 应用（或单条规则）发起安全清理确认，不绕过全局门禁
    func openAiAppCleanConfirm(appId: String, ruleId: String? = nil, tier: SafetyTier? = nil) {
        guard let plan = cleanPlan else {
            scanClean()
            noticeMessage = "正在准备清单，请稍后再试。"
            return
        }
        let ids = AiCleanupPolicy.matchingCleanIds(in: plan, appId: appId, ruleId: ruleId, tier: tier)
        guard !ids.isEmpty else {
            noticeMessage = "暂无可清理缓存，或项目已受保护。"
            return
        }
        presentConfirmation(plan, selection: ids, aiCleanup: true)
    }
    func loadUserSettings() {
        Task {
            do {
                let cfg: UserSettingsPayload = try await engine.run(operation: "settings-get")
                customProtectedPaths = cfg.customProtectedPaths
            } catch { bannerError = error.localizedDescription }
        }
    }
    func addCustomProtectedPath() {
        let p = NSOpenPanel()
        p.canChooseDirectories = true
        p.canChooseFiles = true
        p.allowsMultipleSelection = false
        p.prompt = "加入保护目录"
        if p.runModal() == .OK, let u = p.url {
            var updated = customProtectedPaths
            if !updated.contains(u.path) { updated.append(u.path) }
            saveCustomProtectedPaths(updated)
        }
    }
    func removeCustomProtectedPath(_ path: String) {
        saveCustomProtectedPaths(customProtectedPaths.filter { $0 != path })
    }
    private func saveCustomProtectedPaths(_ paths: [String]) {
        guard !savingProtection, !isExecutingMutation else { return }
        let previous = customProtectedPaths
        savingProtection = true
        Task {
            defer { savingProtection = false }
            do {
                let saved: UserSettingsPayload = try await engine.run(operation: "settings-save", payload: [
                    "customProtectedPaths": paths, "expectedPaths": previous, "confirmEmpty": paths.isEmpty
                ])
                customProtectedPaths = saved.customProtectedPaths
                let expected = paths.map { previous.contains($0) ? $0 : URL(fileURLWithPath: $0).resolvingSymlinksInPath().path }
                guard Set(saved.customProtectedPaths) == Set(expected) else {
                    bannerError = "保护范围与提交不一致，请复核。"
                    return
                }
                confirmationTicket = nil
                pendingConfirmPlan = nil
                pendingConfirmIds.removeAll()
                selectedDiskPaths.removeAll()
                selectedArtifactIds.removeAll()
                selectedOrphanIds.removeAll()
                selectedAppPaths.removeAll()
                artifactsPlan = nil; diskResult = nil
                aiEcosystem.reset()
                insights.invalidateCopies()
                if insights.job != nil { stopInsight() }
                toastMessage = "已更新自定义保护路径。"
                scanClean()
                auditAiAssets()
            } catch {
                bannerError = error.localizedDescription
                loadUserSettings()
            }
        }
    }

    // 3. 磁盘旭日轮盘 & 构建产物
    func scanDisk(path: String? = nil) {
        let target = path ?? diskPath
        if let old = diskScanJobId { engine.cancelJob(id: old) }
        let jobId = "disk-\(UUID().uuidString.prefix(8))"
        diskResult = nil
        diskScanJobId = jobId; diskPath = target; selectedDiskPaths.removeAll(); isScanningDisk = true; bannerError = nil
        if diskTrail.last != target {
            if let idx = diskTrail.firstIndex(of: target) { diskTrail = Array(diskTrail.prefix(through: idx)) } else { diskTrail.append(target) }
        }
        Task {
            defer { if diskScanJobId == jobId { isScanningDisk = false; diskScanJobId = nil } }
            do {
                let res: DiskScanResult = try await engine.run(operation: "disk-scan", jobId: jobId, payload: ["path": target])
                if diskScanJobId == jobId && !res.cancelled { diskResult = res }
            } catch EngineClientError.cancelled { return }
            catch { if diskScanJobId == jobId { bannerError = error.localizedDescription } }
        }
    }
    func goUpDiskDirectory() { guard diskTrail.count > 1 else { return }; diskTrail.removeLast(); if let p = diskTrail.last { scanDisk(path: p) } }
    func cancelDiskScan() { if let j = diskScanJobId { engine.cancelJob(id: j); diskResult = nil; isScanningDisk = false; diskScanJobId = nil } }
    func chooseDiskDirectory() {
        let p = NSOpenPanel(); p.canChooseDirectories = true; p.canChooseFiles = false; p.prompt = "分析此目录"
        if p.runModal() == .OK, let u = p.url { diskTrail = [u.path]; scanDisk(path: u.path) }
    }
    func prepareDiskTrashConfirm() {
        guard !isScanningDisk, let result = diskResult, !result.cancelled else { return }
        let paths = result.entries.filter { !$0.protected && selectedDiskPaths.contains($0.path) }.map(\.path)
        guard !paths.isEmpty else { return }
        prepareConfirm("disk-trash-plan", payload: ["root": diskPath, "paths": paths])
    }
    func scanBuildArtifacts() {
        guard !isScanningArtifacts else { return }
        artifactsPlan = nil
        selectedArtifactIds.removeAll()
        fetch("artifacts-plan", flag: \.isScanningArtifacts) { (p: PlanPayload) in
            self.artifactsPlan = p
            self.selectedArtifactIds = Set(p.items.filter { $0.selectedByDefault && !$0.protected }.map(\.id))
        }
    }
    func openArtifactsConfirm() {
        guard let p = artifactsPlan else { return }
        presentConfirmation(p, selection: selectedArtifactIds)
    }

    // 4. 应用、开发工具、端口、启动项、更新
    func loadInstalledApps() {
        if selectedPage == .apps(.uninstall) { confirmationTicket = nil }
        fetch("apps-list", flag: \.isLoadingApps) { (r: AppsListPayload) in self.installedApps = r.apps }
    }
    func prepareUninstallConfirm() {
        guard !isLoadingApps else { return }
        let paths = installedApps.filter {
            !$0.protected && !$0.running && selectedAppPaths.contains($0.path)
        }.map(\.path)
        guard !paths.isEmpty else { return }
        prepareConfirm("uninstall-plan", payload: ["paths": paths])
    }
    func scanOrphans() {
        guard !isScanningOrphans else { return }
        orphansPlan = nil
        selectedOrphanIds.removeAll()
        fetch("orphans-plan", flag: \.isScanningOrphans) { (p: PlanPayload) in
            self.orphansPlan = p
            self.selectedOrphanIds = Set(p.items.filter { $0.selectedByDefault && !$0.protected }.map(\.id))
        }
    }
    func openOrphansConfirm() {
        guard let p = orphansPlan else { return }
        presentConfirmation(p, selection: selectedOrphanIds)
    }
    func loadDevTools() { fetch("dev-tools", flag: \.isLoadingDevTools) { (r: DevToolsPayload) in self.devTools = r.tools; self.mergeUpdatesIntoDevTools() } }
    func loadDevPorts() {
        fetch("dev-ports", flag: \.isLoadingPorts) { (r: DevPortsPayload) in
            self.applyDevPortsResult(r.ports)
        }
    }
    func applyDevPortsResult(_ ports: [DevPortEntry]) {
        devPorts = ports
        if haloPulseDeduplicator.shouldNotifyOrphanPorts(ports) {
            emitHaloPulse(mood: "remind", text: "Orbit 检测到脱离宿主的孤儿监听端口")
        }
    }
    func loadStartupItems() {
        if selectedPage == .apps(.startup) { confirmationTicket = nil }
        fetch("startup-list", flag: \.isLoadingStartup) { (r: StartupListPayload) in self.startupEntries = r.items }
    }
    func prepareStartupToggle(entry: StartupEntry, enable: Bool) {
        guard !isLoadingStartup, startupEntries.contains(where: {
            $0.id == entry.id && $0.label == entry.label && $0.manageable && $0.enabled != enable
        }) else { return }
        prepareConfirm("startup-plan", payload: ["labels": [entry.label], "enable": enable])
    }
    func stopDevProcess(pid: UInt32, stopToken: String, includeChildren: Bool = false) {
        guard canPresentConfirmation else { return }
        let jobID = "stop-\(UUID().uuidString)"
        let name = devPorts.first { $0.pid == pid }?.processName ?? "PID \(pid)"
        activity = MutationActivity(jobID: jobID, operation: .stopProcess, items: [], processName: name)
        confirmationTicket = nil
        noticeMessage = nil
        bannerError = nil
        toastMessage = nil
        Task {
            defer { activity = nil; refreshGateStatus() }
            do {
                let res: StopProcessResult = try await engine.run(
                    operation: "stop-dev-process",
                    jobId: jobID,
                    payload: [
                        "pid": Int(pid),
                        "stopToken": stopToken,
                        "includeChildren": includeChildren,
                    ]
                )
                try? await Task.sleep(nanoseconds: 350_000_000)
                loadDevPorts()
                reportProcessStop(res, expectedPID: pid)
            } catch {
                bannerError = error.localizedDescription
                emitHaloPulse(mood: "sad", text: "Orbit 操作需复核")
            }
        }
    }

    func reportProcessStop(_ result: StopProcessResult, expectedPID: UInt32) {
        if result.pid != expectedPID {
            toastMessage = nil
            bannerError = "进程已变化，请刷新后核对。"
            emitHaloPulse(mood: "sad", text: "Orbit 操作需复核")
        } else if result.ok {
            bannerError = nil
            toastMessage = result.message
            emitHaloPulse(mood: "remind", text: "Orbit 已完成所选维护操作")
        } else {
            toastMessage = nil
            bannerError = result.message
            emitHaloPulse(mood: "sad", text: "Orbit 操作需复核")
        }
    }

    func reportExecutionSummaryPulse(_ summary: ExecutionSummary) {
        if summary.failed == 0 && summary.partial == 0 && summary.cancelled == 0 && summary.succeeded > 0 {
            emitHaloPulse(mood: "remind", text: "Orbit 已完成所选维护操作")
        } else {
            emitHaloPulse(mood: "sad", text: "Orbit 操作需复核")
        }
    }

    func scanAppUpdates() {
        guard !isScanningUpdates else { return }
        updatesPlan = nil
        fetch("updates-plan", flag: \.isScanningUpdates) { (p: PlanPayload) in
            self.updatesPlan = p
        }
    }
    func openUpdatesConfirm() {
        guard let p = updatesPlan, let report = updateReport else { return }
        presentConfirmation(p, selection: selectedUpdateIds.intersection(report.selectable))
    }
    func openIndividualUpdate(_ id: String) {
        guard let p = updatesPlan, updateReport?.interactive.contains(id) == true else { return }
        presentConfirmation(p, selection: [id])
    }

    private func mergeUpdatesIntoDevTools() {
        for i in devTools.indices {
            let latest = updateReport?.latest(for: devTools[i])
            devTools[i].latestVersion = latest
            devTools[i].hasUpdate = latest != nil
        }
    }

    private func isCurrentPlanSnapshot(planId: String, kind: String) -> Bool {
        let current: PlanPayload?
        switch kind {
        case "clean": current = cleanPlan
        case "build-artifacts": current = artifactsPlan
        case "orphans": current = orphansPlan
        case "app-update": current = updatesPlan
        case "deduplicate": current = insights.duplicatePlan
        default: return true
        }
        return current?.planId == planId
    }

    // 5. 统一签名计划执行
    func confirmAndExecutePendingPlan() {
        guard !isExecutingMutation, gateStatus?.locked != true, let plan = pendingConfirmPlan, !pendingConfirmIds.isEmpty else { return }
        let allowed = Set(plan.items.filter { !$0.protected }.map(\.id))
        guard Set(pendingConfirmIds).isSubset(of: allowed) else { return }
        let (planId, kind, ids) = (plan.planId, plan.kind, pendingConfirmIds)
        guard isCurrentPlanSnapshot(planId: planId, kind: kind) else {
            pendingConfirmPlan = nil
            pendingConfirmIds = []
            bannerError = "计划已过期或已重新扫描，请重新核对后再执行。"
            return
        }
        let taskKind = OperationKind(kind: kind, effect: plan.effect, aiCleanup: pendingOperation == .aiClean)
        let selected = Set(ids)
        let jobId = "exec-\(UUID().uuidString)"
        activity = MutationActivity(jobID: jobId, operation: taskKind,
                                    items: plan.items.filter { selected.contains($0.id) })
        pendingConfirmPlan = nil; pendingConfirmIds = []
        bannerError = nil; noticeMessage = nil; toastMessage = nil
        Task {
            defer {
                if activity?.jobID == jobId { activity = nil }
                refreshGateStatus()
            }
            do {
                var request: [String: Any] = ["planId": planId, "selectedIds": ids]
                if kind == "app-update" { request["confirmUpdates"] = true }
                let summary: ExecutionSummary = try await engine.run(
                    operation: "execute", jobId: jobId, payload: request,
                    onProgress: { [weak self] ev in Task { @MainActor in self?.recordProgress(ev) } }
                )
                guard activity?.jobID == jobId else { return }
                resultActivity = activity
                latestExecutionSummary = summary
                reportExecutionSummaryPulse(summary)
                switch kind {
                case "deduplicate":
                    insights.invalidateCopies()
                    if selectedPage == .insights && insights.tab == .copies { runInsight() }
                case "clean": scanClean(); auditAiAssets()
                case "build-artifacts": scanBuildArtifacts()
                case "disk-trash": selectedDiskPaths.removeAll(); scanDisk(path: diskPath)
                case "uninstall": selectedAppPaths.removeAll(); loadInstalledApps()
                case "orphans": selectedOrphanIds.removeAll(); scanOrphans()
                case "app-update": scanAppUpdates(); loadDevTools()
                case "startup-enable", "startup-disable": loadStartupItems()
                default: break
                }
            } catch EngineClientError.cancelled {
                noticeMessage = "操作已停止。"
            } catch { bannerError = error.localizedDescription }
        }
    }
    func recordProgress(_ event: ProgressEvent) {
        guard activity?.jobID == event.jobId else { return }
        activity?.accept(event)
    }
    func cancelActiveMutation() {
        guard let active = activity, active.canCancel else { return }
        activity?.requestCancellation()
        engine.cancelJob(id: active.jobID)
    }
}
