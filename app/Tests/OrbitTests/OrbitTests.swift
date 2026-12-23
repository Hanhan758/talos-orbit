import Metal
import XCTest
@testable import TalosMacCare

final class OrbitTests: XCTestCase {
    func testLightDefaultPreservesExplicitAndLegacyChoices() {
        XCTAssertEqual(OrbitAppearance.resolve(preference: nil, legacyDark: nil), .light)
        XCTAssertEqual(OrbitAppearance.resolve(preference: "unknown", legacyDark: nil), .light)
        XCTAssertEqual(OrbitAppearance.resolve(preference: nil, legacyDark: true), .dark)
        XCTAssertEqual(OrbitAppearance.resolve(preference: nil, legacyDark: false), .light)
        for choice in OrbitAppearance.allCases {
            XCTAssertEqual(OrbitAppearance.resolve(preference: choice.rawValue, legacyDark: choice != .dark), choice)
        }
    }

    func testSidebarGroupsKeepPageSelected() {
        XCTAssertEqual(SidebarPage.apps(.startup).sidebarItem, .apps(.uninstall))
        XCTAssertEqual(SidebarPage.apps(.orphans).sidebarItem, .apps(.uninstall))
        XCTAssertEqual(SidebarPage.apps(.updates).sidebarItem, .apps(.updates))
        XCTAssertEqual(SidebarPage.apps(.devTools).sidebarItem, .apps(.devTools))
        XCTAssertEqual(SidebarPage.apps(.ports).sidebarItem, .apps(.ports))
        XCTAssertEqual(SidebarPage.ai.sidebarItem, .ai)
    }

    func testDisplayPathOnlyAbbreviatesOwnHome() {
        XCTAssertEqual(displayPath(NSHomeDirectory() + "/Library"), "~/Library")
        XCTAssertEqual(displayPath(NSHomeDirectory() + "-other/Library"), NSHomeDirectory() + "-other/Library")
    }

    private func plan(bytes: UInt64) -> PlanPayload {
        let items = ["cache", "protected"].map { id in
            PlanItem(id: id, title: id, category: "缓存", group: "智能体开发缓存", path: nil, reason: nil,
                     bytes: bytes, protected: id == "protected", selectedByDefault: false, requiresAdmin: false, metadata: nil)
        }
        return PlanPayload(planId: "sample", kind: "clean", effect: "trash", expiresInSecs: 1800,
                           totalBytes: bytes, items: items, warnings: [])
    }

    func testDiskRingNeverExceedsCapacity() {
        let disk = DiskMetric(mountPoint: "/", totalBytes: 100, availableBytes: 20, usedBytes: 80, usagePercent: 80)
        for bytes: UInt64 in [0, 10, 80, 105, .max] {
            let segments = StorageSegment.distribution(disk: disk, apps: [], plan: plan(bytes: bytes))
            XCTAssertEqual(segments.reduce(0) { $0 + $1.bytes }, disk.totalBytes)
            XCTAssertEqual(segments.last?.bytes, disk.availableBytes)
            XCTAssertFalse(segments.contains { $0.bytes == 0 })
            if bytes > disk.usedBytes { XCTAssertEqual(segments.count, 2) }
        }
    }

    @MainActor func testReviewPreservesOnlyEligibleItemsAndRespectsGate() async {
        let state = AppState()
        state.cleanPlan = plan(bytes: 10)
        state.selectedCleanIds = ["stale", "protected", "cache"]
        state.gateStatus = GateStatus(locked: true, staleFromPreviousBoot: false, planId: nil, jobId: nil, reason: nil)
        state.openCleanConfirm()
        XCTAssertNil(state.pendingConfirmPlan)
        state.gateStatus = nil
        state.openCleanConfirm()
        XCTAssertEqual(state.pendingConfirmIds, ["cache"])
        state.updatesPlan = plan(bytes: 20)
        state.selectedUpdateIds = ["protected"]
        state.openUpdatesConfirm()
        XCTAssertEqual(state.pendingConfirmIds, ["cache"])
        XCTAssertEqual(state.pendingConfirmPlan?.totalBytes, 10)
    }

