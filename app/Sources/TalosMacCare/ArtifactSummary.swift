import SwiftUI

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
        HStack(spacing: 18) {
            CapacityRing(parts: totals.parts, value: formatBytes(totals.total), caption: "合计", theme: theme,
                         focus: $hover, selection: selection, pointSize: 16, pick: toggle)
                .frame(width: 152, height: 125)
            LazyVGrid(columns: [GridItem(.flexible(),spacing: 12), GridItem(.flexible())],spacing: 3) {
                ForEach(totals.parts) { part in
                    Button { toggle(part.id) } label: {
                        HStack(spacing: 6) {
                            Circle().fill(part.color.gradient).frame(width: 9, height: 9)
                            Text(part.name).font(.system(size: 13, weight: .medium))
                            Spacer(minLength: 0)
                            Text(formatBytes(part.bytes)).font(.callout).monospacedDigit().foregroundStyle(theme.textSecondary)
                        }.lineLimit(1).minimumScaleFactor(0.8).padding(.horizontal,7).frame(height: 29)
                            .background(part.color.opacity(selection == part.id ? 0.16 : hover == part.id ? 0.08 : 0),
                                        in: RoundedRectangle(cornerRadius: 8)).contentShape(Rectangle())
                    }.buttonStyle(.plain)
                        .onHover { over in
                            if over { hover = part.id } else if hover == part.id { hover = nil }
                        }
                        .accessibilityAddTraits(selection == part.id ? .isSelected : [])
                        .help(selection == part.id ? "取消类型筛选" : "仅显示 " + part.name)
                }
            }
            .frame(minWidth: 258, maxWidth: .infinity)
            Divider().frame(height: 82)
            VStack(spacing: 5) {
                shortcut(false, totals.eligible)
                shortcut(true, totals.locked)
            }.frame(minWidth: 167,idealWidth: 190,maxWidth: 214)
        }
        .frame(maxWidth: .infinity)
        .padding(.horizontal, 15).padding(.vertical, 4)
        .talosCard(theme,padding: 0)
    }

    private func toggle(_ key: String) {
        selection = selection == key ? nil : key
    }

    private func shortcut(_ locked: Bool,_ bytes: UInt64) -> some View {
        let tint = locked ? theme.textSecondary : theme.success
        let title = locked ? "受保护" : "可清理"
        return Button { chooseScope(locked) } label: {
            HStack(spacing: 6) {
                Image(systemName: locked ? "lock.fill" : "checkmark.circle.fill")
                Text(title).font(.callout)
                Spacer(minLength: 0)
                Text(formatBytes(bytes)).font(.system(size: 16, weight: .semibold, design: .rounded))
                    .monospacedDigit().minimumScaleFactor(0.72)
            }.foregroundStyle(tint).lineLimit(1).padding(.horizontal,9).frame(height: 35)
                .background(tint.opacity(activeScope == title ? 0.14 : 0), in: RoundedRectangle(cornerRadius: 10))
                .contentShape(Rectangle())
        }.buttonStyle(.plain).help("按“" + title + "”筛选全部项目")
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
        Table(items, selection: $inspectedID) {
            TableColumn("") { item in
                if item.protected {
                    Image(systemName: "lock.fill").foregroundStyle(.secondary)
                        .accessibilityLabel("受保护").help(item.reason ?? "受保护")
                } else {
                    Toggle("选择 " + (identities[item.id]?.project ?? item.title), isOn: Binding(
                        get: { selection.contains(item.id) },
                        set: { checked in
                            guard !readOnly, !item.protected else { return }
                            if checked { selection.insert(item.id) } else { selection.remove(item.id) }
                        }
                    )).labelsHidden().toggleStyle(.checkbox).disabled(readOnly)
                        .help(CleanupImpact(item).note)
                }
            }.width(22)
            TableColumn("项目") { item in
                if let entry = identities[item.id] {
                    HStack(spacing: 10) {
                        OrbitRowBadge(icon: entry.symbol, color: entry.color)
                        Text(entry.project).lineLimit(1).truncationMode(.middle)
                    }.fontWeight(.medium).frame(minHeight: 39)
                        .help(entry.stack + " · " + displayPath(item.path ?? item.title))
                }
            }.width(min: 108, ideal: 248)
            TableColumn("目录") { item in
                Text(identities[item.id]?.directory ?? item.title)
                    .lineLimit(1).truncationMode(.middle).font(.callout).foregroundStyle(.secondary)
                    .help(displayPath(item.path ?? item.title))
            }.width(min: 95, ideal: 204)
            TableColumn("大小") { item in
                HStack(spacing: 6) {
                    let impact = CleanupImpact(item)
                    if !item.protected {
                        Image(systemName: impact.needsNetwork ? "arrow.down.circle" : "arrow.triangle.2.circlepath")
                            .font(.caption).foregroundStyle(impact.needsNetwork ? theme.attention : .secondary)
                            .help(impact.note).accessibilityLabel(impact.rawValue)
                    }
                    Text(formatBytes(item.bytes)).lineLimit(1).monospacedDigit().minimumScaleFactor(0.84)
                }.frame(maxWidth: .infinity, alignment: .trailing)
            }.width(100)
            TableColumn("") { item in
                Button { inspect(item.id) } label: {
                    Image(systemName: "info.circle").font(.system(size: 14))
                }.buttonStyle(.borderless).help("查看原因和路径").accessibilityLabel("查看项目详情")
            }.width(24)
        }
        .tableStyle(.inset(alternatesRowBackgrounds: false))
        .onChange(of: items.map(\.id), initial: true) { _, ids in
            if !ids.contains(where: { $0 == inspectedID }) { inspectedID = nil }
        }
    }
}
