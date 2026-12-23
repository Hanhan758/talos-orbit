import XCTest
@testable import TalosMacCare

final class MutationActivityTests: XCTestCase {
    func testVersionPresentationKeepsDifferencesAndReleaseChannels() {
        XCTAssertEqual(VersionDisplay.transition("159.0.8154.110", "159.0.8154.113"), "159.0.8154.110 → …113")
        XCTAssertEqual(VersionDisplay.transition("26.1218.42203", "26.1218.51550"), "26.1218.42203 → …51550")
        XCTAssertEqual(VersionDisplay.transition("1.156.8.1774", "1.159.5.1849"), "1.156… → 1.159…")
        XCTAssertEqual(VersionDisplay.transition("0.1.7208", "0.1.7209"), "0.1.7208 → 0.1.7209")
        XCTAssertEqual(VersionDisplay.transition("2.0.0-rc.7", "2.0.0-rc.10"), "2.0.0-rc.7 → 2.0.0-rc.10")
    }

    func testGridWidthAndMonochromeSelection() {
        XCTAssertEqual(OrbitTileLayout.columns(for: 420, items: 4), 1)
        XCTAssertEqual(OrbitTileLayout.columns(for: 622, items: 4), 2)
        XCTAssertEqual(OrbitTileLayout.columns(for: 780, items: 4), 2)
        XCTAssertEqual(OrbitTileLayout.columns(for: 892, items: 4), 4)
        XCTAssertEqual(OrbitTileLayout.columns(for: 892, items: 1), 1)
        XCTAssertEqual(TalosTheme.light.selectionFill, .black)
        XCTAssertEqual(TalosTheme.light.selectionInk, .white)
        XCTAssertEqual(TalosTheme.dark.selectionFill, .white)
        XCTAssertEqual(TalosTheme.dark.selectionInk, .black)
    }

    func testUpdateGroupsKeepOnlyBalancedPairsTogether() {
        XCTAssertTrue(OrbitUpdateLayout.pairsSecondary(width: 720, individual: 4, blocked: 4))
        XCTAssertTrue(OrbitUpdateLayout.pairsSecondary(width: 892, individual: 3, blocked: 4))
        XCTAssertFalse(OrbitUpdateLayout.pairsSecondary(width: 510, individual: 4, blocked: 4))
        XCTAssertFalse(OrbitUpdateLayout.pairsSecondary(width: 720, individual: 4, blocked: 0))
        XCTAssertFalse(OrbitUpdateLayout.pairsSecondary(width: 720, individual: 1, blocked: 5))
        XCTAssertFalse(OrbitUpdateLayout.pairsSecondary(width: 1182, individual: 4, blocked: 4))
        XCTAssertEqual(OrbitUpdateLayout.statusColumns(width: 720, groups: 6), 3)
        XCTAssertEqual(OrbitUpdateLayout.statusColumns(width: 892, groups: 6), 3)
        XCTAssertEqual(OrbitUpdateLayout.statusColumns(width: 1182, groups: 6), 6)
    }

    func testStorageTilesRetainTitleAndSelectionSpace() {
        for width in [668, 708, 728, 900, 1190] {
            let count = OrbitTileLayout.columns(for: CGFloat(width), items: 24, minimum: 204)
            let available = CGFloat(width) - CGFloat(count - 1) * OrbitSpace.s12
            XCTAssertGreaterThanOrEqual(available / CGFloat(count), 204)
        }
    }

    private func item(_ id: String) -> PlanItem {
        PlanItem(id: id, title: "demo", category: "app", group: nil, path: nil, reason: nil,
                 bytes: 0, protected: false, selectedByDefault: true, requiresAdmin: false, metadata: nil)
    }

    private func event(_ seq: UInt64, job: String = "task", item: String? = nil,
                       completed: UInt64 = 0) -> ProgressEvent {
        ProgressEvent(type: "progress", jobId: job, phase: "executing", timestamp: "",
                      sequence: seq, completed: completed, total: 2, currentTitle: "demo",
                      message: nil, itemId: item)
    }

    func testAllPlanKindsUseTheirOwnProgressAndResults() {
        let cases: [(String, String, String)] = [
            ("app-update", "更新中", "更新"), ("uninstall", "卸载中", "卸载"),
            ("startup-enable", "正在启用启动项", "启用"), ("startup-disable", "正在停用启动项", "停用"),
            ("deduplicate", "正在去重", "去重"), ("clean", "正在清理缓存", "缓存"),
            ("orphans", "正在清理卸载残留", "残留"), ("disk-trash", "正在移入废纸篓", "废纸篓"),
            ("build-artifacts", "正在清理构建产物", "构建产物")
        ]
        for (kind, title, verb) in cases {
            let op = OperationKind(kind: kind, effect: "trash")
            XCTAssertEqual(op.progress, title, kind)
            XCTAssertTrue(op.action.contains(verb), kind)
            XCTAssertTrue(op.result.contains(verb), kind)
        }
        XCTAssertEqual(OperationKind(kind: "clean", effect: "trash", aiCleanup: true), .aiClean)
        XCTAssertEqual(OperationKind(kind: "app-update", effect: "update", aiCleanup: true), .update)
        XCTAssertEqual(OperationKind(kind: "unknown", effect: "update"), .update)
        XCTAssertEqual(OperationKind(kind: "unknown", effect: "").progress, "处理中")
    }

