import Darwin
import Foundation
import XCTest
@testable import TalosMacCare

final class OrbitV260UpgradeTests: XCTestCase {
    // MARK: - Helpers

    private func makeTempDir(prefix: String) throws -> URL {
        let base = URL(fileURLWithPath: NSTemporaryDirectory(), isDirectory: true)
        let shortId = String(UUID().uuidString.prefix(8))
        let dir = base.appendingPathComponent("talos-orbit-\(prefix)-\(shortId)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }

    private func makeScript(in dir: URL, name: String, body: String) throws -> URL {
        let url = dir.appendingPathComponent(name)
        let content = "#!/bin/sh\n\(body)\n"
        try content.write(to: url, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: url.path)
        return url
    }

    /// 在系统临时目录创建真实的 AF_UNIX + SOCK_DGRAM 接收端并返回 (fd, path)。
    private func bindUnixDatagramReceiver(in dir: URL, name: String = "pulse.sock") throws -> (Int32, String) {
        let sockPath = dir.appendingPathComponent(name).path
        let fd = Darwin.socket(AF_UNIX, SOCK_DGRAM, 0)
        XCTAssertGreaterThanOrEqual(fd, 0, "创建 AF_UNIX SOCK_DGRAM 失败")

        let flags = Darwin.fcntl(fd, F_GETFL, 0)
        XCTAssertEqual(Darwin.fcntl(fd, F_SETFL, flags | O_NONBLOCK), 0)

        var addr = Darwin.sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        addr.sun_len = UInt8(MemoryLayout<sockaddr_un>.size)
        let cStr = Array(sockPath.utf8CString)
        XCTAssertLessThanOrEqual(cStr.count, MemoryLayout.size(ofValue: addr.sun_path))
        withUnsafeMutablePointer(to: &addr.sun_path) { ptr in
            let raw = UnsafeMutableRawPointer(ptr).assumingMemoryBound(to: CChar.self)
            cStr.withUnsafeBufferPointer { src in
                if let base = src.baseAddress {
                    raw.initialize(from: base, count: src.count)
                }
            }
        }

        let bindRc = withUnsafePointer(to: &addr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { saPtr in
                Darwin.bind(fd, saPtr, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        XCTAssertEqual(bindRc, 0, "bind Unix socket 失败: errno=\(errno)")
        return (fd, sockPath)
    }

    private func readAvailableDatagrams(fd: Int32) -> [String] {
        var messages: [String] = []
        var buf = [UInt8](repeating: 0, count: 512)
        while true {
            let n = Darwin.recv(fd, &buf, buf.count, 0)
            if n > 0 {
                if let s = String(bytes: buf[0..<n], encoding: .utf8) {
                    messages.append(s)
                }
            } else {
                break
            }
        }
        return messages
    }

    // MARK: - Task #2: OrbitSelfCheck 评估与无头握手单元测试

    func testOrbitSelfCheckPassesWithValidMetadataResourcesAndEngineHandshake() throws {
        let dir = try makeTempDir(prefix: "selfcheck-ok")
        let mockEngine = try makeScript(
            in: dir,
            name: "mock-orbit-engine",
            body: #"""
            if [ "$1" = "status" ] && [ "$2" = "--json" ]; then
              cat <<'EOF'
            {"ok":true,"protocolVersion":1,"operation":"status","jobId":"sc","generatedAt":"2026-12-24T00:00:00Z","data":{"sampledAt":"2026-12-24T00:00:00Z","hostName":"Mac","osVersion":"15.2","cpu":{"brand":"Apple M3","usagePercent":12.5,"loadAvg1m":1.2,"loadAvg5m":1.1,"loadAvg15m":1.0,"logicalCores":8,"physicalCores":8},"gpu":{"model":"Apple M3","utilizationPercent":4.0,"rendererPercent":3.0},"memory":{"totalBytes":17179869184,"usedBytes":8589934592,"availableBytes":8589934592,"swapTotalBytes":0,"swapUsedBytes":0,"usagePercent":50.0},"battery":{"present":true,"levelPercent":90.0,"healthPercent":98.0,"temperatureCelsius":30.0,"isCharging":false,"externalConnected":true,"cycleCount":45,"designCapacityMah":5000,"maxCapacityMah":4900,"timeRemainingMins":300},"disk":{"mountPoint":"/","totalBytes":500000000000,"availableBytes":200000000000,"usedBytes":300000000000,"usagePercent":60.0},"network":{"rxBytesPerSec":1024,"txBytesPerSec":512,"activeInterface":"en0"},"thermal":{"cpuTempCelsius":42.0,"batteryTempCelsius":30.0,"fanRpm":null,"note":null},"topCpuProcesses":[],"topMemoryProcesses":[],"highCpuAlert":false,"warnings":[]}}
            EOF
              exit 0
            fi
            exit 2
            """#
        )

        let env = OrbitSelfCheck.Environment(
            infoDictionary: [
                "CFBundleDisplayName": "TALOS Orbit Dev",
                "CFBundleIdentifier": "local.talos.orbit.dev",
                "CFBundleShortVersionString": "2.6.0",
            ],
            lightTokenCount: 28,
            darkTokenCount: 28,
            checkIcons: { (true, "图标完整") },
            engineBinary: mockEngine,
            timeoutSeconds: 3.0
        )

        let report = OrbitSelfCheck.evaluate(env)
        XCTAssertTrue(report.startup)
        XCTAssertEqual(report.app, "TALOS Orbit Dev")
        XCTAssertEqual(report.bundleId, "local.talos.orbit.dev")
        XCTAssertEqual(report.version, "2.6.0")
        XCTAssertTrue(report.themeLoaded)
        XCTAssertTrue(report.iconsLoaded)
        XCTAssertTrue(report.engineVerified)
        XCTAssertEqual(report.checks.count, 4)
        XCTAssertTrue(report.checks.allSatisfy(\.ok))

        let encoded = try OrbitSelfCheck.encodeJSON(report)
        let decoded = try JSONDecoder().decode(OrbitSelfCheckReport.self, from: encoded)
        XCTAssertEqual(decoded, report)
    }

    func testOrbitSelfCheckFailsClosedOnMissingMetadataThemeIconsOrBrokenEngine() throws {
        let dir = try makeTempDir(prefix: "selfcheck-fail")
        let badEngine = try makeScript(
            in: dir,
            name: "bad-engine",
            body: #"echo '{"ok":false,"protocolVersion":1,"operation":"status","generatedAt":"","error":{"code":"ERR","message":"boom"}}'"#
        )

        let env = OrbitSelfCheck.Environment(
            infoDictionary: [:],
            lightTokenCount: 0,
            darkTokenCount: 24,
            checkIcons: { (false, "图标缺失") },
            engineBinary: badEngine,
            timeoutSeconds: 2.0
        )
        let report = OrbitSelfCheck.evaluate(env)
        XCTAssertFalse(report.startup)
        XCTAssertFalse(report.themeLoaded)
        XCTAssertFalse(report.iconsLoaded)
        XCTAssertFalse(report.engineVerified)
        XCTAssertEqual(report.checks.filter { !$0.ok }.count, 4)
    }

    // MARK: - Task #3: 父进程宿主链、孤儿归因与搜索过滤单元测试

    func testDevPortEntryDecodesLegacyAndParentChainAttributionPayloads() throws {
        let legacyJSON = #"""
        {"id":"p1","pid":1200,"processName":"node","port":3000,"address":"127.0.0.1","family":"IPv4","category":"Node / 前端服务","memoryBytes":4096,"cpuPercent":0.0,"manageable":true,"reason":"ok","stopToken":"tok"}
        """#
        let legacy = try JSONDecoder().decode(DevPortEntry.self, from: Data(legacyJSON.utf8))
        XCTAssertNil(legacy.ppid)
        XCTAssertTrue(legacy.parentChain.isEmpty)
        XCTAssertNil(legacy.hostLabel)
        XCTAssertFalse(legacy.isOrphan)
        XCTAssertEqual(legacy.childCount, 0)

        let modernJSON = #"""
        {
          "id": "p2",
          "pid": 2400,
          "processName": "mcp-server",
          "port": 5173,
          "address": "127.0.0.1",
          "family": "IPv4",
          "category": "Agent / MCP",
          "memoryBytes": 8192,
          "cpuPercent": 0.5,
          "manageable": true,
          "reason": "ok",
          "stopToken": "tok-2",
          "ppid": 2300,
          "parentChain": [
            {"pid": 2300, "name": "node"},
            {"pid": 2100, "name": "zsh"},
            {"pid": 2000, "name": "Cursor"}
          ],
          "hostLabel": "Cursor 宿主",
          "isOrphan": false,
          "childCount": 3
        }
        """#
        let modern = try JSONDecoder().decode(DevPortEntry.self, from: Data(modernJSON.utf8))
        XCTAssertEqual(modern.ppid, 2300)
        XCTAssertEqual(modern.parentChain.count, 3)
        XCTAssertEqual(modern.hostLabel, "Cursor 宿主")
        XCTAssertFalse(modern.isOrphan)
        XCTAssertEqual(modern.childCount, 3)

        let group = try XCTUnwrap(PortProcess.groups([modern]).first)
        XCTAssertEqual(group.hostSummary, "Cursor 宿主")
        XCTAssertEqual(group.chainSummary, "zsh → node → mcp-server")
        XCTAssertEqual(group.attributionSummary, "Cursor 宿主 · zsh → node → mcp-server")
        XCTAssertEqual(group.childCount, 3)
        XCTAssertTrue(group.matches("Cursor"))
        XCTAssertTrue(group.matches("zsh"))
        XCTAssertFalse(group.matches("孤儿"))

        let orphan = DevPortEntry(
            id: "p3",
            processName: "node",
            address: "127.0.0.1",
            category: "Agent / MCP",
            reason: "ok",
            pid: 3100,
            port: 8787,
            memoryBytes: 4096,
            cpuPercent: 0,
            manageable: true,
            stopToken: "tok-3",
            ppid: 1,
            parentChain: [],
            hostLabel: "脱离宿主的孤儿节点",
            isOrphan: true,
            childCount: 1
        )
        let orphanGroup = try XCTUnwrap(PortProcess.groups([orphan]).first)
        XCTAssertTrue(orphanGroup.isOrphan)
        XCTAssertTrue(orphanGroup.matches("孤儿"))
        XCTAssertTrue(orphanGroup.matches("orphan"))
        XCTAssertTrue(orphanGroup.matches("脱离宿主"))
    }

    // MARK: - Task #4: 权限被动检测边界（严禁触碰 ~/Documents）

    func testPermissionBoundaryNeverListsProtectedPersonalFoldersAndFindsWhitepaper() throws {
        XCTAssertEqual(OrbitPermissionBoundary.neverPassivelyProbedUserFolders, ["Documents", "Desktop", "Downloads"])

        let fakeHome = try makeTempDir(prefix: "perm-home")
        XCTAssertFalse(OrbitPermissionBoundary.detectFullDiskAccess(homeDirectory: fakeHome.path))

        let safariDir = fakeHome.appendingPathComponent("Library/Safari", isDirectory: true)
        try FileManager.default.createDirectory(at: safariDir, withIntermediateDirectories: true)
        XCTAssertTrue(OrbitPermissionBoundary.detectFullDiskAccess(homeDirectory: fakeHome.path))

        let docDir = try makeTempDir(prefix: "privacy-doc")
        let privacyFile = docDir.appendingPathComponent("PRIVACY.md")
        try "# Privacy".write(to: privacyFile, atomically: true, encoding: .utf8)
        let nestedWorkDir = docDir.appendingPathComponent("app", isDirectory: true)
        try FileManager.default.createDirectory(at: nestedWorkDir, withIntermediateDirectories: true)
        let located = OrbitPermissionBoundary.locatePrivacyWhitepaperURL(
            bundle: Bundle(for: Self.self),
            workingDirectory: nestedWorkDir.path
        )
        XCTAssertEqual(located?.standardizedFileURL, privacyFile.standardizedFileURL)
    }

    // MARK: - Task #6: Halo Pulse v1 真实 AF_UNIX SOCK_DGRAM 单元测试

    func testHaloPulseBroadcasterDeliversToSameUidSocketAndTruncatesSafely() throws {
        let dir = try makeTempDir(prefix: "halo-sock")
        let (fd, sockPath) = try bindUnixDatagramReceiver(in: dir)
        defer { _ = Darwin.close(fd) }

        XCTAssertEqual(
            HaloPulseBroadcaster.resolvedSocketPath(environment: ["TALOS_HALO_PULSE_SOCK": sockPath]),
            sockPath
        )

        let ok = HaloPulseBroadcaster.send(
            mood: "remind",
            text: "Orbit 检测到脱离宿主的孤儿监听端口",
            socketPath: sockPath
        )
        XCTAssertTrue(ok)

        let longText = String(repeating: "星轨脉冲校验", count: 25)
        let okLong = HaloPulseBroadcaster.send(mood: "remind", text: longText, socketPath: sockPath)
        XCTAssertTrue(okLong)

        let received = readAvailableDatagrams(fd: fd)
        XCTAssertEqual(received.count, 2)
        XCTAssertEqual(received.first, "remind|Orbit 检测到脱离宿主的孤儿监听端口")
        if let second = received.last {
            XCTAssertLessThanOrEqual(second.utf8.count, HaloPulseBroadcaster.maxDatagramBytes)
            XCTAssertTrue(second.hasPrefix("remind|"))
        }
    }

    func testHaloPulseBroadcasterRejectsRegularFileSymlinkAndMissingSocketSilently() throws {
        let dir = try makeTempDir(prefix: "halo-reject")

        // 1. 离线不存在的 socket -> 静默返回 false
        let missingPath = dir.appendingPathComponent("offline.sock").path
        XCTAssertFalse(HaloPulseBroadcaster.send(mood: "remind", text: "offline", socketPath: missingPath))

        // 2. 普通文件（非 S_IFSOCK）-> lstat 拒绝返回 false
        let regularFile = dir.appendingPathComponent("fake.sock")
        try "not a socket".write(to: regularFile, atomically: true, encoding: .utf8)
        XCTAssertFalse(HaloPulseBroadcaster.send(mood: "remind", text: "regular", socketPath: regularFile.path))

        // 3. 指向真实 socket 的符号链接（S_IFLNK != S_IFSOCK）-> lstat 拒绝返回 false
        let (fd, realSockPath) = try bindUnixDatagramReceiver(in: dir, name: "real.sock")
        defer { _ = Darwin.close(fd) }
        let symlinkPath = dir.appendingPathComponent("link.sock").path
        try FileManager.default.createSymbolicLink(atPath: symlinkPath, withDestinationPath: realSockPath)
        XCTAssertFalse(HaloPulseBroadcaster.send(mood: "remind", text: "symlink", socketPath: symlinkPath))
        XCTAssertTrue(readAvailableDatagrams(fd: fd).isEmpty, "符号链接目标不应收到任何数据报")
    }

    @MainActor
    func testAppStateHaloPulseTriggersDeduplicateAndRespectSwitch() throws {
        let dir = try makeTempDir(prefix: "halo-state")
        let (fd, sockPath) = try bindUnixDatagramReceiver(in: dir)
        defer { _ = Darwin.close(fd) }

        let state = AppState()
        state.haloPulseSocketOverride = sockPath
        state.haloPulseEnabled = true

        let orphanA = DevPortEntry(
            id: "o1", processName: "node", address: "127.0.0.1", category: "Agent / MCP",
            reason: "", pid: 5001, port: 3000, memoryBytes: 1024, cpuPercent: 0,
            manageable: true, stopToken: "t", ppid: 1, parentChain: [],
            hostLabel: "脱离宿主的孤儿节点", isOrphan: true, childCount: 0
        )
        // 首次出现孤儿 PID 5001 -> 发送 1 次
        state.applyDevPortsResult([orphanA])
        // 同一孤儿 PID 5001 重复刷新 -> 去重不重复刷屏
        state.applyDevPortsResult([orphanA])

        // 清理计划达到 5 GiB 阈值 -> 发送 1 次；持续高于阈值不重复发送；回落后再次跨越可再次提醒
        let sixGiB = UInt64(6) * 1024 * 1024 * 1024
        let bigItem = PlanItem(
            id: "c1", title: "缓存", category: "cache", group: nil, path: nil, reason: nil,
            bytes: sixGiB, protected: false, selectedByDefault: true, requiresAdmin: false, metadata: nil
        )
        let bigPlan = PlanPayload(
            planId: "p-big", kind: "clean", effect: "trash",
            expiresInSecs: 1800, totalBytes: sixGiB, items: [bigItem], warnings: []
        )
        state.applyCleanPlanResult(bigPlan)
        state.applyCleanPlanResult(bigPlan)

        // 执行完成回执（成功 vs 部分失败）
        let okSummary = ExecutionSummary(
            planId: "p1", kind: "clean", journalPath: "j", results: [],
            succeeded: 2, skipped: 0, failed: 0, cancelled: 0, partial: 0,
            reclaimedBytes: 1024, replayAllowed: false
        )
        state.reportExecutionSummaryPulse(okSummary)

        let failSummary = ExecutionSummary(
            planId: "p2", kind: "clean", journalPath: "j", results: [],
            succeeded: 0, skipped: 0, failed: 1, cancelled: 0, partial: 0,
            reclaimedBytes: 0, replayAllowed: false
        )
        state.reportExecutionSummaryPulse(failSummary)

        // 关闭开关后不再发送任何脉冲
        state.haloPulseEnabled = false
        state.reportProcessStop(.init(pid: 5001, ok: true, message: "ok"), expectedPID: 5001)
        // 恢复默认开关值，避免污染测试进程 UserDefaults
        state.haloPulseEnabled = true

        let messages = readAvailableDatagrams(fd: fd)
        XCTAssertEqual(
            messages,
            [
                "remind|Orbit 检测到脱离宿主的孤儿监听端口",
                "remind|Orbit 发现超过 5 GB 可安全释放缓存",
                "remind|Orbit 已完成所选维护操作",
                "sad|Orbit 操作需复核",
            ]
        )
    }
}
