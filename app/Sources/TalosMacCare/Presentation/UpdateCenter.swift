import SwiftUI

private extension UpdateReport.Section {
    var title: String {
        switch self {
        case .automatic: "可一键更新"
        case .interactive: "需单独确认"
        case .conditional: "等待退出或授权"
        case .managed: "宿主或本地管理"
        case .manual: "当前无法自动更新"
        case .review: "待核对"
        case .unknown: "未能验证"
        case .optional: "可选版本"
        case .library: "依赖库"
        case .current: "已是最新"
        }
    }

    var symbol: String {
        switch self {
        case .automatic: "arrow.down.circle"
        case .interactive: "person.badge.key"
        case .conditional: "lock.circle"
        case .managed: "link"
        case .manual: "arrow.up.forward.app"
        case .review: "exclamationmark.triangle"
        case .unknown: "questionmark.circle"
        case .optional: "arrow.triangle.branch"
        case .library: "books.vertical"
        case .current: "checkmark.circle"
        }
    }
}

struct UpdateCenter: View {
    let report: UpdateReport
    let warnings: [String]
    let search: String
    @Binding var selection: Set<String>
    let readOnly: Bool
    let theme: TalosTheme
    let confirm: () -> Void
    let individual: (String) -> Void

    @State private var expanded: Set<UpdateReport.Section> = [.automatic, .interactive, .conditional, .manual]
    @State private var detailID: String?
    @State private var extra: UpdateReport.Section?
    private var query: String { search.trimmingCharacters(in: .whitespacesAndNewlines) }
    private let caption = Font.system(size: TalosTheme.typeBodySm)

