import Darwin
import Foundation

/// `Halo Pulse v1` 本机单向无状态脉冲广播器（纯 Darwin POSIX `AF_UNIX` + `SOCK_DGRAM`）。
///
/// 安全约束：
/// 1. 仅向当前用户同 UID、且经 `lstat` 核实为真实 Unix Domain Socket（`S_IFSOCK`，拒绝软链接或普通文件）的目标发送；
/// 2. 套接字全程 `O_NONBLOCK` 单次 `sendto` 即刻关闭，总字节 `<= 200`；
/// 3. Halo 未运行、缓冲满或校验不通过时一律静默返回 `false`，零重试、零阻塞、零报错弹窗。
enum HaloPulseBroadcaster {
    static let maxDatagramBytes = 200
    static let cleanBytesThreshold: UInt64 = 5 * 1024 * 1024 * 1024

    static func resolvedSocketPath(
        environment: [String: String] = ProcessInfo.processInfo.environment,
        homeDirectory: String = NSHomeDirectory()
    ) -> String {
        if let custom = environment["TALOS_HALO_PULSE_SOCK"]?.trimmingCharacters(in: .whitespacesAndNewlines),
           !custom.isEmpty {
            return custom
        }
        if homeDirectory.hasSuffix("/") {
            return homeDirectory + ".talos/halo/pulse.sock"
        }
        return homeDirectory + "/.talos/halo/pulse.sock"
    }

    static func formatPayload(mood: String, text: String) -> String {
        let raw = "\(mood)|\(text)"
        if raw.utf8.count <= maxDatagramBytes {
            return raw
        }
        var result = ""
        var used = 0
        for ch in raw {
            let count = String(ch).utf8.count
            if used + count > maxDatagramBytes {
                break
            }
            result.append(ch)
            used += count
        }
        return result
    }

    @discardableResult
    static func send(
        mood: String,
        text: String,
        socketPath: String? = nil,
        environment: [String: String] = ProcessInfo.processInfo.environment
    ) -> Bool {
        let cleanMood = mood.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanText = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanMood.isEmpty, !cleanText.isEmpty else { return false }
        let payload = formatPayload(mood: cleanMood, text: cleanText)
        return sendRaw(payload, socketPath: socketPath, environment: environment)
    }

    @discardableResult
    static func sendRaw(
        _ payload: String,
        socketPath: String? = nil,
        environment: [String: String] = ProcessInfo.processInfo.environment
    ) -> Bool {
        // 单元测试期间若未显式指定临时 socket，跳过默认用户主目录 socket，避免打扰宿主正在运行的 Halo 桌宠。
        if socketPath == nil,
           (environment["TALOS_HALO_PULSE_SOCK"]?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ?? true),
           NSClassFromString("XCTestCase") != nil {
            return false
        }

        let payloadBytes = Array(payload.utf8)
        guard !payloadBytes.isEmpty, payloadBytes.count <= maxDatagramBytes else {
            return false
        }

        let targetPath = socketPath ?? resolvedSocketPath(environment: environment)
        guard !targetPath.isEmpty else { return false }

        var st = Darwin.stat()
        guard Darwin.lstat(targetPath, &st) == 0 else {
            return false
        }
        guard (st.st_mode & S_IFMT) == S_IFSOCK else {
            return false
        }
        guard st.st_uid == Darwin.getuid() else {
            return false
        }

        var addr = Darwin.sockaddr_un()
        let maxSunPath = MemoryLayout.size(ofValue: addr.sun_path)
        guard targetPath.utf8.count < maxSunPath else {
            return false
        }

        let fd = Darwin.socket(AF_UNIX, SOCK_DGRAM, 0)
        guard fd >= 0 else { return false }
        defer { _ = Darwin.close(fd) }

        let flags = Darwin.fcntl(fd, F_GETFL, 0)
        guard flags >= 0, Darwin.fcntl(fd, F_SETFL, flags | O_NONBLOCK) == 0 else {
            return false
        }

        var disableSigPipe: Int32 = 1
        _ = Darwin.setsockopt(
            fd,
            SOL_SOCKET,
            SO_NOSIGPIPE,
            &disableSigPipe,
            socklen_t(MemoryLayout<Int32>.size)
        )

        addr.sun_family = sa_family_t(AF_UNIX)
        addr.sun_len = UInt8(MemoryLayout<sockaddr_un>.size)
        let cPath = Array(targetPath.utf8CString)
        withUnsafeMutablePointer(to: &addr.sun_path) { sunPathPtr in
            let rawBuf = UnsafeMutableRawPointer(sunPathPtr).assumingMemoryBound(to: CChar.self)
            cPath.withUnsafeBufferPointer { src in
                if let base = src.baseAddress {
                    rawBuf.initialize(from: base, count: src.count)
                }
            }
        }

        let sent = payloadBytes.withUnsafeBytes { buf -> Int in
            withUnsafePointer(to: &addr) { addrPtr in
                addrPtr.withMemoryRebound(to: sockaddr.self, capacity: 1) { saPtr in
                    Darwin.sendto(
                        fd,
                        buf.baseAddress,
                        buf.count,
                        0,
                        saPtr,
                        socklen_t(MemoryLayout<sockaddr_un>.size)
                    )
                }
            }
        }
        return sent == payloadBytes.count
    }
}

/// 会话级阈值事件去重器，避免轮询或重复刷新造成桌宠提醒刷屏。
struct HaloPulseDeduplicator: Sendable {
    private(set) var knownOrphanPIDs: Set<UInt32> = []
    private(set) var aboveCleanThreshold = false

    mutating func shouldNotifyOrphanPorts(_ ports: [DevPortEntry]) -> Bool {
        let current = Set(ports.filter(\.isOrphan).map(\.pid))
        let hasNewOrphan = !current.subtracting(knownOrphanPIDs).isEmpty
        knownOrphanPIDs = current
        return hasNewOrphan
    }

    mutating func shouldNotifyCleanableCache(defaultSafeBytes: UInt64) -> Bool {
        if defaultSafeBytes >= HaloPulseBroadcaster.cleanBytesThreshold {
            if !aboveCleanThreshold {
                aboveCleanThreshold = true
                return true
            }
            return false
        } else {
            aboveCleanThreshold = false
            return false
        }
    }
}
