import AppKit
import Foundation
import SwiftUI

@MainActor
final class AppState: ObservableObject {
    let engine = EngineClient()

    @Published var selectedPage: SidebarPage = .cockpit
    @Published var isDarkMode: Bool = UserDefaults.standard.object(forKey: "orbit.isDarkMode") as? Bool ?? true {
        didSet { UserDefaults.standard.set(isDarkMode, forKey: "orbit.isDarkMode") }
    }
    var theme: TalosTheme { TalosTheme.load(isDark: isDarkMode) }

    @Published var gateStatus: GateStatus?
    @Published var bannerError: String?
    @Published var toastMessage: String?

    @Published var status: SystemStatusSnapshot?
    @Published var cpuHistory: [Double] = []
    @Published var memHistory: [Double] = []
    @Published var rxHistory: [Double] = []
    @Published var txHistory: [Double] = []
    @Published var isWatchingStatus = false
    @Published var isRefreshingStatus = false
    @Published var monitorIntervalMs: Int = {
        let saved = UserDefaults.standard.integer(forKey: "orbit.monitorIntervalMs")
        return (1000...15000).contains(saved) ? saved : 2500
    }() {
        didSet { UserDefaults.standard.set(monitorIntervalMs, forKey: "orbit.monitorIntervalMs") }
    }
    @Published var processSortByCPU = true

    @Published var cleanPlan: PlanPayload?
    @Published var selectedCleanIds: Set<String> = []
    @Published var isScanningClean = false

    @Published var diskMode: DiskSubMode = .sunburst
    @Published var diskPath = NSHomeDirectory()
    @Published var diskTrail = [NSHomeDirectory()]
    @Published var diskResult: DiskScanResult?
    @Published var isScanningDisk = false
    @Published var diskScanJobId: String?
    @Published var selectedDiskPaths: Set<String> = []

    @Published var artifactsPlan: PlanPayload?
    @Published var selectedArtifactIds: Set<String> = []
    @Published var isScanningArtifacts = false

    @Published var appsSubTab: AppsSubTab = .uninstall
    @Published var appsBubbleMode = false
    @Published var installedApps: [InstalledApp] = []
    @Published var selectedAppPaths: Set<String> = []
    @Published var isLoadingApps = false
    @Published var appSearchText = ""

    @Published var devTools: [DevToolEntry] = []
    @Published var isLoadingDevTools = false
    @Published var devPorts: [DevPortEntry] = []
    @Published var isLoadingPorts = false
    @Published var startupEntries: [StartupEntry] = []
    @Published var isLoadingStartup = false
    @Published var updatesPlan: PlanPayload?
    @Published var selectedUpdateIds: Set<String> = []
    @Published var isScanningUpdates = false

    @Published var pendingConfirmPlan: PlanPayload?
    @Published var pendingConfirmIds: [String] = []
    @Published var isExecutingMutation = false
    @Published var activeMutationJobId: String?
    @Published var activeProgress: ProgressEvent?
    @Published var latestExecutionSummary: ExecutionSummary?

    private var didBootstrap = false

    func bootstrap() {
        guard !didBootstrap else { return }
        didBootstrap = true
        refreshGateStatus()
        startLiveMonitor()
        // 启动后后台静默预热核心数据，切换任意页面实现 0ms 秒开
        Task {
            try? await Task.sleep(nanoseconds: 250_000_000)
            loadInstalledApps()
            loadDevTools()
            loadDevPorts()
            scanClean()
        }
    }

    func shutdown() { engine.terminateAll() }
    func refreshGateStatus() { Task { if let gs: GateStatus = try? await engine.run(operation: "gate-status") { gateStatus = gs } } }
    func runSmartCheckup() { scanClean(); scanBuildArtifacts(); loadDevPorts() }

    private func fetch<T: Decodable>(_ op: String, payload: [String: Any] = [:], flag: ReferenceWritableKeyPath<AppState, Bool>, onSuccess: @escaping (T) -> Void) {
        guard !self[keyPath: flag] else { return }
        self[keyPath: flag] = true; bannerError = nil
        Task {
            defer { self[keyPath: flag] = false }
            do { onSuccess(try await engine.run(operation: op, payload: payload)) }
            catch { bannerError = error.localizedDescription }
        }
    }

    private func prepareConfirm(_ op: String, payload: [String: Any]) {
        bannerError = nil
        Task {
            do {
                let plan: PlanPayload = try await engine.run(operation: op, payload: payload)
                pendingConfirmPlan = plan
                pendingConfirmIds = plan.items.filter { !$0.protected }.map(\.id)
            } catch { bannerError = error.localizedDescription }
        }
    }

