import XCTest
@testable import TalosMacCare

final class UpdateReportTests: XCTestCase {
    private func finding(_ id: String, _ status: String = "available", tool: String = "",
                         version: String = "1.0", target: String = "1.1") -> UpdateFinding {
        UpdateFinding(id: id, name: id, current: version, target: target, provider: "官方",
                      status: status, note: "", source: "", tool: tool)
    }

    private func item(_ finding: UpdateFinding, formula: String? = nil, protected: Bool = false) -> PlanItem {
        let meta = PlanItemMetadata(targetVersion: finding.target, currentVersion: finding.current,
                                    token: formula, provider: formula == nil ? "CLI" : "homebrew-formula",
                                    updateId: finding.id, tool: finding.tool)
        return PlanItem(id: "plan-" + finding.id, title: finding.name, category: "测试", group: nil,
                        path: nil, reason: nil, bytes: 0, protected: protected, selectedByDefault: true,
                        requiresAdmin: false, metadata: meta)
    }

    private func plan(_ findings: [UpdateFinding], items: [PlanItem] = []) -> PlanPayload {
        PlanPayload(planId: "updates", kind: "app-update", effect: "update", expiresInSecs: 1800,
                    totalBytes: 0, items: items, warnings: [], findings: findings)
    }

    private func tool(_ name: String, version: String = "1.0", formula: String? = nil) -> DevToolEntry {
        DevToolEntry(id: "tool:" + name, name: name, category: "", version: version, path: "",
                     manager: formula == nil ? "官方安装" : "Homebrew", brewFormula: formula, hasUpdate: false)
    }

    func testDecodePlansWithAndWithoutFindings() throws {
        let fields = #""planId":"p","kind":"app-update","effect":"update","expiresInSecs":900,"totalBytes":0,"warnings":[],"items":[{"id":"brew-formula-git","title":"git","category":"tools","bytes":0,"protected":false,"selectedByDefault":false,"requiresAdmin":false,"metadata":{"token":"git","provider":"homebrew-formula","currentVersion":"1.0","targetVersion":"1.1","updateId":"formula:git"}}]"#
        let detail = #","findings":[{"id":"formula:git","name":"Git","current":"1.0","target":"1.1","provider":"Homebrew","status":"available","tool":"git","source":"https://example.org","note":""}]"#
        for extra in ["", detail] {
            let data = Data(("{"+fields+extra+"}").utf8)
            let report = UpdateReport(try JSONDecoder().decode(PlanPayload.self, from: data))
            XCTAssertEqual(report.availableCount, 1)
            XCTAssertEqual(report.selectable, ["brew-formula-git"])
            XCTAssertEqual(report.latest(for: tool("git", formula: "git")), "1.1")
        }
    }

    func testNoDoubleCountingAcrossFindingsAndPlanOrOtherStatuses() {
        let git = finding("formula:git")
        let rest = ["review", "unknown", "library", "optional", "current", "newStatus"].map { finding($0, $0) }
        let report = UpdateReport(plan([git, git, finding("Formula:Git")] + rest,
                                       items: [item(git, formula: "git")]))
        XCTAssertEqual(report.availableCount, 1)
        XCTAssertEqual(report.count(.unknown), 2)
        XCTAssertEqual(report.count(.current), 1)
        XCTAssertEqual(report.sections.values.flatMap { $0 }.count, 7)
        XCTAssertTrue(report.sections[.automatic]?.first?.matches("GIT") == true)
    }

    @MainActor func testOnlyActionableHomebrewItemsCanReachConfirmation() {
        let state = AppState()
        let git = finding("formula:git")
        let uv = finding("formula:uv")
        let node = finding("cli:node", tool: "node")
        let review = finding("formula:review", "review")
        let items = [item(git, formula: "git"), item(uv, formula: "uv", protected: true),
                     item(node), item(review, formula: "review")]
        state.devTools = [tool("node")]
        state.updatesPlan = plan([git, uv, node, review], items: items)
        XCTAssertEqual(state.updateReport?.availableCount, 3)
        XCTAssertEqual(state.updateReport?.count(.manual), 2)
        XCTAssertTrue(state.selectedUpdateIds.isEmpty)
        XCTAssertTrue(state.devTools[0].hasUpdate)
        state.selectedUpdateIds = Set(items.map(\.id))
        state.openUpdatesConfirm()
        XCTAssertEqual(state.pendingConfirmIds, [items[0].id])
        state.updatesPlan = nil
        XCTAssertFalse(state.devTools[0].hasUpdate)
        XCTAssertNil(state.devTools[0].latestVersion)
        XCTAssertTrue(state.selectedUpdateIds.isEmpty)
    }

