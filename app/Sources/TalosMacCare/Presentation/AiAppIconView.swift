import AppKit
import SwiftUI

/// 全应用统一真实对象 Logo 解析器：
/// 1. TALOS 体系使用官方 v5「环」Logo；
/// 2. 已安装 macOS 应用优先通过 `.app` 包路径或 Bundle ID 读取系统真实高清图标；
/// 3. 命令行与开发工具使用包内官方 `DevToolLogos`（含高分辨率 `codex.svg`）；
/// 4. 全部命中结果驻留内存缓存，确保磁贴滚动 60fps 零卡顿。
enum AiAppIconResolver {
    @MainActor private static var cache: [String: NSImage] = [:]

    private static let appBundleCandidates: [String: [String]] = [
        "doubao": ["Doubao", "豆包"],
        "chatgpt": ["ChatGPT"],
        "claude-desktop": ["Claude"],
        "claude-code": ["Claude"],
        "gemini-cli": ["Gemini"],
        "grok-bot": ["Grok Bot"],
        "kimi": ["Kimi", "Kimi Desktop"],
        "deepseek-desktop": ["DeepSeek"],
        "qwen-desktop": ["Qwen", "Tongyi", "通义千问"],
        "yuanbao": ["Yuanbao", "腾讯元宝"],
        "grok-build": ["Grok Build", "Grok"],
        "perplexity": ["Perplexity"],
        "poe": ["Poe"],
        "monica": ["Monica"],
        "ima": ["ima", "ima.copilot"],
        "manus": ["Manus"],
        "flowith": ["Flowith"],
        "chatglm": ["ChatGLM", "智谱清言"],
        "minimax-desktop": ["Hailuo", "海螺 AI"],
        "cursor": ["Cursor"],
        "windsurf": ["Windsurf"],
        "trae": ["Trae", "Trae CN"],
        "antigravity": ["Antigravity", "Antigravity IDE"],
        "kiro": ["Kiro"],
        "vscode": ["Visual Studio Code"],
        "zed": ["Zed"],
        "qoder": ["Qoder", "Qoder CN"],
        "codebuddy": ["CodeBuddy"],
        "vscodium": ["VSCodium"],
        "void-ide": ["Void"],
        "pearai": ["PearAI"],
        "dsh": ["DeepSeek Harness", "DSH"],
        "workbuddy": ["WorkBuddy", "WorkBuddy AI"],
        "openclaw": ["OpenClaw"],
        "cherry-studio": ["Cherry Studio", "CherryStudio"],
        "chatbox": ["Chatbox"],
        "anythingllm": ["AnythingLLM"],
        "raycast-ai": ["Raycast"],
        "coze": ["Coze"],
        "dify": ["Dify"],
        "nowledge-mem": ["Nowledge Mem"],
        "magpie": ["Magpie"],
        "ollama": ["Ollama"],
        "lmstudio": ["LM Studio"],
        "comfyui": ["ComfyUI"],
        "jan": ["Jan"],
        "draw-things": ["Draw Things"],
        "gpt4all": ["GPT4All"],
    ]

    private static let devToolLogoCandidates: [String: String] = [
        "claude-code": "claude.png",
        "codex": "codex.svg",
    ]

    /// 供「缓存清理」按关键词/规则 ID 匹配真实应用与开发工具 Logo
    private static let planKeywordToApp: [(String, String)] = [
        ("chrome", "Google Chrome"),
        ("safari", "Safari"),
        ("antigravity", "Antigravity"),
        ("claude", "Claude"),
        ("cursor", "Cursor"),
        ("deepseek", "DeepSeek Harness"),
        ("dsh", "DeepSeek Harness"),
        ("docker", "Docker"),
        ("xcode", "Xcode"),
        ("obsidian", "Obsidian"),
        ("raycast", "Raycast"),
        ("doubao", "Doubao"),
        ("chatgpt", "ChatGPT"),
        ("windsurf", "Windsurf"),
        ("trae", "Trae"),
        ("ollama", "Ollama"),
        ("lm studio", "LM Studio"),
        ("visual studio code", "Visual Studio Code"),
        ("vs code", "Visual Studio Code"),
        ("firefox", "Firefox"),
        ("arc", "Arc"),
        ("edge", "Microsoft Edge"),
        ("wechat", "WeChat"),
        ("telegram", "Telegram"),
        ("slack", "Slack"),
        ("spotify", "Spotify"),
        ("figma", "Figma"),
        ("notion", "Notion"),
    ]

