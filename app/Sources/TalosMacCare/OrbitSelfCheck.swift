import AppKit
import Darwin
import Foundation

struct OrbitSelfCheckItem: Codable, Equatable, Sendable {
    let name: String
    let ok: Bool
    let detail: String
}

struct OrbitSelfCheckReport: Codable, Equatable, Sendable {
    let app: String
    let bundleId: String
    let version: String
    let startup: Bool
    let themeLoaded: Bool
    let iconsLoaded: Bool
    let engineVerified: Bool
    let checks: [OrbitSelfCheckItem]
}

enum OrbitSelfCheck {
    struct Environment {
        var infoDictionary: [String: Any]
        var lightTokenCount: Int
        var darkTokenCount: Int
        var checkIcons: () -> (ok: Bool, detail: String)
        var engineBinary: URL?
        var timeoutSeconds: TimeInterval = 10.0

        static func live() -> Self {
            Self(
                infoDictionary: Bundle.main.infoDictionary ?? [:],
                lightTokenCount: TalosTheme.light.loadedTokenCount,
                darkTokenCount: TalosTheme.dark.loadedTokenCount,
                checkIcons: verifyLiveIcons,
                engineBinary: EngineClient.cachedEngineBinary,
                timeoutSeconds: 10.0
            )
        }
    }

    static func verifyLiveIcons() -> (ok: Bool, detail: String) {
        var loadedVariants = 0
        for variant in AppIconVariant.allCases {
            guard let appImg = variant.appIconImage, appImg.size.width > 0,
                  let menuImg = variant.menuBarIconImage, menuImg.size.width > 0 else {
                return (false, "图标变体 \(variant.rawValue) 资源缺失或无法解码。")
            }
            loadedVariants += 1
        }
        for symbolFile in ["TALOS-A-symbol.svg", "TALOS-A-symbol-reverse.svg"] {
            guard let url = AppIconVariant.locateIconURL(fileName: symbolFile),
                  let mark = NSImage(contentsOf: url), mark.size.width > 0 else {
                return (false, "品牌原件 \(symbolFile) 缺失或无法加载。")
            }
        }
        return (true, "已加载 \(loadedVariants) 套应用与菜单栏图标及品牌标志原件。")
    }

    static func verifyEngineHandshake(binaryURL: URL?, timeoutSeconds: TimeInterval = 10.0) -> (ok: Bool, detail: String) {
        guard let bin = binaryURL else {
            return (false, "未找到内置或本机编译的 talos-orbit-engine 可执行文件。")
        }
        guard FileManager.default.isExecutableFile(atPath: bin.path) else {
            return (false, "引擎文件不可执行：\(bin.lastPathComponent)。")
        }

        let proc = Process()
        proc.executableURL = bin
        proc.arguments = ["status", "--json"]
        let outPipe = Pipe()
        let errPipe = Pipe()
        proc.standardInput = FileHandle.nullDevice
        proc.standardOutput = outPipe
        proc.standardError = errPipe

        do {
            try proc.run()
        } catch {
            return (false, "启动引擎失败：\(displayPath(error.localizedDescription))")
        }

        let deadline = Date().addingTimeInterval(max(0.2, timeoutSeconds))
        let timer = DispatchSource.makeTimerSource(queue: .global(qos: .utility))
        let timedOutLock = NSLock()
        var didTimeout = false
        let waitTime = max(0.2, deadline.timeIntervalSinceNow)
        timer.schedule(deadline: .now() + waitTime)
        timer.setEventHandler {
            if proc.isRunning {
                timedOutLock.withLock { didTimeout = true }
                proc.terminate()
                let pid = proc.processIdentifier
                DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + 0.3) {
                    if proc.isRunning { _ = Darwin.kill(pid, SIGKILL) }
                }
            }
        }
        timer.resume()
        let stdoutData = outPipe.fileHandleForReading.readDataToEndOfFile()
        let stderrData = errPipe.fileHandleForReading.readDataToEndOfFile()
        proc.waitUntilExit()
        timer.cancel()

        if timedOutLock.withLock({ didTimeout }) {
            return (false, "引擎 status --json 握手超时。")
        }
        guard proc.terminationStatus == 0 else {
            let errText = String(data: stderrData, encoding: .utf8)?
                .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            let suffix = errText.isEmpty ? "" : "（\(displayPath(String(errText.prefix(160))))）"
            return (false, "引擎退出码异常：\(proc.terminationStatus)\(suffix)。")
        }
        guard !stdoutData.isEmpty else {
            return (false, "引擎未返回 JSON 响应。")
        }