    func testMatchingRespectsVersionManagerAndExactBinary() {
        let rustup = finding("cli:rustc", tool: "rustc")
        let python = finding("formula:python@3.14", version: "3.14.1_1", target: "3.14.2")
        let npm = finding("cli:npm", tool: "npm")
        let report = UpdateReport(plan([rustup, python, npm],
                                       items: [item(rustup), item(python, formula: "python@3.14"), item(npm)]))
        XCTAssertNil(report.latest(for: tool("rustc", formula: "rust")))
        XCTAssertNil(report.latest(for: tool("npm", version: "1.1")))
        XCTAssertNil(report.latest(for: tool("node")))
        XCTAssertEqual(report.latest(for: tool("npm")), "1.1")
        XCTAssertEqual(report.latest(for: tool("python3", version: "3.14.1", formula: "python@3")), "3.14.2")
        XCTAssertNil(report.latest(for: tool("python3", version: "3.12.4", formula: "python@3")))
    }

    @MainActor func testBatchCannotIncludeAuthorizationOrUnmetConditions() {
        let state = AppState()
        let rows = ["auto", "single", "busy", "denied", "managed", "other"].map {
            finding($0, $0 == "managed" ? "managed" : "available")
        }
        let items = zip(rows, ["automatic", "interactive", "automatic", "blocked", "automatic", "automatic"]).map { row, mode in
            var m = PlanItemMetadata(targetVersion: row.target, currentVersion: row.current, token: nil,
                                     provider: row.provider, updateId: row.id)
            m.actionKind = mode
            m.executor = row.id == "other" ? "not-supported" : "program"
            m.condition = row.id == "busy" ? "退出后重试" : ""
            return PlanItem(id: "plan-" + row.id, title: row.name, category: "test", group: nil,
                            path: nil, reason: nil, bytes: 0, protected: mode == "blocked",
                            selectedByDefault: false, requiresAdmin: false, metadata: m)
        }
        state.updatesPlan = plan(rows, items: items)
        XCTAssertEqual(state.updateReport?.availableCount, 5)
        XCTAssertEqual(state.updateReport?.count(.managed), 1)
        XCTAssertEqual(state.updateReport?.count(.conditional), 1)
        XCTAssertEqual(state.updateReport?.selectable, ["plan-auto"])
        XCTAssertEqual(state.updateReport?.interactive, ["plan-single"])
        state.selectedUpdateIds = Set(items.map(\.id))
        state.openUpdatesConfirm()
        XCTAssertEqual(state.pendingConfirmIds, ["plan-auto"])
        state.pendingConfirmPlan = nil
        state.openIndividualUpdate("plan-busy")
        XCTAssertNil(state.pendingConfirmPlan)
        state.openIndividualUpdate("plan-single")
        XCTAssertEqual(state.pendingConfirmIds, ["plan-single"])
    }

    func testHandoffNeverDisplaysCompleted() {
        let item = ExecutionItemResult(id: "test", title: "test", status: "handoff", message: "", bytes: 0)
        XCTAssertEqual(item.statusLabel, "待原渠道确认")
    }

    func testFilterDoesNotSelectUnrelatedGitHubReleases() {
        let row = UpdateFinding(id: "x", name: "Editor", current: "1", target: "2",
            provider: "官方", status: "available", note: "", source: "https://github.com/example/editor", tool: "")
        let report = UpdateReport(plan([row], items: [item(row, formula: "editor")]))
        XCTAssertEqual(report.sections[.automatic]?.first?.matches("git"), false)
    }
}
