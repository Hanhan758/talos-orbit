import XCTest
@testable import TalosMacCare

final class VisualSummaryTests: XCTestCase {
    func testMediaChartDoesNotCountDuplicatesTwice() throws {
        let data = Data(#"{"textBytes":100,"imageBytes":50,"audioBytes":30,"duplicateBytes":20,"compactedDuplicateBytes":12,"analyzedFiles":3,"eligibleFiles":4}"#.utf8)
        let metrics = try JSONDecoder().decode(InsightMetrics.self, from: data)
        let parts = MediaBreakdown(metrics)
        XCTAssertEqual(parts.other, 20)
        XCTAssertEqual(parts.parts.map(\.bytes).reduce(0,+), 100)
        XCTAssertEqual(orbitPercent(parts.repeated,of: parts.media), "25%")
        XCTAssertTrue(metrics.isPartial)
    }

    func testNoMetricsOrZeroBytesDoNotInventPercentages() throws {
        XCTAssertEqual(orbitPercent(0,of: 0), "—")
        let row = try JSONDecoder().decode(InsightRow.self, from: Data(#"{"title":"A","detail":"B","path":"/sample","level":"info","category":"Codex","bytes":50}"#.utf8))
        XCTAssertNil(row.metrics)
        XCTAssertEqual(MediaBreakdown(nil).total, 0)
        let empty = try JSONDecoder().decode(InsightMetrics.self, from: Data(#"{"textBytes":0,"audioBytes":4,"imageBytes":8,"duplicateBytes":7}"#.utf8))
        XCTAssertEqual(MediaBreakdown(empty).media, 0)
        XCTAssertEqual(MediaBreakdown(empty).repeated, 0)
    }

    func testSameArtifactNameShowsDifferentProjectsAndHonestTotals() {
        let items = ["Atlas","Echo"].map { key in
            PlanItem(id:key,title:"src-tauri / target",category:"Rust target",group:nil,
                     path:"/Projects/\(key)/apps/desktop/src-tauri/target",reason:nil,
                     bytes:key == "Atlas" ? 1000 : 12,protected:key == "Atlas",selectedByDefault:false,requiresAdmin:false,metadata:nil)
        }
        let identities = Dictionary(uniqueKeysWithValues: items.map { ($0.id,ArtifactIdentity($0)) })
        XCTAssertEqual(identities["Atlas"]?.project,"Atlas")
        XCTAssertEqual(identities["Echo"]?.project,"Echo")
        let plan = PlanPayload(planId:"test",kind:"build-artifacts",effect:"trash",expiresInSecs:10,totalBytes:12,items:items,warnings:[])
        let totals = ArtifactTotals(plan:plan,identities:identities)
        XCTAssertEqual(totals.total,1012)
        XCTAssertEqual(totals.locked,1000)
        XCTAssertEqual(totals.eligible,12)
        XCTAssertEqual(totals.parts.map(\.bytes).reduce(0,+),totals.total)
        XCTAssertEqual(totals.parts.first?.name,"Rust")
    }

    func testAssetGroupingKeepsProtectedCachesSeparate() {
        let items = ["safe","locked"].map { id in
            AiAssetEntry(id:id,name:id,category:"运行缓存",path:"/demo/"+id,note:"",bytes:80,protected:id=="locked")
        }
        let groups = AssetGroup.groups(items,theme: .light)
        XCTAssertEqual(groups.count,2)
        XCTAssertEqual(groups.last?.items.map(\.id), ["safe"])
        XCTAssertEqual(groups.reduce(0){ $0+$1.bytes },160)
    }

    func testProtectedChangeIsNotMisclassifiedAsCleanable() {
        let risk = InsightRow(title:"Repo",detail:"",category:"本地变更或状态未知",path:"/repo",level:"protected",bytes:99,delta:nil)
        XCTAssertEqual(ReviewGroup(risk),.attention)
        XCTAssertEqual(risk.level,"protected")
    }
}
