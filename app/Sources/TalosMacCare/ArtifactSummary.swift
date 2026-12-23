import AppKit
import SwiftUI

/// 依据引擎的构建类型取工具原图，不以项目名猜测软件归属。
struct ArtifactArtwork: View {
    let item: PlanItem
    let identity: ArtifactIdentity
    let theme: TalosTheme

    private var image: NSImage? {
        if let icon = InstalledArtwork.icon(item.path) { return icon }
        switch identity.stack {
        case "Xcode":
            let id = "com.apple.dt.Xcode"
            return InstalledArtwork.icon(NSWorkspace.shared.urlForApplication(withBundleIdentifier: id)?.path, identity: id)
        case "Swift": return DevToolLogoView.loadLogo(key: "swift")
        case "Rust": return DevToolLogoView.loadLogo(key: "rustc")
        case "Node.js": return DevToolLogoView.loadLogo(key: "node")
        case "Python": return DevToolLogoView.loadLogo(key: "python3")
        default: return nil
        }
    }

    var body: some View {
        OperationIcon(image: image, fallback: identity.symbol, size: OrbitArtworkSize.tile, theme: theme)
    }
}

/// 只用于展示与筛选。原始路径、计划 ID 和受保护状态始终来自引擎。
struct ArtifactIdentity {
    let project: String
    let directory: String
    let stack: String
    let symbol: String
    let color: Color

    init(_ item: PlanItem) {
        let parts = item.path?.split(separator: "/").map(String.init) ?? []
        var index = max(0, parts.count - 2)
        let wrappers: Set<String> = ["app","apps","desktop","src-tauri","frontend","backend","engine",
                                     "native","src","packages","client","server","build","work","web"]
        while index > 0 && wrappers.contains(parts[index].lowercased())
            && !["~","documents","projects","workspace","developer","code","sites"].contains(parts[index - 1].lowercased()) {
            index -= 1
        }
        if parts.count >= 2 {
            project = parts[index]
            directory = parts.dropFirst(index + 1).joined(separator: "/")
        } else {
            project = item.title
            directory = item.category
        }
        switch item.category.split(separator: " ").first {
        case "Rust": (stack,symbol,color) = ("Rust","gearshape",.orange)
        case "Node", "Next.js": (stack,symbol,color) = ("Node.js","shippingbox",.green)
        case "Python", "pytest", "mypy", "Ruff": (stack,symbol,color) = ("Python","chevron.left.forwardslash.chevron.right",.blue)
        case "Swift": (stack,symbol,color) = ("Swift","swift",.pink)
        case "Xcode": (stack,symbol,color) = ("Xcode","hammer",.purple)
        case "Gradle": (stack,symbol,color) = ("Gradle","square.stack.3d.up",.teal)
        default: (stack,symbol,color) = ("其他","folder",.gray)
        }
    }
}

struct ArtifactTotals {
    let parts: [CapacityPart]
    let total: UInt64
    let locked: UInt64
    let eligible: UInt64
    init(plan: PlanPayload, identities: [String: ArtifactIdentity]) {
        let grouped = Dictionary(grouping: plan.items) { identities[$0.id]?.stack ?? "其他" }
        parts = grouped.map { key, rows in
            CapacityPart(id: key, name: key, bytes: rows.reduce(0) { $0 + $1.bytes },
                         color: rows.first.flatMap { identities[$0.id]?.color } ?? .gray)
        }.sorted { $0.bytes == $1.bytes ? $0.id < $1.id : $0.bytes > $1.bytes }
        locked = plan.items.filter(\.protected).reduce(0) { $0 + $1.bytes }
        eligible = plan.items.filter { !$0.protected }.reduce(0) { $0 + $1.bytes }
        total = locked + eligible
    }
}

struct ArtifactSummary: View {
    let totals: ArtifactTotals
    let theme: TalosTheme
    @Binding var selection: String?
    let activeScope: String?
    let chooseScope: (Bool) -> Void
    @State private var hover: String?

