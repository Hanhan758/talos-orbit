import XCTest
@testable import TalosMacCare

final class AppsVisualsTests: XCTestCase {
    private func port(_ pid: UInt32, _ number: UInt16, name: String = "node", manageable: Bool = true, token: String? = "demo") -> DevPortEntry {
        DevPortEntry(id: "\(pid)-\(number)", processName: name, address: "127.0.0.1", category: "开发服务",
                     reason: "", pid: pid, port: number, memoryBytes: 2048, cpuPercent: 1,
                     manageable: manageable, stopToken: token)
    }

    func testProcessSearchRetainsAllAddressesAndUsesStrictestProtection() throws {
        let groups = PortProcess.groups([port(10, 4000), port(10, 3000, manageable: false), port(22, 8000)])
        XCTAssertEqual(groups.map(\.id), [10, 22])
        let match = try XCTUnwrap(groups.first { $0.matches("4000") })
        XCTAssertEqual(match.listeners.map(\.port), [3000, 4000])
        XCTAssertEqual(match.status, .locked)
        XCTAssertEqual(groups.last?.status, .manageable)
        XCTAssertTrue(match.matches("NODE"))
        XCTAssertFalse(match.matches("8000"))
    }

    func testProcessNameConflictCannotBeStopped() {
        let group = PortProcess.groups([port(1, 4000), port(1, 3999, name: "other")])
        XCTAssertEqual(group.first?.manageable, false)
    }

    func testNoTokenOrMixedProcessSnapshotsAreReadOnly() {
        XCTAssertEqual(PortProcess.groups([port(23, 3001, token: nil)]).first?.status, .locked)
        XCTAssertEqual(PortProcess.groups([port(23, 3001),port(23, 4001, token: "other")]).first?.status, .locked)
        XCTAssertEqual(PortProcess.groups([port(1, 1234)]).first?.status, .locked)
    }

    func testIPv4AndIPv6HaveSeparateConfirmationEntries() throws {
        var v4 = port(42, 3001)
        v4.family = "IPv4"
        let v6 = DevPortEntry(id:"v6", processName:"node", address:"[::1]", category:"开发服务",
                             reason:"", pid:42, port:3001, memoryBytes:2048, cpuPercent:1,
                             manageable:true, stopToken:"demo", family:"IPv6")
        let group = try XCTUnwrap(PortProcess.groups([v6,v4]).first)
        XCTAssertEqual(group.status, .manageable)
        XCTAssertEqual(group.endpoints,["IPv4 127.0.0.1:3001", "IPv6 [::1]:3001"])
        XCTAssertTrue(group.matches("[::1]"))
    }

    func testInventoryStatusesAreDisjoint() {
        let app = InstalledApp(id: "test", name: "Sample", bundleId: "org.example.Sample", version: "1.0",
                               path: "/Applications/Sample.app", bytes: 100, running: true, protected: true,
                               protectedReason: "Protected")
        XCTAssertEqual(AppInventoryStatus.app(app), .running)
        let entry = StartupEntry(id: "sample", label: "sample", path: "sample", domain: "demo", reason: "",
                                 program: nil, enabled: true, manageable: false, programExists: false)
        XCTAssertEqual(AppInventoryStatus.startup(entry), .missing)
    }
}
