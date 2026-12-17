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

        // 在页面脚本执行前注入启动配置，确保 TalosBallRuntime 立即激活原生 RAF 渲染循环
        let reduced = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        let bootJS = """
        window.__talosBallConfiguration = {
            visible: \(active ? "true" : "false"),
            reduced: \(reduced ? "true" : "false"),
            emotion: "\(emotion)"
        };
        """
        let script = WKUserScript(source: bootJS, injectionTime: .atDocumentStart, forMainFrameOnly: true)
        config.userContentController.addUserScript(script)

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
            webView.evaluateJavaScript("window.__talosBallHost && window.__talosBallHost.setEmotion('\(emotion)');", completionHandler: nil)
        }
        if context.coordinator.active != active {
            context.coordinator.active = active
            webView.evaluateJavaScript("window.__talosBallHost && window.__talosBallHost.setPresentation(\(active ? "true" : "false"), \(reduced ? "true" : "false"));", completionHandler: nil)
        }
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
                window.__talosBallHost.setPresentation(\(active ? "true" : "false"), \(reduced ? "true" : "false"));
                window.__talosBallHost.setEmotion('\(emotion)');
            }
            """
            webView.evaluateJavaScript(js, completionHandler: nil)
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