    private static let planKeywordToDevLogo: [(String, String)] = [
        ("codex", "codex.svg"),
        ("claude", "claude.png"),
        ("pnpm", "pnpm.png"),
        ("npm", "npm.png"),
        ("bun", "bun.png"),
        ("cargo", "cargo.png"),
        ("rust", "rustc.png"),
        ("sccache", "rustc.png"),
        ("uv", "uv.png"),
        ("pip", "python3.png"),
        ("python", "python3.png"),
        ("homebrew", "brew.png"),
        ("brew", "brew.png"),
        ("docker", "docker.png"),
        ("go-build", "go.png"),
        ("golang", "go.png"),
        ("swift", "swift.png"),
        ("git", "git.png"),
        ("node", "node.png"),
    ]

    @MainActor
    static func icon(for profile: AiAppProfile, dark: Bool) -> NSImage? {
        let key = "ai|\(profile.id)|\(dark ? "d" : "l")"
        if let hit = cache[key] { return hit }
        let resolved = resolveAiProfile(profile: profile, dark: dark)
        if let resolved { cache[key] = resolved }
        return resolved
    }

    @MainActor
    static func icon(for item: PlanItem, dark: Bool) -> NSImage? {
        let cacheKey = "plan|\(item.metadata?.appId ?? "")|\(item.metadata?.ruleId ?? "")|\(item.path ?? "")|\(item.title)|\(dark ? "d" : "l")"
        if let hit = cache[cacheKey] { return hit }
        let resolved = resolvePlanItem(item: item, dark: dark)
        if let resolved { cache[cacheKey] = resolved }
        return resolved
    }

    @MainActor
    private static func resolveAiProfile(profile: AiAppProfile, dark: Bool) -> NSImage? {
        if profile.id == "noos" {
            let file = dark ? "TALOS-A-symbol-reverse.svg" : "TALOS-A-symbol.svg"
            if let url = AppIconVariant.locateIconURL(fileName: file),
               let img = NSImage(contentsOf: url) { return img }
        }

        if let icon = bundleIcon(profile.displayName) { return icon }
        var names = appBundleCandidates[profile.id] ?? []
        names.append(profile.displayName)
        if let appIcon = findInstalledAppIcon(names: names) { return appIcon }

        if let file = devToolLogoCandidates[profile.id],
           let img = loadDevToolLogo(fileName: file) { return img }

        return nil
    }

    @MainActor
    private static func resolvePlanItem(item: PlanItem, dark: Bool) -> NSImage? {
        if let app = item.metadata?.appId {
            if let file = devToolLogoCandidates[app], let image = loadDevToolLogo(fileName: file) { return image }
            if let names = appBundleCandidates[app], let icon = findInstalledAppIcon(names: names) { return icon }
        }
        let haystack = [item.title, item.category, item.path ?? "", item.metadata?.ruleId ?? "", item.metadata?.appId ?? ""]
            .joined(separator: " ")
            .lowercased()

        // 1. 尝试直接通过路径末段作为 Bundle ID 查真实 App（如 com.openai.codex / com.google.Chrome）
        if let path = item.path {
            let leaf = URL(fileURLWithPath: path).lastPathComponent
            if let icon = bundleIcon(leaf) { return icon }
            if let appIcon = findInstalledAppIcon(names: [leaf]) { return appIcon }
        }

        // 2. 匹配已知 macOS 应用名
        let words = Set(haystack.split { !$0.isLetter && !$0.isNumber }.map(String.init))
        for (kw, appName) in planKeywordToApp where words.contains(kw) || (kw.contains(" ") && haystack.contains(kw)) {
            if let appIcon = findInstalledAppIcon(names: [appName]) { return appIcon }
        }

        // 3. 匹配包内官方 DevToolLogos
        for (kw, file) in planKeywordToDevLogo where words.contains(kw) || (kw.contains("-") && haystack.contains(kw)) {
            if let img = loadDevToolLogo(fileName: file) { return img }
        }

        // 4. TALOS 自身资产
        if haystack.contains("talos") || haystack.contains("noos") {
            let file = dark ? "TALOS-A-symbol-reverse.svg" : "TALOS-A-symbol.svg"
            if let url = AppIconVariant.locateIconURL(fileName: file),
               let img = NSImage(contentsOf: url) { return img }
        }

        return nil
    }

