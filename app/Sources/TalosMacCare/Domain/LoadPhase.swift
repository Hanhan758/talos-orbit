import Foundation

/// 显式加载状态机：用判别联合消灭 isLoading / data / error 散落布尔组合导致的非法状态。
enum LoadPhase<Value> {
    case idle
    case scanning(message: String)
    case loaded(Value)
    case failed(String)

    var isScanning: Bool {
        if case .scanning = self { return true }
        return false
    }

    var value: Value? {
        if case .loaded(let v) = self { return v }
        return nil
    }

    var errorMessage: String? {
        if case .failed(let msg) = self { return msg }
        return nil
    }
}
