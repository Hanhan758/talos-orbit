import AppKit
import SwiftUI

/// 仅作说明和筛选。勾选与保护始终依据签名计划，不根据标题或路径推断权限。
enum CleanupImpact: String {
    case compile = "重新编译"
    case regenerate = "自动重建"
    case download = "需重新下载"
    case fetch = "按需下载"
    case dependencies = "重装依赖"
    case logs = "移除日志"
    case archives = "移除归档"
    case symbols = "移除调试符号"
    case review = "需核实"
    case protected = "受保护"

    init(_ item: PlanItem) {
        if item.protected { self = .protected; return }
        // cleaner 的规则 ID 和 disk 的产物类型来自引擎的两份白名单。
        switch item.metadata?.ruleId {
        case "xcode-derived", "go-build": self = .compile
        case "agent-playwright", "agent-puppeteer": self = .download
        case "homebrew-cache", "cargo-cache", "npm-cache", "pnpm-cache", "yarn-cache",
             "bun-cache", "pip-cache", "uv-cache", "cocoapods-cache", "gradle-cache", "chrome-cache":
            self = .fetch
        case "agent-cursor-logs", "agent-claude-debug", "agent-codex-logs", "agent-agy-logs",
             "ai-ollama-logs", "ai-lmstudio-logs", "docker-logs", "user-logs":
            self = .logs
        case "agent-cursor-cache", "agent-cursor-data", "agent-claude-cache", "agent-vscode-data",
             "agent-agy-cache", "ai-lmstudio-cache", "xcode-sim-cache":
            self = .regenerate
        case "xcode-archives": self = .archives
        case "xcode-ios-support": self = .symbols
        default:
            switch item.category {
            case "Swift .build", "Rust target", "Next.js .next": self = .compile
            case "Node node_modules", "Python .venv", "Python venv": self = .dependencies
            case "Gradle 缓存": self = .fetch
            default:
                if item.category.hasPrefix("Xcode ") { self = .compile }
                else if ["Python 字节码", "pytest 缓存", "mypy 类型检查缓存", "Ruff 缓存"].contains(item.category) { self = .regenerate }
                else { self = .review }
            }
        }
    }

    var needsNetwork: Bool {
        self == .download || self == .fetch || self == .dependencies
    }

    var note: String {
        switch self {
        case .compile: "下次构建时需要重新生成产物，首次构建可能更慢。"
        case .regenerate: "再次使用相应功能时，应用会重新生成缓存。"
        case .download: "下次运行相关浏览器测试前可能需要重新下载内核。离线环境下建议保留。"
        case .fetch: "再次使用时可能需要联网获取文件。离线使用或依赖私有源时建议保留。"
        case .dependencies: "项目可能无法直接运行。请先确认依赖清单完整，且仍能访问安装源。"
        case .logs: "这些历史记录可能用于故障排查。如需追溯问题，请保留。"
        case .archives: "旧归档可能包含再次导出应用或分析崩溃所需的文件，请先确认已有备份。"
        case .symbols: "调试旧设备或分析历史崩溃时可能需要这些符号。"
        case .review: "无法确定重建方式，请先在访达中检查内容。"
        case .protected: "此项目不会加入清理清单。"
        }
    }
}

private struct CleanupItemIcon: View {
    let item: PlanItem
    let size: CGFloat
    let theme: TalosTheme

    private static let xcode = NSWorkspace.shared.urlForApplication(withBundleIdentifier: "com.apple.dt.Xcode")
    private static let homebrew = Bundle.main.url(forResource: "brew", withExtension: "png", subdirectory: "DevToolLogos")
        .flatMap { NSImage(contentsOf: $0) }

    var body: some View {
        Group {
            if item.category == "Xcode", let url = Self.xcode {
                AppFileIconView(path: url.path, size: size)
            } else if item.category == "Homebrew", let image = Self.homebrew {
                Image(nsImage: image).resizable().interpolation(.high).scaledToFit()
            } else {
                Image(systemName: symbol)
                    .font(.system(size: size * 0.76, weight: .regular))
                    .foregroundStyle(theme.accent)
            }
        }
        .frame(width: size, height: size).accessibilityHidden(true)
    }

    private var symbol: String {
        if CleanupImpact(item) == .logs { return "doc.text" }
        switch item.category {
        case "浏览器缓存", "浏览器": return "globe"
        case "AI IDE 缓存", "AI 客户端", "Agent 客户端": return "macwindow"
        case "Rust target", "Swift .build", "Xcode": return "hammer"
        case "Node node_modules", "Homebrew": return "shippingbox"
        case "Python .venv", "Python venv": return "chevron.left.forwardslash.chevron.right"
        default: return "folder"
        }
    }
}