    // 1. 遥测
    func refreshStatusOnce() { fetch("status", flag: \.isRefreshingStatus) { self.recordStatus($0) } }
    func startLiveMonitor() {
        guard !isWatchingStatus else { return }
        isWatchingStatus = true
        engine.startStatusWatch(intervalMs: monitorIntervalMs, onSnapshot: { [weak self] s in Task { @MainActor in self?.recordStatus(s) } }, onStop: { [weak self] in Task { @MainActor in self?.isWatchingStatus = false } })
    }
    func updateMonitorInterval(_ ms: Int) {
        monitorIntervalMs = ms
        if isWatchingStatus {
            stopLiveMonitor()
            startLiveMonitor()
        }
    }
    func stopLiveMonitor() { engine.stopStatusWatch(); isWatchingStatus = false }
    private func recordStatus(_ s: SystemStatusSnapshot) {
        status = s
        func push(_ arr: inout [Double], _ v: Double) { arr.append(v); if arr.count > 40 { arr.removeFirst() } }
        push(&cpuHistory, s.cpu.usagePercent); push(&memHistory, s.memory.usagePercent)
        push(&rxHistory, Double(s.network.rxBytesPerSec) / 1024); push(&txHistory, Double(s.network.txBytesPerSec) / 1024)
    }

    // 2. 空间气泡
    func scanClean() {
        fetch("clean-plan", flag: \.isScanningClean) { (p: PlanPayload) in
            self.cleanPlan = p
            self.selectedCleanIds = Set(p.items.filter { $0.selectedByDefault && !$0.protected }.map(\.id))
        }
    }
    func openCleanConfirm() {
        guard let p = cleanPlan else { return }
        let ids = p.items.filter { selectedCleanIds.contains($0.id) && !$0.protected }.map(\.id)
        if !ids.isEmpty { pendingConfirmPlan = p; pendingConfirmIds = ids }
    }

    // 3. 磁盘旭日轮盘 & 构建产物
    func scanDisk(path: String? = nil) {
        let target = path ?? diskPath
        if let old = diskScanJobId { engine.cancelJob(id: old) }
        let jobId = "disk-\(UUID().uuidString.prefix(8))"
        diskScanJobId = jobId; diskPath = target; selectedDiskPaths.removeAll(); isScanningDisk = true; bannerError = nil
        if diskTrail.last != target {
            if let idx = diskTrail.firstIndex(of: target) { diskTrail = Array(diskTrail.prefix(through: idx)) } else { diskTrail.append(target) }
        }
        Task {
            defer { if diskScanJobId == jobId { isScanningDisk = false; diskScanJobId = nil } }
            do {
                let res: DiskScanResult = try await engine.run(operation: "disk-scan", jobId: jobId, payload: ["path": target])
                if !res.cancelled { diskResult = res }
            } catch EngineClientError.cancelled { return }
            catch { bannerError = error.localizedDescription }
        }
    }
    func goUpDiskDirectory() { guard diskTrail.count > 1 else { return }; diskTrail.removeLast(); if let p = diskTrail.last { scanDisk(path: p) } }
    func cancelDiskScan() { if let j = diskScanJobId { engine.cancelJob(id: j); isScanningDisk = false; diskScanJobId = nil } }
    func chooseDiskDirectory() {
        let p = NSOpenPanel(); p.canChooseDirectories = true; p.canChooseFiles = false; p.prompt = "分析此目录"
        if p.runModal() == .OK, let u = p.url { diskTrail = [u.path]; scanDisk(path: u.path) }
    }
    func prepareDiskTrashConfirm() { if !selectedDiskPaths.isEmpty { prepareConfirm("disk-trash-plan", payload: ["root": diskPath, "paths": Array(selectedDiskPaths)]) } }
    func scanBuildArtifacts() {
        fetch("artifacts-plan", flag: \.isScanningArtifacts) { (p: PlanPayload) in
            self.artifactsPlan = p
            self.selectedArtifactIds = Set(p.items.filter { $0.selectedByDefault && !$0.protected }.map(\.id))
        }
    }
    func openArtifactsConfirm() {
        guard let p = artifactsPlan else { return }
        let ids = p.items.filter { selectedArtifactIds.contains($0.id) && !$0.protected }.map(\.id)
        if !ids.isEmpty { pendingConfirmPlan = p; pendingConfirmIds = ids }
    }