    var body: some View {
        HStack(spacing: OrbitSpace.s12) {
            chart
                .talosCard(theme, padding: OrbitSpace.s12)
            VStack(spacing: OrbitSpace.s12) {
                shortcut(false, totals.eligible)
                shortcut(true, totals.locked)
            }
            .frame(minWidth: 172, idealWidth: 188, maxWidth: 208)
        }
    }

    private var chart: some View {
        HStack(spacing: OrbitSpace.s12) {
            CapacityRing(parts: totals.parts, value: formatBytes(totals.total), caption: "合计", theme: theme,
                         focus: $hover, selection: selection, pointSize: 16, pick: toggle)
                .frame(width: 136, height: 112)
            LazyVGrid(columns: [GridItem(.flexible(), spacing: OrbitSpace.s12), GridItem(.flexible())], spacing: OrbitSpace.s4) {
                ForEach(totals.parts) { part in
                    let active = selection == part.id
                    Button { toggle(part.id) } label: {
                        HStack(spacing: OrbitSpace.s4) {
                            Circle().fill(part.color.gradient).frame(width: 8, height: 8)
                            Text(part.name).font(.system(size: 13, weight: .medium))
                            Spacer(minLength: 0)
                            Text(formatBytes(part.bytes)).font(.callout).monospacedDigit()
                                .foregroundStyle(active ? theme.selectionInk : theme.textSecondary)
                        }.lineLimit(1).minimumScaleFactor(0.9).padding(.horizontal, OrbitSpace.s8).frame(height: TalosTheme.controlSm)
                            .foregroundStyle(active ? theme.selectionInk : theme.textPrimary)
                            .background(active ? theme.selectionFill : hover == part.id ? theme.selectionWash : .clear,
                                        in: RoundedRectangle(cornerRadius: TalosTheme.radiusControl)).contentShape(Rectangle())
                    }.buttonStyle(.plain)
                        .onHover { over in
                            if over { hover = part.id } else if hover == part.id { hover = nil }
                        }
                        .accessibilityAddTraits(selection == part.id ? .isSelected : [])
                        .help("\(part.name) · \(formatBytes(part.bytes)) · " + (selection == part.id ? "取消筛选" : "只看此类"))
                }
            }
            .frame(minWidth: 252, maxWidth: .infinity)
        }
        .frame(maxWidth: .infinity)
    }

    private func toggle(_ key: String) {
        selection = selection == key ? nil : key
    }

    private func shortcut(_ locked: Bool,_ bytes: UInt64) -> some View {
        let title = locked ? "受保护" : "可清理"
        let active = activeScope == title
        return Button { chooseScope(locked) } label: {
            HStack(spacing: OrbitSpace.s4) {
                Image(systemName: locked ? "lock.fill" : "checkmark.circle.fill")
                Text(title).font(.callout)
                Spacer(minLength: 0)
                Text(formatBytes(bytes)).font(.system(size: 16, weight: .semibold, design: .rounded))
                    .monospacedDigit().minimumScaleFactor(0.84)
            }.lineLimit(1).frame(height: TalosTheme.controlMd)
                .foregroundStyle(active ? theme.selectionInk : theme.textPrimary)
                .padding(OrbitSpace.s12)
                .background(active ? theme.selectionFill : .clear)
                .talosCard(theme, padding: 0, border: active ? theme.selectionFill : theme.borderSubtle)
                .contentShape(Rectangle())
        }.buttonStyle(.plain)
            .accessibilityAddTraits(activeScope == title ? .isSelected : [])
            .help(activeScope == title ? "取消筛选" : "仅显示" + title + "项目")
    }
}

struct ArtifactTable: View {
    let items: [PlanItem]
    let identities: [String: ArtifactIdentity]
    @Binding var inspectedID: String?
    @Binding var selection: Set<String>
    let readOnly: Bool
    let theme: TalosTheme
    let inspect: (String) -> Void

