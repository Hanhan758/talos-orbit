import AppKit
import SwiftUI
import XCTest
@testable import TalosMacCare

final class InsightsTests: XCTestCase {
    func testTabsAndFolderChangesDropStaleSelection() {
        var model = InsightState()
        XCTAssertEqual(InsightTab.allCases.count, 6)
        model.tab = .copies
        model.setFolder("/example")
        model.selected = ["old"]
        model.setFolder("/other")
        XCTAssertTrue(model.selected.isEmpty)
        XCTAssertEqual(model.payload["minBytes"] as? Int, 1_048_576)
        model.tab = .backups
        model.verify = true
        XCTAssertEqual(model.payload["standardLocations"] as? Bool, true)
        XCTAssertEqual(model.payload["verifyHashes"] as? Bool, false)
        model.setFolder("/example")
        XCTAssertEqual(model.payload["verifyHashes"] as? Bool, true)
        model.tab = .growth
        XCTAssertNil(model.folder)
    }
    func testDefaultBackupScopeAndHistoryControls() throws {
        var state = InsightState()
        state.tab = .backups
        state.verify = true
        XCTAssertNil(state.payload["path"])
        XCTAssertEqual(state.payload["verifyHashes"] as? Bool, false)
        XCTAssertEqual(state.payload["standardLocations"] as? Bool, true)
        let pref = try JSONDecoder().decode(GrowthPreferences.self,from:Data(#"{"recording":false,"keepDays":7}"#.utf8))
        XCTAssertFalse(pref.recording)
        XCTAssertEqual(pref.keepDays,7)
    }
    func testDiskReportAndDecliningTrend() throws {
        let report = try JSONDecoder().decode(InsightReport.self, from: Data(#"{"items":[{"title":"Cache","detail":"sample","category":"App","path":"/sample","level":"info","bytes":1,"delta":-3}],"notes":[],"series":[{"day":"2026-12-17","bytes":1}]}"#.utf8))
        XCTAssertEqual(report.items.first?.delta, -3)
        let disk = try JSONDecoder().decode(DiskScanResult.self, from: Data(#"{"rootPath":"/example","totalBytes":50,"totalFiles":2,"permissionGaps":0,"gapSamples":[],"accountingNote":"","entries":[],"cancelled":false,"totalExclusiveBytes":0,"totalSharedBytes":100}"#.utf8))
        XCTAssertEqual(disk.totalSharedBytes, 100)
        XCTAssertEqual(disk.totalExclusiveBytes, 0)
    }
    @MainActor func testOnlyEligibleCopiesReachConfirmation() {
        let state = AppState()
        let cases: [(String,Bool,UInt64)] = [("eligible",false,3),("blocked",true,10),("shared",false,0)]
        let items = cases.map { id,blocked,bytes in
            PlanItem(id:id,title:id,category:"duplicate",group:nil,path:nil,reason:nil,bytes:bytes,protected:blocked,selectedByDefault:false,requiresAdmin:false,metadata:nil)
        }
        state.insights.duplicatePlan = PlanPayload(planId:"demo",kind:"deduplicate",effect:"deduplicate",expiresInSecs:100,totalBytes:3,items:items,warnings:[])
        state.confirmDuplicates()
        XCTAssertNil(state.pendingConfirmPlan)
        state.insights.selected = ["eligible","blocked","shared","stale"]
        state.confirmDuplicates()
        XCTAssertEqual(state.pendingConfirmIds, ["eligible"])
        XCTAssertTrue(state.pendingConfirmPlan?.effectSummary.contains("APFS") == true)
    }
    @MainActor func testGlassReportLayouts() throws {
        UserDefaults.standard.register(defaults: ["orbit.appearance":"system"])
        let state = AppState()
        state.selectedPage = .insights
        let rows = ["Codex 会话","Cursor 快照","Claude 项目"].enumerated().map { i,text in
            InsightRow(title:text,detail:"较基准的分配空间变化",category:"应用与开发",path:"/demo/Storage",level:i == 0 ? "warning" : "info",bytes:UInt64(8-i*2)*1_000_000_000,delta:i == 0 ? 603000000 : -6200000)
        }
        let points = (1...7).map { GrowthPoint(day:"12-\($0)",bytes:UInt64([12,13,12,14,15,18,18][$0-1])*1_000_000_000) }
        let sample = InsightReport(items:rows,notes:["比较基准 12-01 09:30 · 当前 12-07 09:30。"],series:points,cancelled:false)
        state.insights.reports[.growth] = sample
        for page in InsightTab.allCases {
            state.insights.tab = page
            for dark in [false,true] {
                state.systemScheme = dark ? .dark : .light
                let content = InsightsView(state:state).frame(width:790,height:580).environment(\.colorScheme, dark ? .dark : .light)
                let host = NSHostingView(rootView:content)
                host.frame = NSRect(x:0,y:0,width:790,height:580)
                host.layoutSubtreeIfNeeded()
                XCTAssertEqual(host.bounds.size,CGSize(width:790,height:580))
                if let destination = ProcessInfo.processInfo.environment["ORBIT_UI_CHECK_DIR"], page == .growth || page == .protection || page == .copies {
                    let path = URL(fileURLWithPath:destination).appendingPathComponent("\(page.operation)-\(dark).png")
                    let rep = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in:host.bounds))
                    host.cacheDisplay(in:host.bounds,to:rep)
                    try XCTUnwrap(rep.representation(using:.png,properties:[:])).write(to:path)
                }
            }
        }
    }
}