    // 4. 应用、开发工具、端口、启动项、更新
    func loadInstalledApps() { fetch("apps-list", flag: \.isLoadingApps) { (r: AppsListPayload) in self.installedApps = r.apps } }
    func prepareUninstallConfirm() { if !selectedAppPaths.isEmpty { prepareConfirm("uninstall-plan", payload: ["paths": Array(selectedAppPaths)]) } }
    func loadDevTools() { fetch("dev-tools", flag: \.isLoadingDevTools) { (r: DevToolsPayload) in self.devTools = r.tools; self.mergeUpdatesIntoDevTools() } }
    func loadDevPorts() { fetch("dev-ports", flag: \.isLoadingPorts) { (r: DevPortsPayload) in self.devPorts = r.ports } }
    func loadStartupItems() { fetch("startup-list", flag: \.isLoadingStartup) { (r: StartupListPayload) in self.startupEntries = r.items } }
    func prepareStartupToggle(entry: StartupEntry, enable: Bool) { prepareConfirm("startup-plan", payload: ["labels": [entry.label], "enable": enable]) }
    func stopDevProcess(pid: UInt32) {
        bannerError = nil
        Task {
            do {
                let res: StopProcessResult = try await engine.run(operation: "stop-dev-process", payload: ["pid": Int(pid)])
                toastMessage = res.message
                try? await Task.sleep(nanoseconds: 350_000_000)
                loadDevPorts()
            } catch { bannerError = error.localizedDescription }
        }
    }
    func scanAppUpdates() {
        fetch("updates-plan", flag: \.isScanningUpdates) { (p: PlanPayload) in
            self.updatesPlan = p
            self.selectedUpdateIds = Set(p.items.map(\.id))
            self.mergeUpdatesIntoDevTools()
        }
    }
    func openUpdatesConfirm() {
        guard let p = updatesPlan else { return }
        let ids = p.items.filter { selectedUpdateIds.contains($0.id) }.map(\.id)
        if !ids.isEmpty { pendingConfirmPlan = p; pendingConfirmIds = ids }
    }
    private func mergeUpdatesIntoDevTools() {
        guard let plan = updatesPlan else { return }
        var map: [String: String] = [:]
        for item in plan.items where item.id.hasPrefix("brew-formula-") {
            let name = item.metadata?.token ?? String(item.id.dropFirst("brew-formula-".count))
            if let ver = item.metadata?.targetVersion, !ver.isEmpty {
                map[name] = ver
            } else if let arrow = item.title.range(of: "→ ") {
                map[name] = item.title[arrow.upperBound...].trimmingCharacters(in: CharacterSet(charactersIn: ") "))
            }
        }
        for i in devTools.indices {
            if let f = devTools[i].brewFormula, let latest = map[f] {
                devTools[i].latestVersion = latest; devTools[i].hasUpdate = true
            }
        }
    }

    // 5. 统一签名计划执行
    func confirmAndExecutePendingPlan() {
        guard !isExecutingMutation, let plan = pendingConfirmPlan, !pendingConfirmIds.isEmpty else { return }
        let (planId, kind, ids) = (plan.planId, plan.kind, pendingConfirmIds)
        pendingConfirmPlan = nil; pendingConfirmIds = []
        let jobId = "exec-\(UUID().uuidString.prefix(8))"
        isExecutingMutation = true; activeMutationJobId = jobId; activeProgress = nil; bannerError = nil
        Task {
            defer { isExecutingMutation = false; activeMutationJobId = nil; activeProgress = nil; refreshGateStatus() }
            do {
                latestExecutionSummary = try await engine.run(
                    operation: "execute", jobId: jobId, payload: ["planId": planId, "selectedIds": ids],
                    onProgress: { [weak self] ev in Task { @MainActor in self?.activeProgress = ev } }
                )
                switch kind {
                case "clean": scanClean()
                case "build-artifacts": scanBuildArtifacts()
                case "disk-trash": selectedDiskPaths.removeAll(); scanDisk(path: diskPath)
                case "uninstall": selectedAppPaths.removeAll(); loadInstalledApps()
                case "app-update": scanAppUpdates(); loadDevTools()
                case "startup-enable", "startup-disable": loadStartupItems()
                default: break
                }
            } catch { bannerError = error.localizedDescription }
        }
    }
    func cancelActiveMutation() { if let j = activeMutationJobId { engine.cancelJob(id: j) } }
}
