import XCTest
@testable import TalosMacCare

final class AiEcosystemDomainTests: XCTestCase {
    func testSafeAiCleanPolicyExcludesProtectedAndReviewSlimAndDevTools() throws {
        let json = """
        {
          "planId": "p1", "kind": "clean", "effect": "trash", "expiresInSecs": 1800, "totalBytes": 400, "warnings": [],
          "items": [
            {"id":"safe-doubao","title":"豆包缓存","category":"模型厂商桌面端","group":"智能体开发缓存","bytes":100,"protected":false,"selectedByDefault":true,"requiresAdmin":false,"metadata":{"ruleId":"ai-doubao-cache","appId":"doubao","safetyTier":"safeCache"}},
            {"id":"slim-playwright","title":"Playwright","category":"AI 隐形运行时","group":"智能体开发缓存","bytes":100,"protected":false,"selectedByDefault":false,"requiresAdmin":false,"metadata":{"ruleId":"agent-playwright","appId":"playwright","safetyTier":"reviewSlim"}},
            {"id":"locked-codex","title":"Codex 记忆","category":"终端智能体","group":"智能体开发缓存","bytes":100,"protected":true,"selectedByDefault":false,"requiresAdmin":false,"metadata":{"ruleId":"codex-home","appId":"codex","safetyTier":"protectedAsset"}},
            {"id":"dev-xcode","title":"Xcode","category":"Xcode","group":"开发者工具缓存","bytes":100,"protected":false,"selectedByDefault":true,"requiresAdmin":false,"metadata":{"ruleId":"xcode-derived"}}
          ]
        }
        """
        let plan = try JSONDecoder().decode(PlanPayload.self, from: Data(json.utf8))
        XCTAssertEqual(AiCleanupPolicy.safeAiCleanIds(in: plan), ["safe-doubao"])
        XCTAssertEqual(AiCleanupPolicy.matchingCleanIds(in: plan, appId: "doubao"), ["safe-doubao"])
        XCTAssertEqual(AiCleanupPolicy.matchingCleanIds(in: plan, appId: "codex"), [])
        XCTAssertEqual(AiCleanupPolicy.matchingCleanIds(in: plan, appId: "playwright", tier: .reviewSlim), ["slim-playwright"])
        XCTAssertEqual(AiCleanupPolicy.matchingCleanIds(in: plan, appId: "playwright", tier: .safeCache), [])
    }

    @MainActor
    func testStoreDecodesRustProfilesAndFiltersByCategoryAndTier() throws {
        let json = """
        {
          "protectedBytes": 500, "cleanableBytes": 300, "totalBytes": 800,
          "safeCacheBytes": 200, "reviewSlimBytes": 100,
          "items": [],
          "profiles": [
            {
              "id": "doubao", "displayName": "豆包桌面端", "vendor": "字节跳动",
              "category": "vendorDesktop", "iconSymbol": "sparkles", "isHeuristic": false,
              "safeCacheBytes": 200, "reviewSlimBytes": 0, "protectedBytes": 0, "totalBytes": 200,
              "items": [
                {"id":"ai-doubao-cache","ruleId":"ai-doubao-cache","title":"豆包界面加速缓存","plainHint":"删后自动恢复","path":"/tmp/Doubao/Cache","bytes":200,"tier":"safeCache","protected":false}
              ]
            },
            {
              "id": "ollama", "displayName": "Ollama", "vendor": "Ollama",
              "category": "localModel", "iconSymbol": "cube", "isHeuristic": false,
              "safeCacheBytes": 0, "reviewSlimBytes": 0, "protectedBytes": 500, "totalBytes": 500,
              "items": [
                {"id":"ollama-models","ruleId":"ollama-models","title":"Ollama 模型权重","plainHint":"永久保护","path":"/tmp/.ollama/models","bytes":500,"tier":"protectedAsset","protected":true}
              ]
            }
          ]
        }
        """
        let report = try JSONDecoder().decode(AiAssetAuditReport.self, from: Data(json.utf8))
        let store = AiEcosystemStore()
        store.markScanning()
        XCTAssertTrue(store.phase.isScanning)

        store.apply(report: report)
        XCTAssertEqual(store.summary.appCount, 2)
        XCTAssertEqual(store.summary.safeCacheBytes, 200)
        XCTAssertEqual(store.summary.protectedBytes, 500)

        store.toggleTier(.safeCache)
        XCTAssertEqual(store.filteredProfiles.map(\.id), ["doubao"])

        store.toggleTier(.safeCache)
        store.toggleCategory(.localModel)
        XCTAssertEqual(store.filteredProfiles.map(\.id), ["ollama"])

        // 验证 Mole 式预选与防越权勾选逻辑
        XCTAssertEqual(store.selectedCleanableBytes, 200)
        XCTAssertEqual(store.selectedItemCount, 1)
        let ollama = store.allProfiles.first { $0.id == "ollama" }!
        store.toggleAppSelection(ollama)
        XCTAssertEqual(store.selectedCleanableBytes, 200) // 受保护项不可勾选
        let doubao = store.allProfiles.first { $0.id == "doubao" }!
        store.toggleAppSelection(doubao)
        XCTAssertEqual(store.selectedCleanableBytes, 0)
        store.selectSafePreset()
        XCTAssertEqual(store.selectedCleanableBytes, 200)
    }
}