    func testPreflightIdentityAndLateEvents() {
        var task = MutationActivity(jobID: "task", operation: .update, items: [item("a"), item("b")])
        XCTAssertEqual(task.title, "更新中")
        XCTAssertTrue(task.detail.contains("核对"))
        XCTAssertNil(task.currentItem)
        task.accept(event(1))
        XCTAssertNil(task.currentItem, "同名项目不能猜图标")
        task.accept(event(3, item: "b", completed: 1))
        task.accept(event(4, job: "old", item: "a"))
        task.accept(event(2, item: "a"))
        XCTAssertEqual(task.currentItem?.id, "b")
        XCTAssertEqual(task.progress?.completed, 1)
        task.accept(event(5, item: "b", completed: 2))
        XCTAssertTrue(task.detail.contains("汇总"))
        task.requestCancellation()
        task.accept(event(6, item: "a"))
        XCTAssertEqual(task.title, "正在停止操作")
        XCTAssertFalse(task.canCancel)
        XCTAssertEqual(task.progress?.sequence, 5)
    }

    func testOlderEngineProgressWithNoItemID() throws {
        let raw = #"{"type":"progress","phase":"executing","sequence":1,"timestamp":"","jobId":"task","completed":0,"total":1,"currentTitle":"demo"}"#
        let ev = try JSONDecoder().decode(ProgressEvent.self, from: Data(raw.utf8))
        var task = MutationActivity(jobID: "task", operation: .uninstall, items: [item("app")])
        task.accept(ev)
        XCTAssertEqual(task.currentItem?.id, "app")
        XCTAssertEqual(task.title, "卸载中")
    }

    @MainActor
    func testStopFailuresAndChangedPIDCannotShowSuccess() {
        let task = MutationActivity(jobID: "stop", operation: .stopProcess, items: [], processName: "test")
        XCTAssertEqual(task.title, "正在停止进程")
        XCTAssertFalse(task.canCancel)
        XCTAssertEqual(task.detail, "test")
        let state = AppState()
        state.reportProcessStop(.init(pid: 1, ok: false, message: "拒绝"), expectedPID: 1)
        XCTAssertNil(state.toastMessage)
        XCTAssertEqual(state.bannerError, "拒绝")
        state.reportProcessStop(.init(pid: 2, ok: true, message: "完成"), expectedPID: 1)
        XCTAssertNil(state.toastMessage)
        XCTAssertNotNil(state.bannerError)
        state.reportProcessStop(.init(pid: 1, ok: true, message: "完成"), expectedPID: 1)
        XCTAssertNil(state.bannerError)
        XCTAssertEqual(state.toastMessage, "完成")
    }

    @MainActor
    func testArtworkRestrictsPathsAndRejectsMismatchedApps() {
        XCTAssertNil(InstalledArtwork.enclosingBundle("/tmp/Example.app"))
        XCTAssertNil(InstalledArtwork.enclosingBundle("/Applications/../tmp/Example.app"))
        XCTAssertNil(InstalledArtwork.enclosingBundle("https://example.invalid/Test.app"))
        XCTAssertEqual(InstalledArtwork.enclosingBundle("/Applications/Outer.app/Contents/Helper.app"), "/Applications/Outer.app")
        XCTAssertNil(InstalledArtwork.icon("/System/Applications/Calculator.app", identity: "wrong.id"))
        XCTAssertNil(InstalledArtwork.runningIcon(pid: UInt32.max, name: "test"))
    }

    func testShortRowRetainsRiskAndFullDetails() {
        let finding = UpdateFinding(id: "io.tailscale.ipn.macsys", name: "Tailscale", current: "1", target: "2",
                                    provider: "vendor", status: "available", note: nil, source: "source", tool: nil)
        let row = UpdateReport.Row(finding: finding, section: .interactive, planItemId: "a", formula: nil,
                                   actionDetail: "检查签名和版本", condition: nil, needsAuthorization: false)
        XCTAssertTrue(row.summary?.contains("中断网络") == true)
        XCTAssertEqual(row.details, ["检查签名和版本", "source"])
    }
}
