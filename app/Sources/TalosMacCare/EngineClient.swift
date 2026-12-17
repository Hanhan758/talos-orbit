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

    // 常驻 serve 守护通道：复用 Rust 进程、StatusSampler 与 rayon 线程池，消除频繁 fork/exec 与 AMFI 开销
    private let serveQueue = DispatchQueue(label: "local.talos.orbit.serve", qos: .userInitiated)
    private var serveProc: Process?
    private var serveIn: FileHandle?
    private var serveOut: FileHandle?
    private var serveBuf = Data()

    private static let isolatedOps: Set<String> = ["settings-save", "growth-save", "growth-clear", "stop-dev-process", "dev-tools", "disk-scan", "updates-plan", "execute", "projects-audit", "growth-scan", "ai-depth", "backup-audit", "duplicates-plan", "artifacts-plan", "clean-plan"]

    static let cachedEngineBinary: URL? = {
        let fm = FileManager.default
        // 正式打包应用内优先信任同包签名二进制，防止被外部环境变量劫持
        if let r = Bundle.main.resourceURL?.appendingPathComponent("Tools/talos-orbit-engine"),
           r.resolvingSymlinksInPath().path == r.standardizedFileURL.path,
           fm.isExecutableFile(atPath: r.path) { return r }
        // 已安装应用的引擎缺失时，拒绝从工作目录或外部环境回退。
        guard Bundle.main.bundleURL.pathExtension != "app" else { return nil }
        let sib = Bundle.main.bundleURL.appendingPathComponent("Contents/MacOS/talos-orbit-engine")
        if fm.isExecutableFile(atPath: sib.path) { return sib }
        let env = ProcessInfo.processInfo.environment
        if let path = env["TALOS_ORBIT_ENGINE_BIN"] ?? env["TALOS_CARE_ENGINE_BIN"], fm.isExecutableFile(atPath: path) {
            return URL(fileURLWithPath: path)
        }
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
        if onProgress == nil && !Self.isolatedOps.contains(operation) {
            return try await runViaServe(bin: bin, operation: operation, jobId: jobId, payload: payload)
        }
        return try await runIsolated(bin: bin, operation: operation, jobId: jobId, payload: payload, onProgress: onProgress)
    }

    private func ensureServeLocked(bin: URL) throws {
        if let p = serveProc, p.isRunning, serveIn != nil, serveOut != nil { return }
        teardownServeLocked()
        let proc = Process()
        proc.executableURL = bin
        proc.arguments = ["serve"]
        let (inP, outP) = (Pipe(), Pipe())
        proc.standardInput = inP
        proc.standardOutput = outP
        proc.standardError = FileHandle.nullDevice
        try proc.run()
        serveProc = proc
        serveIn = inP.fileHandleForWriting
        serveOut = outP.fileHandleForReading
        serveBuf.removeAll(keepingCapacity: true)
    }

    private func teardownServeLocked() {
        try? serveIn?.close()
        try? serveOut?.close()
        if let p = serveProc, p.isRunning { p.terminate() }
        serveProc = nil
        serveIn = nil
        serveOut = nil
        serveBuf.removeAll(keepingCapacity: false)
    }

    private func readServeLineLocked() -> Data? {
        guard let out = serveOut else { return nil }
        while true {
            if let nl = serveBuf.firstIndex(of: 0x0A) {
                let line = Data(serveBuf.prefix(upTo: nl))
                serveBuf.removeSubrange(...nl)
                return line
            }
            let chunk = out.availableData
            if chunk.isEmpty { return nil }
            serveBuf.append(chunk)
        }
    }

    private func runViaServe<T: Decodable>(bin: URL, operation: String, jobId: String, payload: [String: Any]) async throws -> T {
        let reqObj: [String: Any] = ["operation": operation, "jobId": jobId, "payload": payload]
        var reqData = try JSONSerialization.data(withJSONObject: reqObj)
        reqData.append(0x0A)

        return try await withCheckedThrowingContinuation { cont in
            serveQueue.async {
                var lastError: Error?
                for attempt in 0..<2 {
                    do {
                        try self.ensureServeLocked(bin: bin)
                        guard let writer = self.serveIn else { throw EngineClientError.processLaunchFailed("serve 管道未就绪") }
                        try writer.write(contentsOf: reqData)
                        guard let line = self.readServeLineLocked() else {
                            self.teardownServeLocked()
                            if attempt == 0 { continue }
                            throw EngineClientError.processLaunchFailed("常驻引擎意外断开")
                        }
                        let wrapped = try JSONDecoder().decode(EngineResponse<T>.self, from: line)
                        if wrapped.ok, let d = wrapped.data { cont.resume(returning: d); return }
                        if let e = wrapped.error { cont.resume(throwing: EngineClientError.remoteError(code: e.code, message: e.message)); return }
                        cont.resume(throwing: EngineClientError.decodeFailed("缺少 data/error")); return
                    } catch {
                        lastError = error
                        self.teardownServeLocked()
                        if attempt == 1 { break }
                    }
                }
                cont.resume(throwing: lastError ?? EngineClientError.processLaunchFailed("常驻引擎调用失败"))
            }
        }
    }

    private func runIsolated<T: Decodable>(
        bin: URL,
        operation: String,
        jobId: String,
        payload: [String: Any],
        onProgress: (@Sendable (ProgressEvent) -> Void)?
    ) async throws -> T {
        var body = payload; body["jobId"] = jobId
        let stdinData = try JSONSerialization.data(withJSONObject: body)

        return try await withCheckedThrowingContinuation { cont in
            DispatchQueue.global(qos: .userInitiated).async {
                let proc = Process()
                proc.executableURL = bin; proc.arguments = [operation]
                let (inP, outP, errP) = (Pipe(), Pipe(), Pipe())
                proc.standardInput = inP; proc.standardOutput = outP; proc.standardError = errP
                let errLock = NSLock(); var errBuf = Data(); let dec = JSONDecoder()

                errP.fileHandleForReading.readabilityHandler = { h in
                    let chunk = h.availableData; guard !chunk.isEmpty else { return }
                    let lines: [Data] = errLock.withLock {
                        errBuf.append(chunk)
                        var out: [Data] = []
                        while let nl = errBuf.firstIndex(of: 0x0A) {
                            out.append(Data(errBuf.prefix(upTo: nl)))
                            errBuf.removeSubrange(...nl)
                        }
                        return out
                    }
                    for line in lines {
                        if let ev = try? dec.decode(ProgressEvent.self, from: line) { onProgress?(ev) }
                    }
                }
                self.lock.withLock { self.running[jobId] = proc }
                defer {
                    errP.fileHandleForReading.readabilityHandler = nil
                    self.lock.withLock { _ = self.running.removeValue(forKey: jobId) }
                }
                do { try proc.run() } catch { cont.resume(throwing: EngineClientError.processLaunchFailed(error.localizedDescription)); return }
                try? inP.fileHandleForWriting.write(contentsOf: stdinData)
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
                if let b = try? JSONSerialization.data(withJSONObject: ["intervalMs": intervalMs]) { try? inP.fileHandleForWriting.write(contentsOf: b) }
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
        serveQueue.sync { teardownServeLocked() }
        lock.withLock { running.values.forEach { if $0.isRunning { $0.terminate() } }; running.removeAll() }
    }
}
