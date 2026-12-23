import AppKit
import SwiftUI

/// 仅展示本机应用或工具的图标，不从网络获取，不作为执行目标。
@MainActor
enum InstalledArtwork {
    private static let cache: NSCache<NSString, NSImage> = {
        let images = NSCache<NSString, NSImage>()
        images.countLimit = 192
        return images
    }()

    static func enclosingBundle(_ raw: String?) -> String? {
        guard let raw, raw.hasPrefix("/"), !raw.hasPrefix("//"),
              !raw.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains) else { return nil }
        let components = (raw as NSString).pathComponents
        guard !components.contains(".."), !components.contains("."),
              let last = components.firstIndex(where: { $0.hasSuffix(".app") }) else { return nil }
        let path = NSString.path(withComponents: Array(components[...last]))
        let home = FileManager.default.homeDirectoryForCurrentUser
        let shared = home.deletingLastPathComponent().appendingPathComponent("Shared/Epic Games").path
        let roots = ["/Applications/", "/System/Applications/", "/System/Library/CoreServices/",
                     home.appendingPathComponent("Applications").path + "/", shared + "/"]
        let safari = path.hasPrefix("/System/") && path.hasSuffix("/Applications/Safari.app")
        guard safari || roots.contains(where: { path.hasPrefix($0) }) else { return nil }
        let url = URL(fileURLWithPath: path)
        guard url.resolvingSymlinksInPath().path == path else { return nil }
        return path
    }

    static func icon(_ raw: String?, identity: String? = nil) -> NSImage? {
        guard let path = enclosingBundle(raw),
              let attrs = try? FileManager.default.attributesOfItem(atPath: path),
              let inode = attrs[.systemFileNumber] as? NSNumber else { return nil }
        let key = "\(identity ?? "")|\(path)|\(inode)" as NSString
        if let image = cache.object(forKey: key) { return image }
        if let id = identity, !id.hasPrefix("uninstall-app-") {
            let bundleID = id.split(separator: ":", maxSplits: 1).first.map(String.init)
            guard Bundle(path: path)?.bundleIdentifier == bundleID else { return nil }
        }
        let image = NSWorkspace.shared.icon(forFile: path)
        cache.setObject(image, forKey: key)
        return image
    }

    static func runningIcon(pid: UInt32, name: String) -> NSImage? {
        guard let pid = pid_t(exactly: pid), pid > 0,
              let app = NSRunningApplication(processIdentifier: pid), !app.isTerminated,
              app.executableURL?.lastPathComponent == name || app.localizedName == name else { return nil }
        return icon(app.executableURL?.path) ?? app.icon
    }

    static func processIcon(pid: UInt32, name: String) -> NSImage? {
        runningIcon(pid: pid, name: name) ?? DevToolLogoView.loadLogo(key: name.lowercased())
    }

    static func startupApp(_ entry: StartupEntry, apps: [InstalledApp]) -> (name: String, image: NSImage)? {
        guard entry.programExists else { return nil }
        if let path = enclosingBundle(entry.program), let image = icon(path) {
            let name = apps.first { $0.path == path }?.name
                ?? URL(fileURLWithPath: path).deletingPathExtension().lastPathComponent
            return (name, image)
        }
        let matches = apps.filter { !$0.bundleId.isEmpty &&
            (entry.label == $0.bundleId || entry.label.hasPrefix($0.bundleId + "."))
        }
        guard let app = matches.max(by: { $0.bundleId.count < $1.bundleId.count }),
              matches.filter({ $0.bundleId == app.bundleId }).count == 1,
              let image = icon(app.path, identity: app.bundleId) else { return nil }
        return (app.name, image)
    }

    static func software(id: String?, path: String?, tool: String?) -> NSImage? {
        if id == "macos" {
            let panel = "/System/Library/ExtensionKit/Extensions/SoftwareUpdateSettingsExtension.appex"
            if FileManager.default.fileExists(atPath: panel) {
                return NSWorkspace.shared.icon(forFile: panel)
            }
            return icon("/System/Applications/System Settings.app")
        }
        if let image = icon(path, identity: id) { return image }
        guard let tool, !tool.isEmpty else { return nil }
        return DevToolLogoView.loadLogo(key: tool)
    }

    static func planItem(_ item: PlanItem?, operation: OperationKind, dark: Bool) -> NSImage? {
        guard let item else { return nil }
        let m = item.metadata
        switch operation {
        case .update: return software(id: m?.updateId, path: m?.iconPath, tool: m?.tool ?? m?.token)
        case .uninstall: return icon(m?.ownerPath ?? item.path, identity: m?.bundleId)
        case .startupEnable, .startupDisable: return icon(m?.iconPath)
        case .clean, .aiClean, .artifacts: return AiAppIconResolver.icon(for: item, dark: dark)
        default: return nil
        }
    }
}

struct OperationIcon: View {
    let image: NSImage?
    let fallback: String
    let size: CGFloat
    let theme: TalosTheme

    var body: some View {
        Group {
            if let image {
                Image(nsImage: image).resizable().interpolation(.high).scaledToFit()
            } else {
                Image(systemName: fallback)
                    .font(.system(size: TalosTheme.iconDefault))
                    .foregroundStyle(theme.textSecondary)
            }
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

struct MutationProgressBar: View {
    let activity: MutationActivity
    let theme: TalosTheme
    let onCancel: () -> Void

    var body: some View {
        HStack(spacing: OrbitSpace.s12) {
            OperationIcon(image: InstalledArtwork.planItem(activity.currentItem, operation: activity.operation, dark: theme.isDark),
                          fallback: activity.operation.symbol, size: OrbitArtworkSize.tile, theme: theme)
            VStack(alignment: .leading, spacing: OrbitSpace.s4) {
                HStack(spacing: OrbitSpace.s8) {
                    Text(activity.title).font(.callout.weight(.semibold)).foregroundStyle(theme.accent)
                        .fixedSize(horizontal: true, vertical: false)
                    Spacer(minLength: 0)
                    if let p = activity.progress, p.total > 0 {
                        let done = min(p.completed, p.total)
                        ProgressView(value: Double(done), total: Double(p.total))
                            .frame(maxWidth: 96).accessibilityLabel(activity.title)
                        Text("\(done) / \(p.total)").font(.callout.monospacedDigit()).fixedSize()
                    } else {
                        ProgressView().controlSize(.small).accessibilityLabel(activity.title)
                    }
                }
                Text(displayPath(activity.detail))
                    .font(.callout).foregroundStyle(theme.textSecondary).lineLimit(1).truncationMode(.middle)
                    .help(displayPath(activity.detail))
            }
            if activity.operation != .stopProcess {
                Button("停止", action: onCancel).disabled(!activity.canCancel)
            }
        }
        .frame(maxWidth: 420)
        .talosCard(theme, padding: OrbitSpace.s12)
        .padding(.horizontal, OrbitSpace.s12).padding(.vertical, OrbitSpace.s8)
    }
}
