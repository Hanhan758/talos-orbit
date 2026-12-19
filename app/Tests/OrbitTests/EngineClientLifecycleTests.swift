import XCTest
@testable import TalosMacCare

/// 进程生命周期竞态：启动前取消、启动后立刻停止都不得闪退，也不得留下继续执行的进程。
final class EngineClientLifecycleTests: XCTestCase {
    private func requireEngine() throws {
        if EngineClient.cachedEngineBinary == nil {
            throw XCTSkip("未找到引擎二进制（可设置 TALOS_ORBIT_ENGINE_BIN）")
        }
    }

    func testJobCancelledBeforeLaunchNeverRuns() async throws {
        try requireEngine()
        let client = EngineClient()
        let id = UUID().uuidString
        client.cancelJob(id: id)
        do {
            let _: SystemStatusSnapshot = try await client.run(operation: "status", jobId: id, onProgress: { _ in })
            XCTFail("启动前已取消的任务不应执行")
        } catch EngineClientError.cancelled {
            // 预期
        }
    }

    func testRapidCancelAndWatchRestartDoNotCrash() async throws {
        try requireEngine()
        let client = EngineClient()
        for _ in 0..<40 {
            client.startStatusWatch(intervalMs: 500, onSnapshot: { _ in }, onStop: {})
            client.stopStatusWatch()
        }
        await withTaskGroup(of: Void.self) { group in
            for _ in 0..<20 {
                let id = UUID().uuidString
                group.addTask {
                    _ = try? await client.run(operation: "status", jobId: id, onProgress: { _ in }) as SystemStatusSnapshot
                }
                client.cancelJob(id: id)
            }
        }
        client.terminateAll()
    }
}
