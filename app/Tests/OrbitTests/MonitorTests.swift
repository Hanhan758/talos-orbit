import XCTest
@testable import TalosMacCare

final class MonitorTests: XCTestCase {
    private func snapshot(_ n: Int, time: String = "2026-12-17T04:40:40.250Z") -> SystemStatusSnapshot {
        let processes = (0..<12).map { rank in
            ProcessEntry(pid: UInt32(n * 100 + rank), name: "Process \(rank)",
                         cpuPercent: Double(12 - rank), memoryBytes: UInt64(rank + 1), exePath: "unused")
        }
        return SystemStatusSnapshot(
            sampledAt: time, hostName: "test", osVersion: "macOS",
            cpu: CpuMetric(brand: "Sample", usagePercent: n == 7 ? 92 : 15, loadAvg1m: 1, loadAvg5m: 1,
                           loadAvg15m: 1, logicalCores: 8, physicalCores: nil),
            gpu: GpuMetric(model: nil, utilizationPercent: nil, rendererPercent: nil),
            memory: MemoryMetric(totalBytes: 100, usedBytes: UInt64(n), availableBytes: UInt64(100 - n),
                                 swapTotalBytes: 0, swapUsedBytes: 0, usagePercent: Double(n)),
            battery: BatteryMetric(present: false, levelPercent: nil, healthPercent: nil,
                                   temperatureCelsius: nil, isCharging: nil, externalConnected: nil,
                                   cycleCount: nil, designCapacityMah: nil, maxCapacityMah: nil, timeRemainingMins: nil),
            disk: DiskMetric(mountPoint: "/", totalBytes: 20, availableBytes: 10, usedBytes: 10, usagePercent: 50),
            network: NetworkMetric(rxBytesPerSec: UInt64(n * 1024), txBytesPerSec: 512, activeInterface: nil),
            thermal: ThermalMetric(cpuTempCelsius: nil, batteryTempCelsius: nil, fanRpm: nil, note: nil),
            topCpuProcesses: processes, topMemoryProcesses: Array(processes.reversed()), highCpuAlert: n == 7, warnings: []
        )
    }

    @MainActor func testRollingHistoryLinksPeaksToTheOriginalProcessLists() async throws {
        let state = AppState()
        XCTAssertNil(state.monitorSamples.peak(for: .cpu))
        for n in 0..<42 { state.recordStatus(snapshot(n)) }
        let samples = state.monitorSamples
        XCTAssertEqual(samples.count, 40)
        XCTAssertEqual(Set(samples.map(\.id)).count, 40, "同时刻收到的不同采样不能相互覆盖")
        XCTAssertEqual(state.memHistory.first, 2)
        XCTAssertEqual(state.rxHistory.last, 41)
        XCTAssertEqual(state.txHistory.last, 0.5)
        let peak = try XCTUnwrap(samples.peak(for: .cpu))
        XCTAssertEqual(peak.reading(.cpu), 92)
        XCTAssertEqual(peak.processes(.cpu).first?.id, 700)
        XCTAssertEqual(peak.processes(.memory).first?.id, 711)
        XCTAssertEqual(peak.processes(.cpu).count, 10)
        XCTAssertEqual(peak.processes(.memory).count, 10)
        XCTAssertTrue(peak.processes(.network).isEmpty)
        XCTAssertEqual(samples.peak(for: .memory)?.id, samples.last?.id)
        XCTAssertEqual(samples.peak(for: .network)?.reading(.network), 41 * 1024)
        for n in 42..<48 { state.recordStatus(snapshot(n)) }
        XCTAssertFalse(state.monitorSamples.contains { $0.id == peak.id })
        XCTAssertEqual(state.monitorSamples.peak(for: .cpu)?.id, state.monitorSamples.last?.id)
    }

    func testTimestampsRetainEngineMilliseconds() throws {
        let timestamp = try XCTUnwrap(MonitorSample(snapshot(1)).time)
        let wholeSecond = try XCTUnwrap(MonitorSample(snapshot(2, time: "2026-12-17T04:40:40Z")).time)
        XCTAssertEqual(timestamp.timeIntervalSince(wholeSecond), 0.25, accuracy: 0.001)
        XCTAssertNil(MonitorSample(snapshot(3, time: "missing")).time)
    }

    func testDialSelectsExactlyTheRenderedSampleAndIgnoresBlankSlots() {
        for slot in 0..<MonitorSample.capacity {
            let point = DialGeometry.point(slot: slot, radius: 95)
            XCTAssertEqual(DialGeometry.index(at: point, count: 40), slot)
            XCTAssertEqual(DialGeometry.index(at: point, count: 3), slot < 37 ? nil : slot - 37)
        }
        XCTAssertNil(DialGeometry.index(at: DialGeometry.center, count: 40))
        XCTAssertNil(DialGeometry.index(at: CGPoint(x: DialGeometry.center.x, y: DialGeometry.center.y + 100), count: 40))
    }
}
