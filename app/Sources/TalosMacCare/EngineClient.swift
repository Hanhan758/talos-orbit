import Darwin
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
    private var cancelledJobs: Set<String> = []
    private var watchProc: Process?

    // 常驻 serve 守护通道：复用 Rust 进程、StatusSampler 与 rayon 线程池，消除频繁 fork/exec 与 AMFI 开销
    private let serveQueue = DispatchQueue(label: "local.talos.orbit.serve", qos: .userInitiated)
    private let serveStateLock = NSLock()
    private var serveProc: Process?
    private var serveIn: FileHandle?
    private var serveOut: FileHandle?
    private var serveBuf = Data()
    /// serve 单次请求超时秒数（测试可覆写为较小值）
    var serveTimeout: TimeInterval = 60
    /// 仅供单元测试覆写引擎路径
    var engineBinaryOverride: URL?

    // 所有会落盘签名计划、变更状态或长耗时扫描的操作均走独立进程，禁止经 serve 自动重试。
    private static let isolatedOps: Set<String> = [
        "settings-save", "growth-save", "growth-clear", "stop-dev-process", "dev-tools",
        "disk-scan", "updates-plan", "execute", "projects-audit", "growth-scan",
        "ai-depth", "ai-assets-audit", "backup-audit", "duplicates-plan",
        "artifacts-plan", "clean-plan", "orphans-plan", "uninstall-plan",
        "startup-plan", "disk-trash-plan", "dev-ports", "settings-get", "gate-status",
    ]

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

    private func resolvedEngineBinary() -> URL? {
        engineBinaryOverride ?? Self.cachedEngineBinary
    }

    /// 对管道写端关闭 SIGPIPE，确保写入已退出进程时仅返回错误而非杀死应用。
    private static func disableSigpipe(_ handle: FileHandle) {
        _ = fcntl(handle.fileDescriptor, F_SETNOSIGPIPE, 1)
    }

    func run<T: Decodable>(
        operation: String,
        jobId: String = UUID().uuidString,
        payload: [String: Any] = [:],
        onProgress: (@Sendable (ProgressEvent) -> Void)? = nil
    ) async throws -> T {
        guard let bin = resolvedEngineBinary() else { throw EngineClientError.engineBinaryNotFound }
        if onProgress == nil && !Self.isolatedOps.contains(operation) {
            return try await runViaServe(bin: bin, operation: operation, jobId: jobId, payload: payload)
        }
        return try await runIsolated(bin: bin, operation: operation, jobId: jobId, payload: payload, onProgress: onProgress)
    }

    private func ensureServeLocked(bin: URL) throws -> Process {
        if let p = serveStateLock.withLock({ serveProc }), p.isRunning,
           serveStateLock.withLock({ serveIn != nil && serveOut != nil }) { return p }
        teardownServe()
        let proc = Process()
        proc.executableURL = bin
        proc.arguments = ["serve"]
        let (inP, outP) = (Pipe(), Pipe())
        Self.disableSigpipe(inP.fileHandleForWriting)
        proc.standardInput = inP
        proc.standardOutput = outP
        proc.standardError = FileHandle.nullDevice
        try proc.run()
        serveStateLock.withLock {
            serveProc = proc
            serveIn = inP.fileHandleForWriting
            serveOut = outP.fileHandleForReading
            serveBuf.removeAll(keepingCapacity: true)
        }
        return proc
    }

    /// 可安全从主线程/超时线程调用：仅摘除引用并终止进程，让读取方自然读到 EOF，
    /// 不从其他线程关闭正在被 availableData 读取的 serveOut，避免抛 ObjC 异常。
    private func teardownServe(expected: Process? = nil) {
        let proc = serveStateLock.withLock { () -> Process? in
            if let expected, serveProc !== expected { return nil }
            let p = serveProc
            serveProc = nil
            serveIn = nil
            serveOut = nil
            serveBuf.removeAll(keepingCapacity: false)
            return p
        }
        if let p = proc, p.isRunning {
            p.terminate()
            let pid = p.processIdentifier
            DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + 0.5) {
                if p.isRunning { _ = Darwin.kill(pid, SIGKILL) }
            }
        }
    }

    private func readServeLineLocked() -> Data? {
        while true {
            guard let out = serveStateLock.withLock({ serveOut }) else { return nil }
            let cached: Data? = serveStateLock.withLock {
                if let nl = serveBuf.firstIndex(of: 0x0A) {
                    let line = Data(serveBuf.prefix(upTo: nl))
                    serveBuf.removeSubrange(...nl)
                    return line
                }
                return nil
            }
            if let cached { return cached }
            let chunk = out.availableData
            if chunk.isEmpty { return nil }
            serveStateLock.withLock { serveBuf.append(chunk) }
        }
    }

    private final class ServeRequestGate<T: Sendable>: @unchecked Sendable {
        private let lock = NSLock()
        private var cont: CheckedContinuation<T, Error>?
        private var timedOut = false
        private var currentProc: Process?
        private var timer: DispatchWorkItem?

        init(_ cont: CheckedContinuation<T, Error>) { self.cont = cont }

        func setProcess(_ proc: Process) {
            lock.withLock { currentProc = proc }
        }

        func setTimer(_ item: DispatchWorkItem) {
            lock.withLock { timer = item }
        }

        func cancelTimer() {
            let item = lock.withLock { () -> DispatchWorkItem? in
                let pending = timer
                timer = nil
                return pending
            }
            item?.cancel()
        }

        var isTimedOut: Bool { lock.withLock { timedOut } }

        func finish(_ result: Result<T, Error>) {
            let snapshot = lock.withLock { () -> (CheckedContinuation<T, Error>?, DispatchWorkItem?) in
                let pending = cont
                cont = nil
                let item = timer
                timer = nil
                return (pending, item)
            }
            snapshot.1?.cancel()
            snapshot.0?.resume(with: result)
        }

        func timeout(error: Error) -> (didTimeout: Bool, proc: Process?) {
            let snapshot = lock.withLock { () -> (CheckedContinuation<T, Error>?, Process?) in
                timer = nil
                guard let pending = cont else { return (nil, nil) }
                cont = nil
                timedOut = true
                return (pending, currentProc)
            }
            snapshot.0?.resume(throwing: error)
            return (snapshot.0 != nil, snapshot.1)
        }
    }

    private func runViaServe<T: Decodable>(bin: URL, operation: String, jobId: String, payload: [String: Any]) async throws -> T {
        let reqObj: [String: Any] = ["operation": operation, "jobId": jobId, "payload": payload]
        var reqData = try JSONSerialization.data(withJSONObject: reqObj)
        reqData.append(0x0A)
        let timeoutSeconds = max(0.05, serveTimeout)

        return try await withCheckedThrowingContinuation { cont in
            let gate = ServeRequestGate<T>(cont)
            let timer = DispatchWorkItem { [weak self] in
                let err = EngineClientError.processLaunchFailed("常驻引擎请求超时（\(operation)）")
                let result = gate.timeout(error: err)
                if result.didTimeout {
                    self?.teardownServe(expected: result.proc)
                }
            }
            gate.setTimer(timer)
            DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + timeoutSeconds, execute: timer)

            serveQueue.async {
                defer { gate.cancelTimer() }
                if gate.isTimedOut { return }
                var lastError: Error?
                for attempt in 0..<2 {
                    if gate.isTimedOut { return }
                    do {
                        let proc = try self.ensureServeLocked(bin: bin)
                        gate.setProcess(proc)
                        guard let writer = self.serveStateLock.withLock({ self.serveIn }) else {
                            throw EngineClientError.processLaunchFailed("serve 管道未就绪")
                        }
                        try writer.write(contentsOf: reqData)
                        guard let line = self.readServeLineLocked() else {
                            self.teardownServe(expected: proc)
                            if gate.isTimedOut { return }
                            if attempt == 0 { continue }
                            throw EngineClientError.processLaunchFailed("常驻引擎意外断开")
                        }
                        if gate.isTimedOut { return }
                        let wrapped = try JSONDecoder().decode(EngineResponse<T>.self, from: line)
                        if wrapped.ok, let d = wrapped.data { gate.finish(.success(d)); return }
                        if let e = wrapped.error { gate.finish(.failure(EngineClientError.remoteError(code: e.code, message: e.message))); return }
                        gate.finish(.failure(EngineClientError.decodeFailed("缺少 data/error"))); return
                    } catch {
                        lastError = error
                        self.teardownServe()
                        if gate.isTimedOut { return }
                        if attempt == 1 { break }
                    }
                }
                gate.finish(.failure(lastError ?? EngineClientError.processLaunchFailed("常驻引擎调用失败")))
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
                Self.disableSigpipe(inP.fileHandleForWriting)
                proc.standardInput = inP; proc.standardOutput = outP; proc.standardError = errP
                let errLock = NSLock(); var errBuf = Data(); var recentErrLines: [String] = []; let dec = JSONDecoder()

                let consumeStderr: (Data) -> Void = { chunk in
                    guard !chunk.isEmpty else { return }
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
                        if let ev = try? dec.decode(ProgressEvent.self, from: line) {
                            onProgress?(ev)
                        } else if let text = String(data: line, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines),
                                  !text.isEmpty {
                            errLock.withLock {
                                recentErrLines.append(text)
                                if recentErrLines.count > 10 {
                                    recentErrLines.removeFirst(recentErrLines.count - 10)
                                }
                            }
                        }
                    }
                }
                defer {
                    self.lock.withLock {
                        _ = self.running.removeValue(forKey: jobId)
                        _ = self.cancelledJobs.remove(jobId)
                    }
                }
                // 启动与登记在同一把锁内完成：running 中只会出现已启动的进程，
                // cancelJob 不会对未启动的 Process 调 terminate()（会抛 ObjC 异常闪退）；
                // 启动前已被取消的任务直接放弃，不再执行变更。
                let launchError: EngineClientError? = self.lock.withLock {
                    if self.cancelledJobs.contains(jobId) { return .cancelled }
                    do { try proc.run() } catch { return .processLaunchFailed(error.localizedDescription) }
                    self.running[jobId] = proc
                    return nil
                }
                if let launchError { cont.resume(throwing: launchError); return }
                // stderr 只交给一个读者。先并行排空两个管道，再返回结果，避免最后一条进度或错误被吞掉。
                let stderrDone = DispatchGroup()
                DispatchQueue.global(qos: .userInitiated).async(group: stderrDone) {
                    let reader = errP.fileHandleForReading
                    while true {
                        let chunk = reader.availableData
                        guard !chunk.isEmpty else { break }
                        consumeStderr(chunk)
                    }
                }
                try? inP.fileHandleForWriting.write(contentsOf: stdinData)
                try? inP.fileHandleForWriting.close()
                let outData = outP.fileHandleForReading.readDataToEndOfFile()
                proc.waitUntilExit()
                stderrDone.wait()
                guard !outData.isEmpty else {
                    let wasCancelled = self.lock.withLock { self.cancelledJobs.contains(jobId) }
                    if wasCancelled {
                        cont.resume(throwing: EngineClientError.cancelled)
                    } else {
                        let tail = errLock.withLock { () -> String in
                            var parts = recentErrLines
                            if let rest = String(data: errBuf, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines),
                               !rest.isEmpty {
                                parts.append(rest)
                            }
                            return String(parts.joined(separator: "\n").suffix(400))
                        }
                        let detail = tail.isEmpty ? "exit \(proc.terminationStatus)" : "exit \(proc.terminationStatus)：\(tail)"
                        cont.resume(throwing: EngineClientError.processLaunchFailed("引擎异常退出（\(detail)）"))
                    }
                    return
                }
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
        guard let bin = resolvedEngineBinary() else { onStop(); return }
        let proc = Process(); proc.executableURL = bin; proc.arguments = ["watch-status"]
        let (inP, outP) = (Pipe(), Pipe())
        Self.disableSigpipe(inP.fileHandleForWriting)
        proc.standardInput = inP; proc.standardOutput = outP; proc.standardError = FileHandle.nullDevice
        lock.withLock { watchProc = proc }
        DispatchQueue.global(qos: .utility).async {
            let dec = JSONDecoder(); let bufLock = NSLock(); var buf = Data()
            outP.fileHandleForReading.readabilityHandler = { h in
                let chunk = h.availableData; guard !chunk.isEmpty else { return }
                let lines: [Data] = bufLock.withLock {
                    buf.append(chunk)
                    var out: [Data] = []
                    while let nl = buf.firstIndex(of: 0x0A) {
                        out.append(Data(buf.prefix(upTo: nl)))
                        buf.removeSubrange(...nl)
                    }
                    return out
                }
                for line in lines {
                    if let r = try? dec.decode(EngineResponse<SystemStatusSnapshot>.self, from: line), r.ok, let s = r.data { onSnapshot(s) }
                }
            }
            // 仅当本次监测仍是当前会话时才启动；登记检查与 run() 在同一把锁内，
            // 避免 stopStatusWatch 对未启动进程 terminate() 闪退，或已停止的监测又被启动成孤儿进程。
            let launched: Bool = self.lock.withLock {
                guard self.watchProc === proc else { return false }
                return (try? proc.run()) != nil
            }
            if launched {
                if let b = try? JSONSerialization.data(withJSONObject: ["intervalMs": intervalMs]) { try? inP.fileHandleForWriting.write(contentsOf: b) }
                try? inP.fileHandleForWriting.close()
                proc.waitUntilExit()
            }
            outP.fileHandleForReading.readabilityHandler = nil
            onStop()
        }
    }

    func stopStatusWatch() {
        lock.withLock {
            if let p = watchProc, p.isRunning { p.terminate() }
            watchProc = nil
        }
    }
    func cancelJob(id: String) {
        lock.withLock {
            cancelledJobs.insert(id)
            if let p = running[id], p.isRunning { p.terminate() }
        }
    }
    func terminateAll() {
        stopStatusWatch()
        teardownServe()
        lock.withLock {
            for (id, proc) in running where proc.isRunning {
                cancelledJobs.insert(id)
                proc.terminate()
            }
            running.removeAll()
        }
    }
}