        do {
            let response = try JSONDecoder().decode(EngineResponse<SystemStatusSnapshot>.self, from: stdoutData)
            guard response.ok, let snapshot = response.data else {
                let reason = response.error?.message ?? "响应缺少状态数据"
                return (false, "引擎返回失败：\(displayPath(reason))")
            }
            guard !snapshot.osVersion.isEmpty,
                  snapshot.cpu.logicalCores > 0,
                  snapshot.memory.totalBytes > 0,
                  snapshot.disk.totalBytes > 0 else {
                return (false, "引擎返回的主机指标字段不完整。")
            }
            let osLabel = snapshot.osVersion.hasPrefix("macOS") ? snapshot.osVersion : "macOS \(snapshot.osVersion)"
            return (
                true,
                "只读零落盘握手通过（\(osLabel) · \(snapshot.cpu.logicalCores) 核）。"
            )
        } catch {
            return (false, "解析引擎响应失败：\(displayPath(error.localizedDescription))")
        }
    }

    static func evaluate(_ env: Environment = .live()) -> OrbitSelfCheckReport {
        let appName = (env.infoDictionary["CFBundleDisplayName"] as? String)
            ?? (env.infoDictionary["CFBundleName"] as? String)
            ?? "TALOS Orbit"
        let bundleId = (env.infoDictionary["CFBundleIdentifier"] as? String)?
            .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let version = (env.infoDictionary["CFBundleShortVersionString"] as? String)?
            .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""

        let bundleOk = !bundleId.isEmpty && !version.isEmpty
        let bundleCheck = OrbitSelfCheckItem(
            name: "bundle",
            ok: bundleOk,
            detail: bundleOk
                ? "\(appName) (\(bundleId)) v\(version)"
                : "Info.plist 缺少有效的 CFBundleIdentifier 或 CFBundleShortVersionString。"
        )

        let themeOk = env.lightTokenCount > 0 && env.darkTokenCount > 0
        let themeCheck = OrbitSelfCheckItem(
            name: "theme",
            ok: themeOk,
            detail: themeOk
                ? "亮色 \(env.lightTokenCount) 项 · 暗色 \(env.darkTokenCount) 项语义令牌加载正常。"
                : "未能加载 theme.json 亮/暗主题语义令牌（light=\(env.lightTokenCount), dark=\(env.darkTokenCount)）。"
        )

        let iconResult = env.checkIcons()
        let iconCheck = OrbitSelfCheckItem(
            name: "icons",
            ok: iconResult.ok,
            detail: iconResult.detail
        )

        let engineResult = verifyEngineHandshake(binaryURL: env.engineBinary, timeoutSeconds: env.timeoutSeconds)
        let engineCheck = OrbitSelfCheckItem(
            name: "engine",
            ok: engineResult.ok,
            detail: engineResult.detail
        )

        let checks = [bundleCheck, themeCheck, iconCheck, engineCheck]
        let allPassed = bundleOk && themeOk && iconResult.ok && engineResult.ok
        return OrbitSelfCheckReport(
            app: appName,
            bundleId: bundleId,
            version: version,
            startup: allPassed,
            themeLoaded: themeOk,
            iconsLoaded: iconResult.ok,
            engineVerified: engineResult.ok,
            checks: checks
        )
    }

    static func encodeJSON(_ report: OrbitSelfCheckReport) throws -> Data {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        var data = try encoder.encode(report)
        data.append(0x0A)
        return data
    }

    static func runAndExit() -> Never {
        let report = evaluate(.live())
        if report.startup {
            do {
                let json = try encodeJSON(report)
                FileHandle.standardOutput.write(json)
                Darwin.exit(0)
            } catch {
                let msg = "ERROR: 自检回执编码失败：\(displayPath(error.localizedDescription))\n"
                if let data = msg.data(using: .utf8) {
                    FileHandle.standardError.write(data)
                }
                Darwin.exit(1)
            }
        } else {
            let failedReasons = report.checks
                .filter { !$0.ok }
                .map { "[\($0.name)] \(displayPath($0.detail))" }
                .joined(separator: "\n")
            let header = "TALOS Orbit 启动自检未通过（\(report.bundleId.isEmpty ? "unknown-bundle" : report.bundleId)）：\n\(failedReasons)\n"
            if let data = header.data(using: .utf8) {
                FileHandle.standardError.write(data)
            }
            Darwin.exit(1)
        }
    }
}