    func testStorageRingMapsProjectedSectorsToRealDestinations() {
        let parts: [StorageSegment] = [
            .init(id: .other, bytes: 5674), .init(id: .cache, bytes: 186),
            .init(id: .apps, bytes: 1680), .init(id: .available, bytes: 2460)
        ]
        let g = RingGeometry(size: CGSize(width: 316, height: 266), segments: parts)
        XCTAssertEqual(g.slices.count, 4)
        for sector in g.slices {
            let fraction = (sector.end - sector.start) / (2 * Double.pi)
            XCTAssertEqual(fraction, Double(sector.item.bytes) / 10_000, accuracy: 1e-9)
            let point = g.point(0.8 * g.radius, (sector.start + sector.end) / 2)
            XCTAssertEqual(g.hit(point), sector.item.id)
        }
        XCTAssertNil(g.hit(g.center))
        XCTAssertNil(g.hit(.zero))
        XCTAssertEqual(StorageSegment.Kind.cache.page, .clean)
        XCTAssertEqual(StorageSegment.Kind.apps.page, .apps(.uninstall))
        XCTAssertNil(StorageSegment.Kind.available.page)
    }

    func testRingHandlesOneOrTinySectors() {
        let size = CGSize(width: 270, height: 238)
        let one = RingGeometry(size: size, segments: [.init(id: .available, bytes: 100)])
        XCTAssertEqual(one.hit(one.point(one.radius * 0.8, -.pi / 2)), .available)
        XCTAssertEqual(one.hit(one.point(one.radius, -.pi / 2, lower: true)), .available)
        let small = RingGeometry(size: size, segments: [.init(id: .cache, bytes: 1), .init(id: .used, bytes: 1_000_000)])
        XCTAssertEqual(small.slices.count, 2)
        XCTAssertLessThan(small.slices[0].end - small.slices[0].start, 0.00001)
        XCTAssertTrue(RingGeometry(size: size, segments: []).slices.isEmpty)
    }

    func testCleanupNotesNeverOverrideProtection() throws {
        func item(_ rule: String, protected: Bool = false) throws -> PlanItem {
            let json = """
            {"id":"fixture","title":"test","category":"test","bytes":90,
             "protected":\(protected),"selectedByDefault":false,"requiresAdmin":false,
             "metadata":{"ruleId":"\(rule)"}}
            """
            return try JSONDecoder().decode(PlanItem.self, from: Data(json.utf8))
        }
        XCTAssertEqual(CleanupImpact(try item("agent-playwright")), .download)
        XCTAssertEqual(CleanupImpact(try item("xcode-derived")), .compile)
        XCTAssertEqual(CleanupImpact(try item("agent-playwright", protected: true)), .protected)
        XCTAssertEqual(CleanupImpact(try item("unclassified")), .review)
    }

    func testShadowTrapsInnerRaysAndOuterRaysEscape() {
        let w = 384, h = 321
        let grid = BlackHoleRenderer.orbits(width: w, height: h)
        XCTAssertTrue(grid.allSatisfy { $0.isFinite && (0...1).contains($0) })
        XCTAssertEqual(grid[(h - 1) * w + w / 12], 1)
        XCTAssertEqual(grid[(h - 1) * w + w / 3], 0)
    }

    func testMetalDiskMovesAndWrapsWithoutCut() throws {
        guard MTLCreateSystemDefaultDevice() != nil else { throw XCTSkip("当前环境没有 Metal 设备") }
        let renderer = try BlackHoleRenderer()
        let width = 320, height = 160
        let spec = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .bgra8Unorm, width: width, height: height, mipmapped: false)
        spec.storageMode = .shared
        spec.usage = .renderTarget
        let texture = try XCTUnwrap(renderer.device.makeTexture(descriptor: spec))
        func frame(_ time: Float) throws -> [UInt8] {
            let buffer = try XCTUnwrap(renderer.render(to: texture, time: time, dark: true))
            buffer.waitUntilCompleted()
            XCTAssertEqual(buffer.status, .completed)
            var pixels = [UInt8](repeating: 0, count: width * height * 4)
            pixels.withUnsafeMutableBytes {
                texture.getBytes($0.baseAddress!, bytesPerRow: width * 4, from: MTLRegionMake2D(0, 0, width, height), mipmapLevel: 0)
            }
            return pixels
        }
        let first = try frame(0)
        let later = try frame(1)
        let loop = try frame(24)
        XCTAssertEqual(first[3], 0)
        XCTAssertEqual(first[(height / 2 * width + width / 2) * 4 + 3], 255)
        XCTAssertGreaterThan(zip(first, later).filter { abs(Int($0) - Int($1)) > 10 }.count, 100)
        XCTAssertLessThan(zip(first, loop).filter { abs(Int($0) - Int($1)) > 3 }.count, 100)
    }
}
