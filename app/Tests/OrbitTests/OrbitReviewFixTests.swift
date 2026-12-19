import XCTest
@testable import TalosMacCare

final class OrbitReviewFixTests: XCTestCase {
    private func makeScript(in dir: URL, name: String, body: String) throws -> URL {
        let url = dir.appendingPathComponent(name)
        let content = "#!/bin/sh\n\(body)\n"
        try content.write(to: url, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: url.path)
        return url
    }

    func testServeRequestTimesOutWithoutRetry() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("orbit-timeout-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let countFile = dir.appendingPathComponent("count.txt")
        let script = try makeScript(
            in: dir,
            name: "hang-engine.sh",
            body: """
            echo x >> "\(countFile.path)"
            sleep 30
            """
        )

        let client = EngineClient()
        client.engineBinaryOverride = script
        client.serveTimeout = 1.2
        defer { client.terminateAll() }

        let start = Date()
        do {
            let _: SystemStatusSnapshot = try await client.run(operation: "status")
            XCTFail("挂起的 serve 请求应超时失败")
        } catch let EngineClientError.processLaunchFailed(message) {
            XCTAssertTrue(message.contains("超时"), "错误消息应包含超时提示，实际为：\(message)")
        }
        let elapsed = Date().timeIntervalSince(start)
        XCTAssertLessThan(elapsed, 5.0, "超时应在约定时间内返回，而非无限挂起")

        // 给子进程退出留出短暂时间后再核对启动次数，确保未发生自动重试
        try? await Task.sleep(nanoseconds: 250_000_000)
        let raw = try String(contentsOf: countFile, encoding: .utf8)
        let launches = raw.split(separator: "\n").count
        XCTAssertEqual(launches, 1, "超时请求不得自动重试")
    }

    func testIsolatedStderrRetainsNonProgressLines() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("orbit-stderr-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let script = try makeScript(
            in: dir,
            name: "err-engine.sh",
            body: """
            cat >/dev/null
            printf 'first stderr detail\\nsecond stderr detail\\n' >&2
            exit 1
            """
        )

        let client = EngineClient()
        client.engineBinaryOverride = script
        do {
            let _: SystemStatusSnapshot = try await client.run(operation: "clean-plan")
            XCTFail("非零退出且无 stdout 时应抛错")
        } catch let EngineClientError.processLaunchFailed(message) {
            XCTAssertTrue(message.contains("first stderr detail"), "应保留第一行非进度 stderr，实际为：\(message)")
            XCTAssertTrue(message.contains("second stderr detail"), "应保留第二行非进度 stderr，实际为：\(message)")
        }
    }

    @MainActor
    func testConfirmRejectsStalePlanSnapshot() {
        let state = AppState()
        let item = PlanItem(
            id: "item-1", title: "缓存", category: "cache",
            group: nil, path: nil, reason: nil, bytes: 1024,
            protected: false, selectedByDefault: true, requiresAdmin: false, metadata: nil
        )
        let oldPlan = PlanPayload(
            planId: "plan-old", kind: "clean", effect: "trash",
            expiresInSecs: 1800, totalBytes: 1024, items: [item], warnings: []
        )
        let newPlan = PlanPayload(
            planId: "plan-new", kind: "clean", effect: "trash",
            expiresInSecs: 1800, totalBytes: 1024, items: [item], warnings: []
        )

        state.cleanPlan = oldPlan
        state.presentConfirmation(oldPlan)
        XCTAssertEqual(state.pendingConfirmPlan?.planId, "plan-old")

        // 模拟确认弹窗打开期间重新扫描生成新计划
        state.cleanPlan = newPlan
        state.confirmAndExecutePendingPlan()

        XCTAssertNil(state.pendingConfirmPlan)
        XCTAssertTrue(state.pendingConfirmIds.isEmpty)
        XCTAssertFalse(state.isExecutingMutation)
        XCTAssertEqual(state.bannerError, "计划已过期或已重新扫描，请重新核对后再执行。")
    }

    @MainActor
    func testConfirmRejectsClearedPlanSnapshot() {
        let state = AppState()
        let item = PlanItem(
            id: "item-1", title: "缓存", category: "cache",
            group: nil, path: nil, reason: nil, bytes: 1024,
            protected: false, selectedByDefault: true, requiresAdmin: false, metadata: nil
        )
        let oldPlan = PlanPayload(
            planId: "plan-old", kind: "clean", effect: "trash",
            expiresInSecs: 1800, totalBytes: 1024, items: [item], warnings: []
        )

        state.cleanPlan = oldPlan
        state.presentConfirmation(oldPlan)

        // 模拟确认弹窗打开期间触发重扫，当前计划被置空
        state.cleanPlan = nil
        state.confirmAndExecutePendingPlan()

        XCTAssertNil(state.pendingConfirmPlan)
        XCTAssertFalse(state.isExecutingMutation)
        XCTAssertEqual(state.bannerError, "计划已过期或已重新扫描，请重新核对后再执行。")
    }
}