    @MainActor
    private static func bundleIcon(_ id: String) -> NSImage? {
        guard id.contains("."), !id.contains("/"), !id.contains(" ") else { return nil }
        let ids = id.hasSuffix(".launcher") ? [id, String(id.dropLast(".launcher".count))] : [id]
        for candidate in ids {
            if let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: candidate),
               let icon = InstalledArtwork.icon(url.path, identity: candidate) { return icon }
        }
        return nil
    }

    @MainActor
    private static func findInstalledAppIcon(names: [String]) -> NSImage? {
        let roots = ["/Applications", NSHomeDirectory() + "/Applications", "/System/Applications"]
        let fm = FileManager.default
        for root in roots {
            for name in names where !name.isEmpty && !name.contains("/") {
                let candidate = "\(root)/\(name).app"
                if fm.fileExists(atPath: candidate), let icon = InstalledArtwork.icon(candidate) {
                    return icon
                }
            }
        }
        return nil
    }

    private static func loadDevToolLogo(fileName: String) -> NSImage? {
        if let res = Bundle.main.resourceURL {
            let bundled = res.appendingPathComponent("DevToolLogos/\(fileName)")
            if FileManager.default.fileExists(atPath: bundled.path),
               let img = NSImage(contentsOf: bundled) { return img }
        }
        guard Bundle.main.bundleURL.pathExtension != "app" else { return nil }
        let devPath = URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
            .appendingPathComponent("Resources/DevToolLogos/\(fileName)")
        if FileManager.default.fileExists(atPath: devPath.path),
           let img = NSImage(contentsOf: devPath) { return img }
        return nil
    }
}

struct AiAppIconView: View {
    let profile: AiAppProfile
    let dark: Bool
    var size: CGFloat = OrbitArtworkSize.tile

    var body: some View {
        if let img = AiAppIconResolver.icon(for: profile, dark: dark) {
            Image(nsImage: img)
                .resizable()
                .interpolation(.high)
                .scaledToFit()
                .frame(width: size, height: size)
                .clipShape(RoundedRectangle(cornerRadius: size * 0.24, style: .continuous))
                .accessibilityHidden(true)
        } else {
            Image(systemName: profile.iconSymbol)
                .font(.system(size: size * 0.46, weight: .medium))
                .foregroundStyle(profile.category.tint)
                .frame(width: size, height: size)
                .background(profile.category.tint.opacity(0.13), in: RoundedRectangle(cornerRadius: size * 0.28, style: .continuous))
                .accessibilityHidden(true)
        }
    }
}

/// 缓存清理磁贴与详情共用的真实对象 Logo 视图
struct RealObjectIconView: View {
    let item: PlanItem
    let dark: Bool
    let theme: TalosTheme
    var size: CGFloat = OrbitArtworkSize.tile

    var body: some View {
        if let img = AiAppIconResolver.icon(for: item, dark: dark) {
            Image(nsImage: img)
                .resizable()
                .interpolation(.high)
                .scaledToFit()
                .frame(width: size, height: size)
                .clipShape(RoundedRectangle(cornerRadius: size * 0.24, style: .continuous))
                .accessibilityHidden(true)
        } else {
            let group = CacheGroup(item)
            Image(systemName: group == .developer ? "hammer" : group == .agent ? "sparkles" : "app.dashed")
                .font(.system(size: size * 0.44, weight: .medium))
                .foregroundStyle(group.color)
                .frame(width: size, height: size)
                .background(group.color.opacity(0.12), in: RoundedRectangle(cornerRadius: size * 0.26, style: .continuous))
                .accessibilityHidden(true)
        }
    }
}
