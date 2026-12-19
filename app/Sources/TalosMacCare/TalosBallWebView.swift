import SwiftUI
import WebKit

/// 局部 WKWebView 承载 TalosBall 0.3.0 原 runtime（严格离线本地加载，直接驱动原生 31 种情绪/工作态特效）
struct TalosBallWebView: NSViewRepresentable {
    let isDark: Bool
    var emotion: String = "02"
    var active: Bool = true

    func makeCoordinator() -> Coordinator {
        Coordinator(emotion: emotion, active: active)
    }

    func makeNSView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()

        // 在页面脚本执行前注入启动配置，使用 JSON 序列化避免参数拼接注入
        let reduced = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        let bootConfig: [String: Any] = [
            "visible": active,
            "reduced": reduced,
            "emotion": emotion,
        ]
        if let jsonData = try? JSONSerialization.data(withJSONObject: bootConfig),
           let jsonString = String(data: jsonData, encoding: .utf8) {
            let bootJS = "window.__talosBallConfiguration = \(jsonString);"
            let script = WKUserScript(source: bootJS, injectionTime: .atDocumentStart, forMainFrameOnly: true)
            config.userContentController.addUserScript(script)
        }

        let webView = WKWebView(frame: .zero, configuration: config)
        webView.setValue(false, forKey: "drawsBackground")
        webView.allowsBackForwardNavigationGestures = false
        webView.navigationDelegate = context.coordinator

        if let htmlURL = locateTalosBallHTML() {
            let folderURL = htmlURL.deletingLastPathComponent()
            context.coordinator.entry = htmlURL.standardizedFileURL
            webView.loadFileURL(htmlURL, allowingReadAccessTo: folderURL)
        }
        return webView
    }

    func updateNSView(_ webView: WKWebView, context: Context) {
        let reduced = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        if context.coordinator.emotion != emotion {
            context.coordinator.emotion = emotion
            webView.callAsyncJavaScript(
                "window.__talosBallHost && window.__talosBallHost.setEmotion(emotion);",
                arguments: ["emotion": emotion],
                in: nil,
                in: .page,
                completionHandler: nil
            )
        }
        if context.coordinator.active != active {
            context.coordinator.active = active
            webView.callAsyncJavaScript(
                "window.__talosBallHost && window.__talosBallHost.setPresentation(active, reduced);",
                arguments: ["active": active, "reduced": reduced],
                in: nil,
                in: .page,
                completionHandler: nil
            )
        }
    }

    static func dismantleNSView(_ webView: WKWebView, coordinator: Coordinator) {
        webView.evaluateJavaScript("window.__talosBallHost && window.__talosBallHost.destroy();", completionHandler: nil)
        webView.stopLoading()
        webView.navigationDelegate = nil
        webView.configuration.userContentController.removeAllUserScripts()
    }

    final class Coordinator: NSObject, WKNavigationDelegate {
        var emotion: String
        var active: Bool
        var entry: URL?

        func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction, decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
            let target = action.request.url?.standardizedFileURL
            decisionHandler(target != nil && target == entry && action.targetFrame?.isMainFrame == true ? .allow : .cancel)
        }

        init(emotion: String, active: Bool) {
            self.emotion = emotion
            self.active = active
        }

        func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
            let reduced = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
            let js = """
            if (window.__talosBallHost) {
                window.__talosBallHost.setPresentation(active, reduced);
                window.__talosBallHost.setEmotion(emotion);
            }
            """
            webView.callAsyncJavaScript(
                js,
                arguments: ["active": active, "reduced": reduced, "emotion": emotion],
                in: nil,
                in: .page,
                completionHandler: nil
            )
        }
    }

    private func locateTalosBallHTML() -> URL? {
        if let res = Bundle.main.resourceURL {
            let bundled = res.appendingPathComponent("TalosBall/index.html")
            if FileManager.default.fileExists(atPath: bundled.path) {
                return bundled
            }
        }
        guard Bundle.main.bundleURL.pathExtension != "app" else { return nil }
        let devPath = URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
            .appendingPathComponent("Resources/TalosBall/index.html")
        if FileManager.default.fileExists(atPath: devPath.path) {
            return devPath
        }
        return nil
    }
}