    var body: some View {
        VStack(spacing: OrbitSpace.s4) {
            HStack(spacing: OrbitSpace.s8) {
                Color.clear.frame(width: 24, height: 1)
                Text("项目").frame(maxWidth: .infinity, alignment: .leading)
                Text("目录").frame(maxWidth: .infinity, alignment: .leading)
                Text("大小").frame(width: 100, alignment: .trailing)
                Color.clear.frame(width: 24, height: 1)
            }
            .font(.caption).foregroundStyle(theme.textSecondary)
            .padding(.horizontal, OrbitSpace.s8)
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(spacing: OrbitSpace.s4) {
                        ForEach(items) { item in
                            row(item).id(item.id)
                        }
                    }
                }
                .onMoveCommand { direction in
                    guard !items.isEmpty, direction == .up || direction == .down else { return }
                    let current = items.firstIndex { $0.id == inspectedID } ?? -1
                    let next = min(items.count - 1, max(0, current + (direction == .up ? -1 : 1)))
                    inspectedID = items[next].id
                    proxy.scrollTo(items[next].id)
                }
            }
        }
        .onChange(of: items.map(\.id), initial: true) { _, ids in
            if !ids.contains(where: { $0 == inspectedID }) { inspectedID = nil }
        }
    }

    private func row(_ item: PlanItem) -> some View {
        let entry = identities[item.id]
        let impact = CleanupImpact(item)
        let active = inspectedID == item.id
        return HStack(spacing: OrbitSpace.s8) {
            if item.protected {
                Image(systemName: "lock.fill").foregroundStyle(.secondary)
                    .frame(width: 24).accessibilityLabel("受保护").help(item.reason ?? "受保护")
            } else {
                Toggle("选择 " + (entry?.project ?? item.title), isOn: Binding(
                    get: { selection.contains(item.id) },
                    set: { checked in
                        guard !readOnly, !item.protected else { return }
                        if checked { selection.insert(item.id) } else { selection.remove(item.id) }
                    }
                )).labelsHidden().toggleStyle(.orbitCheck).disabled(readOnly).help(impact.note)
            }
            Button { inspectedID = item.id } label: {
                HStack(spacing: OrbitSpace.s8) {
                    HStack(spacing: OrbitSpace.s8) {
                        if let entry { ArtifactArtwork(item: item, identity: entry, theme: theme) }
                        Text(entry?.project ?? item.title).fontWeight(.medium)
                    }.frame(maxWidth: .infinity, alignment: .leading)
                    Text(entry?.directory ?? item.title).font(.callout).foregroundStyle(theme.textSecondary)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    HStack(spacing: OrbitSpace.s4) {
                        if !item.protected {
                            Image(systemName: impact.needsNetwork ? "arrow.down.circle" : "arrow.triangle.2.circlepath")
                                .font(.caption).foregroundStyle(impact.needsNetwork ? theme.attention : theme.textSecondary)
                                .help(impact.note).accessibilityLabel(impact.rawValue)
                        }
                        Text(formatBytes(item.bytes)).monospacedDigit().minimumScaleFactor(0.84)
                    }.frame(width: 100, alignment: .trailing)
                }
                .lineLimit(1).truncationMode(.middle).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityAddTraits(active ? .isSelected : [])
            .help([entry?.stack, displayPath(item.path ?? item.title), impact.note].compactMap { $0 }.joined(separator: "\n"))
            Button { inspect(item.id) } label: {
                Image(systemName: "info.circle").frame(width: 24, height: 28)
            }.buttonStyle(.borderless).help("查看原因和路径").accessibilityLabel("查看项目详情")
        }
        .padding(.horizontal, OrbitSpace.s8).padding(.vertical, OrbitSpace.s4)
        .background(active ? theme.selectionWash : .clear, in: RoundedRectangle(cornerRadius: TalosTheme.radiusControl))
        .overlay {
            if active {
                RoundedRectangle(cornerRadius: TalosTheme.radiusControl)
                    .strokeBorder(theme.selectionFill, lineWidth: 1).allowsHitTesting(false)
            }
        }
    }
}
