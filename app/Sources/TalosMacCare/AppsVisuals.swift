import SwiftUI

/// 每个对象只归入一个状态，避免把运行中的受保护应用计两次。
enum AppInventoryStatus: String, Identifiable {
    case available = "可选"
    case running = "运行中"
    case locked = "受保护"
    case enabled = "已启用"
    case disabled = "已停用"
    case missing = "程序缺失"
    case manageable = "可管理"

    var id: Self { self }

    var icon: String {
        switch self {
        case .available: "app"
        case .running: "play.fill"
        case .locked: "lock.fill"
        case .enabled: "power"
        case .disabled: "pause.fill"
        case .missing: "exclamationmark.triangle.fill"
        case .manageable: "network"
        }
    }

    var tint: Color {
        switch self {
        case .running, .enabled: .teal
        case .available, .manageable: .blue
        case .locked: .purple
        case .disabled: .secondary
        case .missing: .orange
        }
    }

    static func app(_ app: InstalledApp) -> Self {
        app.running ? .running : app.protected ? .locked : .available
    }

    static func startup(_ entry: StartupEntry) -> Self {
        entry.programExists ? (entry.enabled ? .enabled : .disabled) : .missing
    }
}

struct AppStatusPicker: View {
    let unit: String
    let statuses: [AppInventoryStatus]
    let options: [AppInventoryStatus]
    @Binding var selection: AppInventoryStatus?

    private var totals: [AppInventoryStatus: Int] {
        Dictionary(grouping: statuses, by: { $0 }).mapValues(\.count)
    }

    var body: some View {
        let counts = totals
        let total = statuses.count
        HStack(spacing: 5) {
            if let s = selection {
                Image(systemName: s.icon).foregroundStyle(s.tint).accessibilityHidden(true)
            } else {
                OrbitMiniRing(segments: options.map { ($0.tint, UInt64(counts[$0] ?? 0)) }, size: 20)
            }
            Menu {
                Picker("按状态筛选", selection: $selection) {
                    Text("全部 · \(total)").tag(nil as AppInventoryStatus?)
                    ForEach(options) { value in
                        Label("\(value.rawValue) · \(counts[value, default: 0])", systemImage: value.icon)
                            .tag(Optional(value))
                    }
                }
            } label: {
                if let s = selection {
                    Text("\(s.rawValue) \(counts[s, default: 0])")
                } else { Text("\(total) \(unit)") }
            }
            .menuStyle(.borderlessButton)
            .fixedSize()
        }
        .monospacedDigit()
        .accessibilityLabel("按状态筛选")
        .accessibilityValue(selection?.rawValue ?? "全部")
        .help(options.map { $0.rawValue + " " + String(counts[$0, default: 0]) }.joined(separator: " · "))
    }
}

/// 一次停止请求会影响整个进程。筛选时保留其余监听地址，始终按所有监听项判定权限。
struct PortProcess: Identifiable {
    let id: UInt32
    let first: DevPortEntry
    let listeners: [DevPortEntry]
    let manageable: Bool

    var status: AppInventoryStatus { manageable ? .manageable : .locked }

    var endpoints: [String] { listeners.map(\.endpointTitle) }

    var isOrphan: Bool { listeners.contains(where: \.isOrphan) }

    var childCount: Int { listeners.map(\.childCount).max() ?? 0 }

    var hostSummary: String? {
        if let label = listeners.compactMap(\.hostLabel).first(where: { !$0.isEmpty }) {
            return label
        }
        return isOrphan ? "脱离宿主的孤儿节点" : nil
    }

    var chainSummary: String? {
        guard !first.parentChain.isEmpty else { return nil }
        var names: [String] = []
        for hop in first.parentChain.reversed() where !hop.name.isEmpty {
            if names.last?.caseInsensitiveCompare(hop.name) != .orderedSame {
                names.append(hop.name)
            }
        }
        if names.count > 2 {
            names = Array(names.suffix(2))
        }
        if names.last?.caseInsensitiveCompare(first.processName) != .orderedSame {
            names.append(first.processName)
        }
        return names.count >= 2 ? names.joined(separator: " → ") : names.first
    }

    var attributionSummary: String? {
        switch (hostSummary, chainSummary) {
        case (let host?, let chain?):
            if isOrphan {
                return "\(host) · \(chain)"
            }
            return "\(host) · \(chain)"
        case (let host?, nil):
            return host
        case (nil, let chain?):
            return chain
        case (nil, nil):
            return nil
        }
    }

    static func groups(_ items: [DevPortEntry]) -> [Self] {
        Dictionary(grouping: items, by: \.pid).compactMap { pid, entries -> Self? in
            let ordered = entries.sorted { ($0.port, $0.address, $0.family ?? "") < ($1.port, $1.address, $1.family ?? "") }
            guard let first = ordered.first else { return nil }
            let permitted = pid > 1 && pid <= UInt32(Int32.max) && first.stopToken?.isEmpty == false
                && entries.allSatisfy {
                    $0.manageable && $0.processName == first.processName && $0.stopToken == first.stopToken
                }
            return Self(id: pid, first: first, listeners: ordered, manageable: permitted)
        }.sorted { ($0.first.port,$0.id) < ($1.first.port,$1.id) }
    }

    func matches(_ query: String) -> Bool {
        if query.isEmpty || String(id).contains(query) { return true }
        if isOrphan && ("孤儿节点".localizedCaseInsensitiveContains(query)
            || "脱离宿主".localizedCaseInsensitiveContains(query)
            || "orphan".localizedCaseInsensitiveContains(query)) {
            return true
        }
        if let host = hostSummary, host.localizedCaseInsensitiveContains(query) {
            return true
        }
        return listeners.contains { entry in
            entry.processName.localizedCaseInsensitiveContains(query)
                || entry.category.localizedCaseInsensitiveContains(query)
                || "\(entry.address):\(entry.port)".localizedCaseInsensitiveContains(query)
                || (entry.hostLabel?.localizedCaseInsensitiveContains(query) == true)
                || entry.parentChain.contains {
                    $0.name.localizedCaseInsensitiveContains(query) || String($0.pid).contains(query)
                }
        }
    }
}

extension DevPortEntry {
    var addressTitle: String {
        guard address == "*", let family, !family.isEmpty else { return address }
        return family + " · *"
    }
    var endpointTitle: String {
        let endpoint = "\(address):\(port)"
        if let family, !family.isEmpty { return "\(family) \(endpoint)" }
        return endpoint
    }
}
