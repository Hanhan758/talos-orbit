import Foundation

/// 按任务而非当前页面决定操作提示。同一个 trash 效果可能来自五种不同的操作。
enum OperationKind: Equatable {
    case update, uninstall, startupEnable, startupDisable, deduplicate
    case clean, aiClean, artifacts, orphans, diskTrash, stopProcess, other

    init(kind: String, effect: String, aiCleanup: Bool = false) {
        switch kind {
        case "app-update": self = .update
        case "uninstall": self = .uninstall
        case "startup-enable": self = .startupEnable
        case "startup-disable": self = .startupDisable
        case "deduplicate": self = .deduplicate
        case "clean": self = aiCleanup ? .aiClean : .clean
        case "build-artifacts": self = .artifacts
        case "orphans": self = .orphans
        case "disk-trash": self = .diskTrash
        default:
            switch effect {
            case "update": self = .update
            case "deduplicate": self = .deduplicate
            case "enable-startup": self = .startupEnable
            case "disable-startup": self = .startupDisable
            case "trash": self = .diskTrash
            default: self = .other
            }
        }
    }

    private var labels: (progress: String, confirm: String, result: String, symbol: String) {
        switch self {
        case .update: ("更新中", "开始更新", "更新结果", "arrow.down.circle")
        case .uninstall: ("卸载中", "卸载应用", "卸载结果", "app.dashed")
        case .startupEnable: ("正在启用启动项", "启用启动项", "启动项启用结果", "power")
        case .startupDisable: ("正在停用启动项", "停用启动项", "启动项停用结果", "power")
        case .deduplicate: ("正在去重", "无损去重", "去重结果", "square.on.square")
        case .clean: ("正在清理缓存", "清理缓存", "缓存清理结果", "trash")
        case .aiClean: ("正在清理 AI 缓存", "清理 AI 缓存", "AI 缓存清理结果", "sparkles")
        case .artifacts: ("正在清理构建产物", "清理构建产物", "构建产物清理结果", "hammer")
        case .orphans: ("正在清理卸载残留", "清理卸载残留", "残留清理结果", "folder")
        case .diskTrash: ("正在移入废纸篓", "移入废纸篓", "移入废纸篓结果", "trash")
        case .stopProcess: ("正在停止进程", "停止进程", "停止进程结果", "stop.circle")
        case .other: ("处理中", "执行", "执行结果", "gearshape")
        }
    }
    var progress: String { labels.progress }
    var action: String { labels.confirm }
    var result: String { labels.result }
    var symbol: String { labels.symbol }
}

/// 一次执行只保留被选中的显示信息，批次顺序以引擎实际返回的项目为准。
struct MutationActivity {
    let jobID: String
    let operation: OperationKind
    let items: [PlanItem]
    var processName: String?
    private(set) var progress: ProgressEvent?
    private(set) var cancelling = false

    init(jobID: String, operation: OperationKind, items: [PlanItem], processName: String? = nil) {
        self.jobID = jobID
        self.operation = operation
        self.items = items
        self.processName = processName
    }

    mutating func accept(_ event: ProgressEvent) {
        guard event.jobId == jobID, event.type == "progress", !cancelling,
              progress.map({ $0.sequence < event.sequence }) ?? true else { return }
        progress = event
    }

    mutating func requestCancellation() { cancelling = true }

    var currentItem: PlanItem? {
        if let id = progress?.itemId { return items.first { $0.id == id } }
        if let title = progress?.currentTitle, !title.isEmpty {
            let matches = items.filter { $0.title == title }
            return matches.count == 1 ? matches.first : nil
        }
        return items.count == 1 ? items.first : nil
    }

    var title: String { cancelling ? "正在停止操作" : operation.progress }
    var detail: String {
        if cancelling { return "等待当前步骤结束…" }
        if let name = processName { return name }
        guard let progress else { return operation == .update ? "正在核对版本和来源…" : "正在准备…" }
        if progress.total > 0 && progress.completed >= progress.total { return "正在汇总结果…" }
        return [progress.currentTitle, progress.message, currentItem?.title]
            .compactMap { $0 }.first { !$0.isEmpty } ?? "正在处理…"
    }
    var canCancel: Bool { operation != .stopProcess && !cancelling }
}
