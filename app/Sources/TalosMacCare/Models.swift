import Foundation

enum SidebarPage: String, CaseIterable, Identifiable {
    case cockpit, clean, disk, apps, settings
    var id: String { rawValue }
    static var primaryPages: [SidebarPage] { [.cockpit, .clean, .disk, .apps] }
    var title: String { switch self { case .cockpit: "驾驶舱"; case .clean: "空间气泡"; case .disk: "磁盘轮盘"; case .apps: "应用与端口"; case .settings: "设置" } }
    var symbolName: String { switch self { case .cockpit: "gauge.with.dots.needle.33percent"; case .clean: "bubbles.and.sparkles"; case .disk: "circle.hexagongrid.circle"; case .apps: "square.grid.2x2"; case .settings: "gearshape.fill" } }
}

enum DiskSubMode: String, CaseIterable, Identifiable {
    case sunburst, artifacts
    var id: String { rawValue }
    var title: String { self == .sunburst ? "旭日轮盘" : "构建产物雷达" }
}

enum AppsSubTab: String, CaseIterable, Identifiable {
    case uninstall, orphans, devTools, ports, startup, updates
    var id: String { rawValue }
    var title: String { switch self { case .uninstall: "应用卸载"; case .orphans: "孤立残留"; case .devTools: "开发工具"; case .ports: "端口与进程"; case .startup: "启动项"; case .updates: "更新中心" } }
}

struct EngineErrorBody: Decodable { let code, message: String; let retryable: Bool? }
struct EngineResponse<T: Decodable>: Decodable { let ok: Bool; let protocolVersion: Int; let operation: String; let jobId: String?; let generatedAt: String; let data: T?; let error: EngineErrorBody? }
struct ProgressEvent: Decodable { let type, jobId, phase, timestamp: String; let sequence, completed, total: UInt64; let currentTitle, message: String? }
struct GateStatus: Decodable { let locked, staleFromPreviousBoot: Bool; let planId, jobId, reason: String? }

struct SystemStatusSnapshot: Decodable {
    let sampledAt, hostName, osVersion: String
    let cpu: CpuMetric; let gpu: GpuMetric; let memory: MemoryMetric; let battery: BatteryMetric
    let disk: DiskMetric; let network: NetworkMetric; let thermal: ThermalMetric
    let topCpuProcesses, topMemoryProcesses: [ProcessEntry]
    let highCpuAlert: Bool; let warnings: [String]
}
struct CpuMetric: Decodable { let brand: String; let usagePercent, loadAvg1m, loadAvg5m, loadAvg15m: Double; let logicalCores: Int; let physicalCores: Int? }
struct GpuMetric: Decodable { let model: String?; let utilizationPercent, rendererPercent: Double? }
struct MemoryMetric: Decodable { let totalBytes, usedBytes, availableBytes, swapTotalBytes, swapUsedBytes: UInt64; let usagePercent: Double }
struct BatteryMetric: Decodable { let present: Bool; let levelPercent, healthPercent, temperatureCelsius: Double?; let isCharging, externalConnected: Bool?; let cycleCount, designCapacityMah, maxCapacityMah, timeRemainingMins: Int? }
struct DiskMetric: Decodable { let mountPoint: String; let totalBytes, availableBytes, usedBytes: UInt64; let usagePercent: Double }
struct NetworkMetric: Decodable { let rxBytesPerSec, txBytesPerSec: UInt64; let activeInterface: String? }
struct ThermalMetric: Decodable { let cpuTempCelsius, batteryTempCelsius: Double?; let fanRpm: Int?; let note: String? }
struct ProcessEntry: Decodable, Identifiable { let pid: UInt32; let name: String; let cpuPercent: Double; let memoryBytes: UInt64; let exePath: String?; var id: UInt32 { pid } }

struct DiskEntry: Decodable, Identifiable { let id, name, path: String; let isDir, protected: Bool; let bytes, fileCount, permissionGaps: UInt64; let percentOfParent: Double; let protectedReason: String? }
struct DiskScanResult: Decodable { let rootPath, accountingNote: String; let totalBytes, totalFiles, permissionGaps: UInt64; let gapSamples: [String]; let entries: [DiskEntry]; let cancelled: Bool }

struct InstalledApp: Decodable, Identifiable { let id, name, bundleId, version, path: String; let bytes: UInt64; let running, protected: Bool; let protectedReason: String? }
struct AppsListPayload: Decodable { let apps: [InstalledApp] }
struct DevToolEntry: Decodable, Identifiable { let id, name, category, version, path, manager: String; var latestVersion: String?; let brewFormula: String?; var hasUpdate: Bool }
struct DevToolsPayload: Decodable { let tools: [DevToolEntry] }
struct StartupEntry: Decodable, Identifiable { let id, label, path, domain, reason: String; let program: String?; let enabled, manageable, programExists: Bool }
struct StartupListPayload: Decodable { let items: [StartupEntry] }
struct DevPortEntry: Decodable, Identifiable { let id, processName, address, category, reason: String; let pid: UInt32; let port: UInt16; let memoryBytes: UInt64; let cpuPercent: Double; let manageable: Bool; let commandLine: String? }
struct DevPortsPayload: Decodable { let ports: [DevPortEntry] }
struct StopProcessResult: Decodable { let pid: UInt32; let ok: Bool; let message: String }

struct AiAssetEntry: Decodable, Identifiable { let id, name, category, path, note: String; let bytes: UInt64; let protected: Bool }
struct AiAssetAuditReport: Decodable { let protectedBytes, cleanableBytes, totalBytes: UInt64; let items: [AiAssetEntry] }
struct UserSettingsPayload: Decodable { let customProtectedPaths: [String] }

struct PlanItemMetadata: Decodable {
    let targetVersion, currentVersion, token, provider: String?
}
struct PlanItem: Decodable, Identifiable {
    let id, title, category: String; let group, path, reason: String?; let bytes: UInt64
    let protected, selectedByDefault, requiresAdmin: Bool
    let metadata: PlanItemMetadata?
}
struct PlanPayload: Decodable, Identifiable {
    let planId, kind, effect: String; let expiresInSecs, totalBytes: UInt64; let items: [PlanItem]; let warnings: [String]
    var id: String { planId }
    var effectSummary: String {
        switch effect {
        case "trash": "所选项目会安全移入废纸篓，可在 Finder 随时恢复。"
        case "update": "由本机 Homebrew 执行版本绑定更新；更新前请退出对应应用。"
        case "enable-startup": "仅启用所选的当前用户域启动项，并核实持久状态。"
        case "disable-startup": "仅停用所选的当前用户域启动项（不删除 plist），并核实持久状态。"
        default: "仅执行你已勾选确认的项目。"
        }
    }
}
struct ExecutionItemResult: Decodable, Identifiable {
    let id, title, status, message: String; let bytes: UInt64
    var statusLabel: String { switch status { case "success": "已完成"; case "skipped": "已跳过"; case "cancelled": "已停止"; case "partial": "部分完成"; default: "失败" } }
}
struct ExecutionSummary: Decodable, Identifiable {
    let planId, kind, journalPath: String; let results: [ExecutionItemResult]
    let succeeded, skipped, failed, cancelled, partial: Int; let reclaimedBytes: UInt64; let replayAllowed: Bool
    var id: String { planId }
}