    var body: some View {
        let filtered = report.sections.mapValues { rows in rows.filter { $0.matches(query) } }
        let visibleIds = Set(filtered[.automatic, default: []].compactMap(\.planItemId))
        GeometryReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: OrbitSpace.s16) {
                    if !warnings.isEmpty {
                        ForEach(warnings, id: \.self) { warning in
                            Label(displayPath(warning), systemImage: "exclamationmark.triangle")
                                .font(caption).foregroundStyle(theme.attention)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    if report.sections.isEmpty {
                        Text("未取得版本信息，请重新检查。").foregroundStyle(theme.textSecondary)
                    } else if filtered.values.allSatisfy(\.isEmpty) {
                        Text("没有匹配的软件或来源。").foregroundStyle(theme.textSecondary)
                    }
                    let width = max(0, proxy.size.width - 2 * OrbitSpace.s24)
                    let interactive = filtered[.interactive, default: []]
                    let conditional = filtered[.conditional, default: []]
                    let paired = OrbitUpdateLayout.pairsSecondary(width: width, individual: interactive.count, blocked: conditional.count)
                    if let rows = filtered[.automatic], !rows.isEmpty {
                        if rows.count == 1, let first = rows.first, let id = first.planItemId {
                            featured(first, id: id, selected: visibleIds, compact: width < 564)
                        } else {
                            group(.automatic, rows: rows, width: width)
                        }
                    }
                    if paired {
                        HStack(alignment: .top, spacing: OrbitSpace.s16) {
                            secondary(.interactive, rows: interactive)
                            secondary(.conditional, rows: conditional)
                        }
                    }
                    ForEach(UpdateReport.Section.allCases) { section in
                        if section != .automatic && (!paired || (section != .interactive && section != .conditional)),
                           section.available || !query.isEmpty, let rows = filtered[section], !rows.isEmpty {
                            group(section, rows: rows, width: width)
                        }
                    }
                    if query.isEmpty { otherSections(width: width) }
                }
                .padding(.horizontal, OrbitSpace.s24).padding(.top, OrbitSpace.s4).padding(.bottom, OrbitSpace.s24)
            }
        }
        .onChange(of: visibleIds, initial: true) { _, shown in selection.formIntersection(shown) }
        if visibleIds.count > 1 {
            actions(visibleIds)
                .frame(maxWidth: .infinity, alignment: .trailing)
                .padding(.horizontal, OrbitSpace.s24).padding(.vertical, OrbitSpace.s8)
        }
    }

    private func featured(_ row: UpdateReport.Row, id: String, selected ids: Set<String>, compact: Bool) -> some View {
        let layout = compact ? AnyLayout(VStackLayout(alignment: .leading, spacing: OrbitSpace.s12))
                             : AnyLayout(HStackLayout(spacing: OrbitSpace.s16))
        return layout {
            HStack(spacing: OrbitSpace.s12) {
                artwork(row, size: OrbitArtworkSize.gallery)
                VStack(alignment: .leading, spacing: OrbitSpace.s4) {
                    Text(row.finding.name).font(.system(size: TalosTheme.typeTitleLg, weight: .semibold))
                        .lineLimit(2).truncationMode(.middle)
                    versionText(row)
                    if let note = row.summary, !note.isEmpty {
                        Text(displayPath(note)).font(.callout).foregroundStyle(theme.textSecondary)
                    }
                }
                .frame(minWidth: 126, maxWidth: .infinity, alignment: .leading)
                details(row)
                checkbox(row, id: id)
            }
            actions(ids)
        }
        .padding(OrbitSpace.s4)
        .orbitTile(theme, selected: selection.contains(id))
        .accessibilityElement(children: .contain).accessibilityLabel("可一键更新")
    }

    private func secondary(_ section: UpdateReport.Section, rows: [UpdateReport.Row]) -> some View {
        let common = section == .conditional && rows.allSatisfy { $0.summary == "请先退出应用及辅助进程" }
        return VStack(alignment: .leading, spacing: 0) {
            heading(section, title: common ? "需先退出应用及辅助进程" : section.title, count: rows.count)
                .padding(.bottom, OrbitSpace.s8)
            if expanded.contains(section) || !query.isEmpty {
                ForEach(rows) { row in
                    if row.id != rows.first?.id { Divider() }
                    HStack(spacing: OrbitSpace.s8) {
                        artwork(row, size: OrbitArtworkSize.tile)
                        VStack(alignment: .leading, spacing: 3) {
                            Text(row.finding.name).fontWeight(.semibold).lineLimit(2).truncationMode(.middle)
                            versionText(row)
                            if !common, let note = row.summary, !note.isEmpty {
                                Text(displayPath(note)).font(.system(size: TalosTheme.typeLabelSm))
                                    .foregroundStyle(section == .conditional ? theme.attention : theme.textSecondary)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        details(row)
                        if let id = row.planItemId, section == .interactive {
                            Button("核对") { individual(id) }.disabled(readOnly)
                                .fixedSize().accessibilityLabel("单独核对 \(row.finding.name)")
                        }
                    }
                    .frame(minHeight: 68)
                    .padding(.vertical, 2)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .talosCard(theme, padding: OrbitSpace.s12)
    }

    private func versionText(_ row: UpdateReport.Row) -> some View {
        Text(compactVersion(row)).font(caption.monospacedDigit()).foregroundStyle(theme.textSecondary)
            .lineLimit(2).fixedSize(horizontal: false, vertical: true)
            .help(versionLabel(row)).accessibilityLabel(versionLabel(row))
    }

    private func artwork(_ row: UpdateReport.Row, size: CGFloat) -> some View {
        let f = row.finding
        let image = InstalledArtwork.software(id: f.id, path: f.iconPath,
                                               tool: f.tool?.isEmpty == false ? f.tool : row.formula)
        return OperationIcon(image: image, fallback: row.section.symbol, size: size, theme: theme)
    }

    private func checkbox(_ row: UpdateReport.Row, id: String) -> some View {
        Toggle("选择 \(row.finding.name)", isOn: Binding(
            get: { selection.contains(id) },
            set: { if $0 { selection.insert(id) } else { selection.remove(id) } }
        ))
        .toggleStyle(.orbitCheck).labelsHidden().disabled(readOnly)
    }

    @ViewBuilder
    private func otherSections(width: CGFloat) -> some View {
        let other = UpdateReport.Section.allCases.filter { !$0.available && report.count($0) > 0 }
        if !other.isEmpty {
            let count = OrbitUpdateLayout.statusColumns(width: width, groups: other.count)
            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: OrbitSpace.s8), count: count),
                      alignment: .leading, spacing: OrbitSpace.s8) {
                ForEach(other) { section in
                    let selected = section == extra
                    Button { extra = selected ? nil : section } label: {
                        HStack(spacing: OrbitSpace.s8) {
                            Label(section.title, systemImage: section.symbol)
                            Spacer(minLength: 0)
                            Text(String(report.count(section))).monospacedDigit()
                        }
                        .font(caption).lineLimit(1)
                        .foregroundStyle(selected ? theme.selectionInk : theme.textSecondary)
                        .padding(.horizontal, OrbitSpace.s12).frame(height: TalosTheme.controlSm)
                        .background(selected ? theme.selectionFill : theme.well, in: Capsule())
                        .contentShape(Capsule())
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(selected ? .isSelected : [])
                    .help(section == .managed ? "宿主或本地工程管理" : section.title)
                }
            }
            if let extra, let rows = report.sections[extra] {
                LazyVGrid(columns: OrbitTileLayout.grid(width: width, items: rows.count),
                          alignment: .leading, spacing: OrbitSpace.s12) {
                    ForEach(rows) { row in tile(row, hideExit: false, compact: false) }
                }
            }
        }
    }

    private func heading(_ section: UpdateReport.Section, title: String, count: Int) -> some View {
        let open = !query.isEmpty || expanded.contains(section)
        return Button {
            if open { expanded.remove(section) } else { expanded.insert(section) }
        } label: {
            HStack(spacing: OrbitSpace.s8) {
                Label(title, systemImage: section.symbol).fontWeight(.semibold)
                Text(String(count)).font(caption.monospacedDigit().weight(.medium))
                    .padding(.horizontal, OrbitSpace.s8).padding(.vertical, 2)
                    .background(theme.sunken, in: Capsule())
                if query.isEmpty {
                    Image(systemName: open ? "chevron.down" : "chevron.right")
                        .font(.caption.weight(.semibold)).foregroundStyle(theme.textSecondary)
                }
            }
            .foregroundStyle(section.available ? theme.accent : theme.textPrimary)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain).allowsHitTesting(query.isEmpty)
        .accessibilityValue(open ? "展开" : "折叠")
    }

    private func group(_ section: UpdateReport.Section, rows: [UpdateReport.Row], width: CGFloat) -> some View {
        let open = !query.isEmpty || expanded.contains(section)
        let commonExit = section == .conditional && rows.allSatisfy { $0.summary == "请先退出应用及辅助进程" }
        let title = commonExit ? "需先退出应用及辅助进程" : section.title
        let columns = OrbitTileLayout.grid(width: width, items: max(4, rows.count))
        let narrow = (width + OrbitSpace.s12) / CGFloat(columns.count) - OrbitSpace.s12 < 264
        return VStack(alignment: .leading, spacing: OrbitSpace.s8) {
            heading(section, title: title, count: rows.count)
            if open {
                LazyVGrid(columns: columns, alignment: .leading, spacing: OrbitSpace.s12) {
                    ForEach(rows) { row in
                        tile(row, hideExit: commonExit, compact: narrow && section == .interactive)
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func tile(_ row: UpdateReport.Row, hideExit: Bool, compact: Bool) -> some View {
        let finding = row.finding
        let fullVersions = versionLabel(row)
        let versions = compactVersion(row)
        let active = row.planItemId.map(selection.contains) ?? false
        return VStack(alignment: .leading, spacing: OrbitSpace.s4) {
            HStack(spacing: OrbitSpace.s8) {
                artwork(row, size: OrbitArtworkSize.tile)
                Text(finding.name).fontWeight(.semibold).lineLimit(2).truncationMode(.middle)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if !compact { details(row) }
                if let id = row.planItemId, row.section == .interactive {
                    Button("核对") { individual(id) }.disabled(readOnly)
                        .fixedSize().accessibilityLabel("单独核对 \(finding.name)")
                } else if let id = row.planItemId {
                    checkbox(row, id: id)
                }
            }
            if !versions.isEmpty {
                ViewThatFits(in: .horizontal) {
                    Text(versions).fixedSize()
                    if row.section.available && !finding.current.isEmpty && !finding.target.isEmpty {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(finding.current)
                            Text("→ " + finding.target)
                        }
                        .fixedSize(horizontal: false, vertical: true)
                    } else {
                        Text(versions).lineLimit(2).truncationMode(.middle)
                    }
                }
                .font(caption.monospacedDigit()).foregroundStyle(theme.textSecondary)
                .accessibilityElement(children: .ignore).accessibilityLabel(fullVersions)
            }
            if compact || (!hideExit && row.summary?.isEmpty == false) {
                HStack(spacing: OrbitSpace.s4) {
                    if let summary = row.summary, !summary.isEmpty {
                        Text(displayPath(summary)).font(caption)
                            .foregroundStyle([.conditional,.manual,.unknown,.review].contains(row.section)
                                             ? theme.attention : theme.textSecondary)
                            .lineLimit(row.section.available ? nil : 2)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    if compact { Spacer(minLength: 0); details(row) }
                }
            }
        }
        .orbitTile(theme, selected: active)
        .help(([finding.name, fullVersions, providerLabel(finding)] + row.details).filter { !$0.isEmpty }
            .map { displayPath($0) }.joined(separator: "\n"))
    }

    private func details(_ row: UpdateReport.Row) -> some View {
        let finding = row.finding
        let provider = providerLabel(finding)
        return Button {
            detailID = row.id
        } label: {
            Image(systemName: "info.circle").font(.system(size: TalosTheme.iconCompact))
                .foregroundStyle(theme.textSecondary).frame(width: 24, height: 28).contentShape(Rectangle())
        }
        .buttonStyle(.borderless)
        .accessibilityLabel("查看 \(finding.name) 的更新详情")
        .help("查看版本、来源和说明")
        .popover(isPresented: Binding(
            get: { detailID == row.id },
            set: { if !$0 && detailID == row.id { detailID = nil } }
        )) {
            VStack(alignment: .leading, spacing: OrbitSpace.s8) {
                Text(finding.name).font(.headline)
                Text(versionLabel(row)).monospacedDigit()
                if !provider.isEmpty { Text(provider).foregroundStyle(.secondary) }
                ForEach(row.details, id: \.self) { text in
                    Text(displayPath(text)).font(.callout).fixedSize(horizontal: false, vertical: true)
                }
            }
            .textSelection(.enabled)
            .padding(OrbitSpace.s16).frame(width: 340, alignment: .leading)
        }
    }

    private func providerLabel(_ finding: UpdateFinding) -> String {
        if finding.name == finding.provider || finding.name.hasSuffix(" " + finding.provider) || finding.provider == "官方发布" { return "" }
        switch finding.provider {
        case "homebrew-formula": return "Homebrew"
        case "homebrew-cask": return "Homebrew Cask"
        default: return finding.provider
        }
    }

    private func compactVersion(_ row: UpdateReport.Row) -> String {
        let f = row.finding
        if row.section == .current || f.target.isEmpty || f.current == f.target { return VersionDisplay.short(f.current) }
        if !f.current.isEmpty && row.section.available { return VersionDisplay.transition(f.current, f.target) }
        return versionLabel(row)
    }

    private func versionLabel(_ row: UpdateReport.Row) -> String {
        let finding = row.finding
        if row.section == .current || finding.target.isEmpty || finding.current == finding.target { return finding.current }
        if finding.current.isEmpty { return "来源 " + finding.target }
        if row.section == .review || row.section == .unknown {
            return "本机 \(finding.current) · 来源 \(finding.target)"
        }
        return "\(finding.current) → \(finding.target)"
    }

    private func actions(_ visibleIds: Set<String>) -> some View {
        let chosen = selection.intersection(report.selectable)
        let hidden = chosen.subtracting(visibleIds).count
        return HStack(spacing: OrbitSpace.s12) {
            if hidden > 0 {
                Text("\(hidden) 项未显示").font(caption).foregroundStyle(theme.attention)
            }
            if visibleIds.count > 1 && !visibleIds.isSubset(of: chosen) {
                Button(query.isEmpty ? "全选" : "全选匹配项") { selection.formUnion(visibleIds) }
                    .buttonStyle(.borderless).disabled(readOnly)
            }
            if !chosen.isEmpty && visibleIds.count > 1 {
                Button("清空选择") { selection.removeAll() }.buttonStyle(.borderless)
            }
            if !visibleIds.isEmpty || !chosen.isEmpty {
                Button(chosen.isEmpty ? "一键更新 \(visibleIds.count) 项" : "核对所选 \(chosen.count) 项") {
                    if chosen.isEmpty { selection = visibleIds }
                    confirm()
                }
                .buttonStyle(OrbitPrimaryButton(theme: theme))
                .disabled(hidden > 0 || readOnly)
                .help("先核对清单，确认后开始更新")
            }
        }
    }
}

enum OrbitUpdateLayout {
    static func statusColumns(width: CGFloat, groups: Int) -> Int {
        let fit = min(groups, max(1, Int((width + OrbitSpace.s8) / (164 + OrbitSpace.s8))))
        if groups == 6 && (4...5).contains(fit) { return 3 }
        return max(1, fit)
    }

    static func pairsSecondary(width: CGFloat, individual: Int, blocked: Int) -> Bool {
        guard width >= 648, width <= 1050, min(individual, blocked) > 0 else { return false }
        return max(individual, blocked) <= 6 && abs(individual - blocked) <= 2
    }
}
