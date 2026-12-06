import Foundation

enum EngineClientError: LocalizedError {
    case engineBinaryNotFound, cancelled, decodeFailed(String), remoteError(code: String, message: String), processLaunchFailed(String)
    var errorDescription: String? {
        switch self {
        case .engineBinaryNotFound: "未找到 Rust 引擎（talos-orbit-engine）。"
        case .cancelled: "操作已取消。"
        case .decodeFailed(let d): "引擎结果解析失败：\(d)"
        case .remoteError(_, let m): m
        case .processLaunchFailed(let d): "引擎启动失败：\(d)"
        }
    }
}

final class EngineClient: @unchecked Sendable {
    private let lock = NSLock()
    private var running: [String: Process] = [:]
    private var watchProc: Process?

    static let cachedEngineBinary: URL? = {
        let fm = FileManager.default
        if let env = ProcessInfo.processInfo.environment["TALOS_CARE_ENGINE_BIN"], fm.isExecutableFile(atPath: env) { return URL(fileURLWithPath: env) }
        if let r = Bundle.main.resourceURL?.appendingPathComponent("Tools/talos-orbit-engine"), fm.isExecutableFile(atPath: r.path) { return r }
        let sib = Bundle.main.bundleURL.appendingPathComponent("Contents/MacOS/talos-orbit-engine")
        if fm.isExecutableFile(atPath: sib.path) { return sib }
        var dir = URL(fileURLWithPath: fm.currentDirectoryPath)
        for _ in 0..<5 {
            for p in ["release", "debug"] {
                let c = dir.appendingPathComponent("engine/target/\(p)/talos-orbit-engine")
                if fm.isExecutableFile(atPath: c.path) { return c }
            }
            dir.deleteLastPathComponent()
        }
        return nil
    }()

    func run<T: Decodable>(
        operation: String,
        jobId: String = UUID().uuidString,
        payload: [String: Any] = [:],
        onProgress: (@Sendable (ProgressEvent) -> Void)? = nil
    ) async throws -> T {
        guard let bin = Self.cachedEngineBinary else { throw EngineClientError.engineBinaryNotFound }
        var body = payload; body["jobId"] = jobId
        let stdinData = try JSONSerialization.data(withJSONObject: body)

        return try await withCheckedThrowingContinuation { cont in
            DispatchQueue.global(qos: .userInitiated).async {
                let proc = Process()
                proc.executableURL = bin; proc.arguments = [operation]
                let (inP, outP, errP) = (Pipe(), Pipe(), Pipe())
                proc.standardInput = inP; proc.standardOutput = outP; proc.standardError = errP
                var errBuf = Data(); let dec = JSONDecoder()

                errP.fileHandleForReading.readabilityHandler = { h in
                    let chunk = h.availableData; guard !chunk.isEmpty else { return }
                    errBuf.append(chunk)
                    while let nl = errBuf.firstIndex(of: 0x0A) {
                        let line = errBuf.prefix(upTo: nl); errBuf.removeSubrange(...nl)
                        if let ev = try? dec.decode(ProgressEvent.self, from: line) { onProgress?(ev) }
                    }
                }
                self.lock.withLock { self.running[jobId] = proc }
                defer {
                    errP.fileHandleForReading.readabilityHandler = nil
                    self.lock.withLock { _ = self.running.removeValue(forKey: jobId) }
                }
                do { try proc.run() } catch { cont.resume(throwing: EngineClientError.processLaunchFailed(error.localizedDescription)); return }
                inP.fileHandleForWriting.write(stdinData)
                try? inP.fileHandleForWriting.close()
                let outData = outP.fileHandleForReading.readDataToEndOfFile()
                proc.waitUntilExit()
                guard !outData.isEmpty else { cont.resume(throwing: EngineClientError.cancelled); return }
                do {
                    let wrapped = try dec.decode(EngineResponse<T>.self, from: outData)
                    if wrapped.ok, let d = wrapped.data { cont.resume(returning: d) }
                    else if let e = wrapped.error { cont.resume(throwing: EngineClientError.remoteError(code: e.code, message: e.message)) }
                    else { cont.resume(throwing: EngineClientError.decodeFailed("缺少 data/error")) }
                } catch {
                    cont.resume(throwing: EngineClientError.decodeFailed(error.localizedDescription))
                }
            }
        }
    }

    func startStatusWatch(intervalMs: Int = 2500, onSnapshot: @escaping @Sendable (SystemStatusSnapshot) -> Void, onStop: @escaping @Sendable () -> Void) {
        stopStatusWatch()
        guard let bin = Self.cachedEngineBinary else { onStop(); return }
        let proc = Process(); proc.executableURL = bin; proc.arguments = ["watch-status"]
        let (inP, outP) = (Pipe(), Pipe())
        proc.standardInput = inP; proc.standardOutput = outP; proc.standardError = FileHandle.nullDevice
        lock.withLock { watchProc = proc }
        DispatchQueue.global(qos: .utility).async {
            let dec = JSONDecoder(); var buf = Data()
            outP.fileHandleForReading.readabilityHandler = { h in
                let chunk = h.availableData; guard !chunk.isEmpty else { return }
                buf.append(chunk)
                while let nl = buf.firstIndex(of: 0x0A) {
                    let line = buf.prefix(upTo: nl); buf.removeSubrange(...nl)
                    if let r = try? dec.decode(EngineResponse<SystemStatusSnapshot>.self, from: line), r.ok, let s = r.data { onSnapshot(s) }
                }
            }
            if (try? proc.run()) != nil {
                if let b = try? JSONSerialization.data(withJSONObject: ["intervalMs": intervalMs]) { inP.fileHandleForWriting.write(b) }
                try? inP.fileHandleForWriting.close()
                proc.waitUntilExit()
            }
            outP.fileHandleForReading.readabilityHandler = nil
            onStop()
        }
    }

    func stopStatusWatch() { lock.withLock { watchProc?.terminate(); watchProc = nil } }
    func cancelJob(id: String) { lock.withLock { running[id]?.terminate() } }
    func terminateAll() {
        stopStatusWatch()
        lock.withLock { running.values.forEach { if $0.isRunning { $0.terminate() } }; running.removeAll() }
    }
}