struct CleanupTable: View {
    let items: [PlanItem]
    @Binding var inspectedID: String?
    @Binding var selection: Set<String>
    let readOnly: Bool
    let theme: TalosTheme

    var body: some View {
        Table(items, selection: $inspectedID) {
            TableColumn("") { item in
                if item.protected {
                    Image(systemName: "lock.fill").accessibilityLabel("受保护")
                } else {
                    Toggle("选择 \(displayPath(item.title))", isOn: Binding(
                        get: { selection.contains(item.id) },
                        set: { checked in
                            guard !readOnly else { return }
                            if checked { selection.insert(item.id) } else { selection.remove(item.id) }
                        }
                    ))
                    .toggleStyle(.checkbox).labelsHidden().disabled(readOnly)
                }
            }.width(24)
            TableColumn("项目") { item in
                HStack(spacing: 8) {
                    CleanupItemIcon(item: item, size: 26, theme: theme)
                    Text(displayPath(item.title)).lineLimit(2).truncationMode(.middle)
                }
                .frame(minHeight: 44)
                .help(displayPath(item.title))
            }.width(min: 118, ideal: 230)
            TableColumn("清理后") { item in
                Text(CleanupImpact(item).rawValue).foregroundStyle(.secondary)
                    .help(CleanupImpact(item).note)
            }.width(92)
            TableColumn("大小") { item in
                Text(formatBytes(item.bytes)).monospacedDigit().frame(maxWidth: .infinity, alignment: .trailing)
            }.width(84)
        }
        .tableStyle(.inset(alternatesRowBackgrounds: false))
        .onChange(of: items.map(\.id), initial: true) { _, ids in
            if !ids.contains(where: { $0 == inspectedID }) { inspectedID = ids.first }
        }
    }
}

struct CleanupInspector: View {
    let item: PlanItem
    @Binding var selection: Set<String>
    let readOnly: Bool
    let theme: TalosTheme

    var artifact: ArtifactIdentity? = nil

    var body: some View {
        let impact = CleanupImpact(item)
        let chosen = selection.contains(item.id) && !item.protected
        VStack(spacing: 12) {
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    VStack(spacing: 8) {
                        if let artifact {
                            OrbitRowBadge(icon: artifact.symbol, color: artifact.color)
                        } else { CleanupItemIcon(item: item, size: 50, theme: theme) }
                        Text(artifact?.project ?? displayPath(item.title)).font(.headline).multilineTextAlignment(.center)
                        Text(formatBytes(item.bytes)).foregroundStyle(.secondary)
                    }
                    .frame(maxWidth: .infinity).padding(.vertical, 8)
                    Divider()
                    Label(impact.rawValue, systemImage: impact.needsNetwork ? "arrow.down.circle" : "info.circle")
                        .font(.headline).foregroundStyle(impact.needsNetwork ? theme.attention : theme.textPrimary)
                    if !item.protected || artifact == nil { Text(impact.note).lineSpacing(3) }
                    if let reason = item.reason, !reason.isEmpty, artifact == nil || item.protected {
                        Text(displayPath(reason)).font(.callout).foregroundStyle(.secondary)
                    }
                    if let path = item.path, !path.isEmpty {
                        Divider()
                        VStack(alignment: .leading, spacing: 6) {
                            Text("位置").foregroundStyle(.secondary)
                            Text(displayPath(path)).textSelection(.enabled)
                            Button("在访达中显示") {
                                NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: path)])
                            }.buttonStyle(.link)
                        }.font(.callout)
                    }
                    if artifact == nil {
                    Divider()
                    Label(item.protected ? "受保护" : item.selectedByDefault ? "此项默认勾选" : "此项默认不选",
                          systemImage: item.protected ? "lock.fill" : item.selectedByDefault ? "checkmark.circle" : "minus.circle")
                        .font(.callout).foregroundStyle(.secondary)
                    }
                }.padding(.horizontal, 16).padding(.top, 16)
            }.id(item.id)
            if artifact == nil || !item.protected {
            Button(chosen ? "移出清单" : "加入清单") {
                guard !item.protected, !readOnly else { return }
                if chosen { selection.remove(item.id) } else { selection.insert(item.id) }
            }
            .disabled(item.protected || readOnly)
            .controlSize(.large).padding(.bottom, 16)
            }
        }
        .background(.regularMaterial)
    }
}
