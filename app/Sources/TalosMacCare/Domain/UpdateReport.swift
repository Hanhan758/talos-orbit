import Foundation

enum VersionDisplay {
    static func short(_ version: String) -> String {
        guard version.count > 16 else { return version }
        return version.prefix(9) + "…" + version.suffix(5)
    }

    /// 只省略数字版本相同的前缀。预发布标记、来源异常和有歧义的版本不作推断。
    static func transition(_ from: String, _ to: String) -> String {
        let full = "\(from) → \(to)"
        guard full.count > 20, from != to else { return full }
        let left = from.split(separator: ".", omittingEmptySubsequences: false)
        let right = to.split(separator: ".", omittingEmptySubsequences: false)
        guard (left + right).allSatisfy({ !$0.isEmpty && $0.allSatisfy(\.isNumber) }) else { return full }
        let shared = zip(left, right).prefix { $0 == $1 }.count
        if shared >= 2, shared < right.count, shared < left.count {
            return "\(short(from)) → …\(right.dropFirst(shared).joined(separator: "."))"
        }
        let shown = max(2, shared + 1)
        if left.count > shown, right.count > shown {
            return "\(left.prefix(shown).joined(separator: "."))… → \(right.prefix(shown).joined(separator: "."))…"
        }
        return full
    }
}

/// 检测结果与签名计划共用 updateId。执行权限和安装条件均来自本轮签名计划。
struct UpdateFinding: Decodable, Identifiable {
    let id, name, current, target, provider, status: String
    let note, source, tool: String?
    var iconPath: String? = nil
}

struct UpdateReport {
    enum Section: CaseIterable, Identifiable {
        case automatic, interactive, conditional, manual, review, unknown, optional, library, managed, current
        var id: Self { self }
        var available: Bool { [Self.automatic, .interactive, .conditional, .manual].contains(self) }

        init(status: String, action: Section) {
            switch status {
            case "available": self = action
            case "review": self = .review
            case "current": self = .current
            case "managed": self = .managed
            case "optional": self = .optional
            case "library": self = .library
            default: self = .unknown
            }
        }
    }

    struct Row: Identifiable {
        let finding: UpdateFinding
        let section: Section
        let planItemId: String?
        let formula: String?
        let actionDetail: String?
        let condition: String?
        let needsAuthorization: Bool
        var id: String { finding.id }

        // 列表保留风险与阻断原因，常规校验说明和来源放到逐项详情。
        var summary: String? {
            let note = finding.note.flatMap { $0.isEmpty ? nil : $0 }
            switch section {
            case .automatic: return note
            case .interactive:
                if finding.id == "macos" { return "需授权，不自动重启" }
                if finding.id == "com.apple.Safari" { return "需系统授权" }
                if finding.id == "io.tailscale.ipn.macsys" { return "更新可能中断网络连接" }
                if finding.id.hasPrefix("com.epicgames.UnrealEditor:") { return "在 Epic 启动器中确认" }
                if finding.id == "cli:node" { return "需授权，可能同时替换 npm" }
                if needsAuthorization { return "需管理员授权" }
                return actionDetail ?? note
            case .conditional:
                return condition == "须先退出应用及辅助进程。" ? "请先退出应用及辅助进程" : condition
            case .manual: return actionDetail ?? note
            case .review, .unknown, .optional: return note
            case .library: return note?.components(separatedBy: " · ").first
            case .current: return nil
            case .managed: return note?.contains("工作目录") == true ? note : nil
            }
        }

        var details: [String] {
            var seen = Set<String>()
            return [finding.note, actionDetail, condition, finding.source].compactMap { $0 }
                .filter { !$0.isEmpty && seen.insert($0).inserted }
        }

        func matches(_ query: String) -> Bool {
            // 发布地址可能都在 github.com，搜索 git 时不能顺带勾选其他软件。
            query.isEmpty || [finding.name, finding.provider, finding.tool ?? "", formula ?? ""]
                .contains { $0.localizedCaseInsensitiveContains(query) }
        }

        func matches(_ tool: DevToolEntry) -> Bool {
            guard !finding.target.isEmpty, !finding.current.isEmpty else { return false }
            if let expected = tool.brewFormula {
                guard let formula,
                      expected == formula || (expected == "python@3" && formula.hasPrefix("python@3.")) else { return false }
                // 工具本身不会报告 Homebrew 的配方修订号，例如 2.5.24_1。
                return finding.current.split(separator: "_").first.map(String.init) == tool.version
            }
            guard formula == nil, let binary = finding.tool, !binary.isEmpty else { return false }
            return tool.id == "tool:" + binary && finding.current == tool.version
        }
    }

    let sections: [Section: [Row]]
    let selectable: Set<String>
    let interactive: Set<String>
    var availableCount: Int { Section.allCases.filter { $0.available }.reduce(0) { $0 + count($1) } }
    func count(_ section: Section) -> Int { sections[section]?.count ?? 0 }

    init(_ plan: PlanPayload) {
        let byId = Dictionary(grouping: plan.items) { $0.metadata?.updateId ?? $0.id }
        let findings = plan.findings ?? plan.items.map(Self.legacyFinding)
        var seen = Set<String>()
        var rows: [Row] = []
        for finding in findings where seen.insert(finding.id.lowercased()).inserted {
            let candidates = byId[finding.id] ?? []
            let item = candidates.count == 1 ? candidates.first : nil
            let meta = item?.metadata
            let action: Section
            if item?.protected != false || meta == nil {
                action = .manual
            } else if let kind = meta?.actionKind {
                let valid = ["program", "desktop", "homebrew", "platform", "system-npm"].contains(meta?.executor ?? "")
                if !valid || !["automatic", "interactive"].contains(kind) { action = .manual }
                else if meta?.condition?.isEmpty == false { action = .conditional }
                else { action = kind == "interactive" ? .interactive : .automatic }
            } else {
                let legacy = meta?.token?.isEmpty == false && (meta?.provider == "homebrew-formula" || meta?.provider == "homebrew-cask")
                action = legacy ? .automatic : .manual
            }
            let section = Section(status: finding.status, action: action)
            let formula = meta?.provider == "homebrew-formula" ? meta?.token : nil
            rows.append(Row(finding: finding, section: section,
                            planItemId: [.automatic, .interactive].contains(section) ? item?.id : nil,
                            formula: formula, actionDetail: meta?.actionDetail, condition: meta?.condition,
                            needsAuthorization: item?.requiresAdmin == true))
        }
        sections = Dictionary(grouping: rows, by: \.section)
        selectable = Set(rows.filter { $0.section == .automatic }.compactMap(\.planItemId))
        interactive = Set(rows.filter { $0.section == .interactive }.compactMap(\.planItemId))
    }

    // 旧引擎只有计划和 Homebrew 元数据，不能由标题推测可执行性。
    private static func legacyFinding(_ item: PlanItem) -> UpdateFinding {
        let meta = item.metadata
        return UpdateFinding(id: meta?.updateId ?? item.id, name: meta?.token ?? item.title,
                             current: meta?.currentVersion ?? "", target: meta?.targetVersion ?? "",
                             provider: meta?.provider ?? item.category, status: "available",
                             note: item.reason, source: meta?.source, tool: meta?.tool)
    }

    /// 同名命令可能来自多套工具链。只把与卡片安装来源、当前版本一致的结果标在卡片上。
    func latest(for tool: DevToolEntry) -> String? {
        let matches = Section.allCases.filter { $0.available }.flatMap { sections[$0] ?? [] }.filter { $0.matches(tool) }
        return matches.count == 1 ? matches.first?.finding.target : nil
    }
}
