import AppKit
import Darwin
import SwiftUI

final class AppDelegate: NSObject, NSApplicationDelegate {
    var onTerminate: (() -> Void)?

    func applicationWillTerminate(_ notification: Notification) {
        onTerminate?()
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        // 保持菜单栏迷你 HUD 常驻；可从菜单栏一键退出或重开主窗口
        false
    }
}

@main
enum OrbitEntrypoint {
    static func main() {
        signal(SIGPIPE, SIG_IGN)
        if CommandLine.arguments.contains("--self-check") {
            OrbitSelfCheck.runAndExit()
        }
        TalosMacCareApp.main()
    }
}

struct TalosMacCareApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) var appDelegate
    @StateObject private var state = AppState()

    init() {
        // 避免向已退出子进程管道写入时触发 SIGPIPE 终止整个应用
        signal(SIGPIPE, SIG_IGN)
    }

    var body: some Scene {
        Window("TALOS Orbit", id: "main-window") {
            MainWindowView(state: state)
                .frame(minWidth: 980, minHeight: 660)
                .onAppear {
                    appDelegate.onTerminate = { [weak state] in
                        MainActor.assumeIsolated {
                            state?.shutdown()
                        }
                    }
                    state.bootstrap()
                }
        }
        .windowToolbarStyle(.unified)
        .defaultSize(width: 1160, height: 760)

        // 模块 5：macOS 原生菜单栏常驻迷你 HUD
        MenuBarExtra {
            MenuBarHUDView(state: state)
        } label: {
            let cpuText = state.isWatchingStatus ? state.status.map { "\(Int($0.cpu.usagePercent))%" } ?? "" : ""
            if state.useTalosBallMenuBarIcon, let mbImg = state.selectedIconVariant.menuBarIconImage {
                HStack(spacing: 4) {
                    Image(nsImage: mbImg)
                        .renderingMode(.template)
                    if !cpuText.isEmpty {
                        Text(cpuText)
                            .font(.system(size: 12, weight: .medium, design: .rounded).monospacedDigit())
                    }
                }
            } else {
                Label("Orbit \(cpuText)", systemImage: "gauge.with.dots.needle.33percent")
            }
        }
        .menuBarExtraStyle(.window)
    }
}
