import AppKit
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
struct TalosMacCareApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) var appDelegate
    @StateObject private var state = AppState()

    var body: some Scene {
        Window("TALOS Orbit", id: "main-window") {
            MainWindowView(state: state)
                .frame(minWidth: 980, minHeight: 660)
                .onAppear {
                    appDelegate.onTerminate = { [weak state] in
                        Task { @MainActor in
                            state?.shutdown()
                        }
                    }
                    state.bootstrap()
                }
        }
        .windowToolbarStyle(.unified)
        .defaultSize(width: 1096, height: 696)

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
