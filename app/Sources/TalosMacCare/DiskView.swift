import AppKit
import SwiftUI
import UniformTypeIdentifiers

struct DiskView: View {
    @ObservedObject var state: AppState
    @State private var hoveredSliceId: String?
    @State private var hoveredEntryId: String?
    @State private var volumeFocus: String?

    private var readOnly: Bool { state.isExecutingMutation || state.gateStatus?.locked == true }

    var body: some View {
        let t = state.theme
        VStack(alignment: .leading, spacing: OrbitSpace.s12) {
            switch state.diskMode {
            case .sunburst: disk(t)
            case .artifacts: artifacts(t)
            }
        }
        .padding(OrbitSpace.s16)
        .onChange(of: state.diskMode, initial: true) { _, mode in
            if mode == .artifacts && state.artifactsPlan == nil && !state.isScanningArtifacts {
                state.scanBuildArtifacts()
            }
        }
        .onChange(of: state.diskScanJobId) {
            hoveredSliceId = nil
            hoveredEntryId = nil
            volumeFocus = nil
        }
        .toolbar {
            if state.diskMode == .artifacts {
                ToolbarItem(placement: .primaryAction) {
                    Button { state.openInsight(.projects) } label: {
                        Label("项目状态", systemImage: "point.3.connected.trianglepath.dotted")
                    }.help("检查 Git 项目状态")
                }
            }
        }
    }

    @ViewBuilder
    private func artifacts(_ t: TalosTheme) -> some View {
        if state.artifactsPlan == nil && !state.isScanningArtifacts {
            Button("扫描构建产物") { state.scanBuildArtifacts() }.buttonStyle(OrbitPrimaryButton(theme: t))
                .disabled(state.isExecutingMutation)
        }
        if state.isScanningArtifacts {
            StoragePlaceholder(title: "正在扫描构建产物…", scanning: true, theme: t)
        } else if let plan = state.artifactsPlan {
            StoragePlanView(plan: plan, selection: $state.selectedArtifactIds, filter: .constant(.all), theme: t,
                            readOnly: readOnly, scanningDisabled: state.isExecutingMutation, isCleaning: state.activity?.operation == .artifacts,
                            onScan: state.scanBuildArtifacts, onConfirm: state.openArtifactsConfirm)
        } else {
            StoragePlaceholder(title: "扫描后查看各项目占用", theme: t)
        }
    }

    @ViewBuilder
    private func disk(_ t: TalosTheme) -> some View {
        if state.isScanningDisk {
            directoryBar(t)
            VStack(spacing: OrbitSpace.s12) {
                ProgressView()
                Text("正在统计目录占用…")
                    .font(.system(size: TalosTheme.typeBodyMd)).foregroundStyle(t.textSecondary)
            }.frame(maxWidth: .infinity, maxHeight: .infinity)
        } else if let result = state.diskResult, !result.cancelled, matchesDirectory(result.rootPath) {
            if !result.entries.isEmpty { directoryBar(t) }
            if result.permissionGaps > 0 { permissionWarning(result, t) }
            if result.entries.isEmpty {
                landing(t, result: result)
            } else {
                diskContents(result, t)
            }
        } else {
            landing(t)
        }
    }

    private var checkCopies: some View {
        Button { state.openInsight(.copies, path: state.diskPath) } label: {
            Label("查重", systemImage: "square.on.square")
        }.help("检查当前目录的重复文件")
    }

    private func chooseFolder(_ label: String) -> some View {
        Button { state.chooseDiskDirectory() } label: {
            Label(label, systemImage: "folder")
        }
        .disabled(state.isScanningDisk)
        .help("选择并扫描其他目录")
    }

    private func directoryBar(_ t: TalosTheme) -> some View {
        HStack(spacing: OrbitSpace.s12) {
            breadcrumb(t)
            checkCopies
            chooseFolder("选择目录")
            if state.isScanningDisk {
                Button("停止扫描", systemImage: "stop.circle") { state.cancelDiskScan() }
            } else {
                Button("重新扫描", systemImage: "arrow.clockwise") { state.scanDisk() }
            }
        }
    }

    private func permissionWarning(_ result: DiskScanResult, _ t: TalosTheme) -> some View {
        let samples = result.gapSamples.map(displayPath)
        return HStack(spacing: OrbitSpace.s8) {
            Label("\(result.permissionGaps) 处无法读取，统计不完整。请检查访问权限。", systemImage: "exclamationmark.triangle")
                .font(.system(size: TalosTheme.typeBodySm))
                .fixedSize(horizontal: false, vertical: true)
            if !samples.isEmpty {
                OrbitDetailsButton(title: "部分无法读取的位置", messages: samples, warning: true)
            }
        }
        .foregroundStyle(t.attention)
        .padding(.horizontal, OrbitSpace.s12).padding(.vertical, OrbitSpace.s8)
        .background(t.attentionSurface, in: RoundedRectangle(cornerRadius: TalosTheme.radiusControl))
        .help(samples.joined(separator: "\n"))
    }

    // 整卷数据来自现有系统采样，绝不把它当作尚未扫描的目录容量。
    private var measuredVolume: DiskMetric? {
        guard let disk = state.status?.disk, disk.totalBytes > 0,
              disk.availableBytes <= disk.totalBytes,
              disk.usedBytes == disk.totalBytes - disk.availableBytes else { return nil }
        return disk
    }

    private func landing(_ t: TalosTheme, result: DiskScanResult? = nil) -> some View {
        HStack(spacing: OrbitSpace.s24) {
            if let disk = measuredVolume {
                volumePreview(disk, t)
                Divider().frame(height: 192)
            }
            VStack(alignment: .leading, spacing: OrbitSpace.s16) {
                if state.diskTrail.count > 1 {
                    breadcrumb(t, includeCurrent: false)
                } else {
                    Label("当前目录", systemImage: "folder")
                        .font(.system(size: TalosTheme.typeBodySm)).foregroundStyle(t.textSecondary)
                }
                VStack(alignment: .leading, spacing: OrbitSpace.s8) {
                    Text(directoryName(state.diskPath)).foregroundStyle(t.textPrimary)
                        .font(.system(size: TalosTheme.typeHeadlineMd, weight: .semibold))
                        .lineLimit(2).truncationMode(.middle).help(displayPath(state.diskPath))
                    if state.diskPath != NSHomeDirectory() && state.diskTrail.count == 1 {
                        Text(displayPath(state.diskPath)).lineLimit(2).truncationMode(.middle)
                            .textSelection(.enabled).help(displayPath(state.diskPath))
                    }
                    if let result {
                        Text(result.permissionGaps == 0 ? "这个目录是空的" : "没有可读取的项目")
                    } else {
                        Text("扫描后可按占用大小逐层查看文件夹和文件。")
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .font(.system(size: TalosTheme.typeBodyMd))
                .foregroundStyle(t.textSecondary)
                Button(result == nil ? "扫描目录" : "重新扫描", systemImage: "viewfinder") {
                    state.scanDisk()
                }
                .buttonStyle(OrbitPrimaryButton(theme: t))
                .accessibilityHint("扫描" + directoryName(state.diskPath))
                HStack(spacing: OrbitSpace.s16) {
                    chooseFolder("选择其他目录")
                    checkCopies
                }.buttonStyle(.borderless).tint(t.selectionFill)
            }
            .frame(minWidth: 268, idealWidth: 336, maxWidth: 372, alignment: .leading)
        }
        .padding(OrbitSpace.s16)
        .frame(maxWidth: 788)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .foregroundStyle(t.textPrimary)
    }

    private func volumePreview(_ disk: DiskMetric, _ t: TalosTheme) -> some View {
        let parts = [
            CapacityPart(id: "used", name: "已用", bytes: disk.usedBytes, color: t.viz(3)),
            CapacityPart(id: "available", name: "可用", bytes: disk.availableBytes, color: t.viz(2))
        ]
        return VStack(spacing: OrbitSpace.s8) {
            CapacityRing(parts: parts, value: formatBytes(disk.totalBytes),
                         caption: disk.mountPoint == "/" ? "系统盘容量" : "卷总容量",
                         theme: t, focus: $volumeFocus, pointSize: TalosTheme.typeTitleLg)
                .frame(height: 216)
            HStack(spacing: OrbitSpace.s16) {
                ForEach(parts) { part in
                    HStack(spacing: OrbitSpace.s4) {
                        Circle().fill(part.color).frame(width: 8, height: 8).accessibilityHidden(true)
                        Text(part.name).foregroundStyle(t.textSecondary)
                        Text(formatBytes(part.bytes)).monospacedDigit().fontWeight(.medium)
                    }
                    .font(.system(size: TalosTheme.typeBodySm))
                    .accessibilityElement(children: .combine)
                    .onHover { inside in
                        if inside { volumeFocus = part.id } else if volumeFocus == part.id { volumeFocus = nil }
                    }
                }
            }
        }.frame(minWidth: 252, idealWidth: 304, maxWidth: 332)
    }

    private func matchesDirectory(_ path: String) -> Bool {
        path == state.diskPath || path == URL(fileURLWithPath: state.diskPath).resolvingSymlinksInPath().path
    }

    private func directoryName(_ path: String) -> String {
        if path == NSHomeDirectory() { return "个人目录" }
        let name = URL(fileURLWithPath: path).lastPathComponent
        return name.isEmpty ? "/" : name
    }

    private func breadcrumb(_ t: TalosTheme, includeCurrent: Bool = true) -> some View {
        let trail = includeCurrent ? state.diskTrail : Array(state.diskTrail.dropLast())
        return HStack(spacing: OrbitSpace.s8) {
            if state.diskTrail.count > 1 {
                Button { state.goUpDiskDirectory() } label: {
                    Image(systemName: "arrow.left").frame(width: TalosTheme.controlSm, height: TalosTheme.controlSm)
                }
                .buttonStyle(.plain).disabled(state.isScanningDisk)
                .help("返回上一级").accessibilityLabel("返回上一级")
            } else {
                Image(systemName: "internaldrive").accessibilityHidden(true)
            }
            ScrollViewReader { reader in
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: OrbitSpace.s8) {
                        ForEach(trail, id: \.self) { path in
                            if path != trail.first {
                                Image(systemName: "chevron.right").foregroundStyle(t.textTertiary)
                            }
                            if path == state.diskPath {
                                Text(directoryName(path)).fontWeight(.semibold).foregroundStyle(t.textPrimary)
                                    .id(path).help(displayPath(path))
                            } else {
                                Button(directoryName(path)) { state.scanDisk(path: path) }
                                    .buttonStyle(.plain).foregroundStyle(t.textSecondary)
                                    .disabled(state.isScanningDisk).id(path).help(displayPath(path))
                            }
                        }
                    }
                }
                .onChange(of: state.diskPath, initial: true) { _, path in
                    reader.scrollTo(trail.last ?? path, anchor: .trailing)
                }
            }
        }
        .font(.system(size: TalosTheme.typeBodyMd))
        .frame(minWidth: 120, maxWidth: .infinity, minHeight: TalosTheme.controlSm, alignment: .leading)
        .padding(.horizontal, OrbitSpace.s4)
    }

    @ViewBuilder
    private func diskContents(_ result: DiskScanResult, _ t: TalosTheme) -> some View {
        let chosen = result.entries.filter { !$0.protected && state.selectedDiskPaths.contains($0.path) }
        let slices = buildSlices(result, t)
        GeometryReader { geo in
            let listWidth = min(524, max(344, geo.size.width * 0.46))
            HStack(spacing: OrbitSpace.s16) {
                VStack(spacing: OrbitSpace.s12) {
                    SunburstWheelView(
                        centerTitle: directoryName(result.rootPath), centerBytes: formatBytes(result.totalBytes),
                        canGoUp: state.diskTrail.count > 1, slices: slices, hoveredId: $hoveredSliceId,
                        onCenterTap: state.goUpDiskDirectory,
                        onSliceTap: { if $0.isDir { state.scanDisk(path: $0.path) } }, theme: t
                    )
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .help("点按目录扇区进入下一级，点按圆心返回上一级")
                    accounting(result, t)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                directoryList(result, slices: slices, theme: t)
                    .frame(width: listWidth)
            }
        }
        if !chosen.isEmpty {
            StorageSelectionBar(count: chosen.count, bytes: chosen.reduce(0) { $0 + ($1.exclusiveBytes ?? 0) },
                                readOnly: readOnly, theme: t, onClear: { state.selectedDiskPaths.removeAll() },
                                onConfirm: state.prepareDiskTrashConfirm)
        }
    }

    @ViewBuilder private func accounting(_ result: DiskScanResult, _ t: TalosTheme) -> some View {
        if let exclusive = result.totalExclusiveBytes, let shared = result.totalSharedBytes {
            HStack(spacing: OrbitSpace.s12) {
                capacity("独占", bytes: exclusive, theme: t)
                capacity("共享，不可累加", bytes: shared, theme: t)
                if let unknown = result.totalUnknownBytes, unknown > 0 {
                    capacity("未判定", bytes: unknown, theme: t)
                }
            }
            .padding(.bottom, OrbitSpace.s12)
            .help(result.accountingNote)
        }
    }

    private func capacity(_ label: String, bytes: UInt64, theme: TalosTheme) -> some View {
        VStack(spacing: OrbitSpace.s4) {
            Text(label).font(.system(size: TalosTheme.typeBodySm)).foregroundStyle(theme.textSecondary)
            Text(formatBytes(bytes)).font(.system(size: TalosTheme.typeBodyMd, weight: .medium))
                .foregroundStyle(theme.textPrimary).monospacedDigit().lineLimit(1)
        }
        .accessibilityElement(children: .combine)
    }

    private func directoryList(_ result: DiskScanResult, slices: [SunburstSlice], theme t: TalosTheme) -> some View {
        let mapped = Dictionary(slices.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        let remainder = mapped["__others__"]
        let notes = [result.accountingNote, remainder == nil ? "" : "小项合并在图中的“其他项目”，右侧仍逐项显示。"]
            + (measuredVolume.map { disk in
                let name = disk.mountPoint == "/" ? "系统盘" : "整卷"
                return [name + "总容量 " + formatBytes(disk.totalBytes) + "，可用 " + formatBytes(disk.availableBytes) + "。"]
            } ?? [])
        return VStack(spacing: OrbitSpace.s8) {
            HStack(spacing: OrbitSpace.s8) {
                Text("目录与文件").font(.system(size: TalosTheme.typeTitleSm, weight: .semibold))
                Text("\(result.totalFiles) 个文件").font(.system(size: TalosTheme.typeBodySm))
                    .foregroundStyle(t.textSecondary).monospacedDigit()
                Spacer(minLength: 0)
                Text("占用空间").font(.system(size: TalosTheme.typeBodySm))
                    .foregroundStyle(t.textSecondary).help(result.accountingNote)
                OrbitDetailsButton(title: "容量统计说明", messages: notes.filter { !$0.isEmpty })
            }.padding(.horizontal, OrbitSpace.s8)
            Divider()
            ScrollViewReader { reader in
                ScrollView {
                    LazyVStack(spacing: OrbitSpace.s4) {
                        ForEach(result.entries) { entry in
                            let slice = mapped[entry.id] ?? (entry.bytes > 0 ? remainder : nil)
                            diskRow(entry, slice, t).id(entry.id)
                        }
                    }
                }
                .onChange(of: hoveredSliceId) { _, id in
                    guard hoveredEntryId == nil, let id else { return }
                    if id == "__others__" {
                        if let first = result.entries.first(where: { $0.bytes > 0 && mapped[$0.id] == nil }) {
                            reader.scrollTo(first.id)
                        }
                    } else {
                        reader.scrollTo(id)
                    }
                }
            }
        }
        .talosCard(t, padding: OrbitSpace.s12)
    }

    private func entryIcon(_ entry: DiskEntry) -> NSImage? {
        if entry.path.hasSuffix(".app") { return InstalledArtwork.icon(entry.path) }
        if entry.isDir { return NSWorkspace.shared.icon(for: .folder) }
        let ext = (entry.name as NSString).pathExtension
        let type = ext.isEmpty ? UTType.data : (UTType(filenameExtension: ext) ?? .data)
        return NSWorkspace.shared.icon(for: type)
    }

    private func sizeDetails(_ entry: DiskEntry) -> String {
        var parts = ["占用 " + formatBytes(entry.bytes)]
        if let logical = entry.logicalBytes { parts.append("逻辑 " + formatBytes(logical)) }
        if let exclusive = entry.exclusiveBytes { parts.append("独占 " + formatBytes(exclusive)) }
        if let shared = entry.sharedBytes { parts.append("涉及共享 " + formatBytes(shared)) }
        if let unknown = entry.unknownBytes, unknown > 0 { parts.append("未判定 " + formatBytes(unknown)) }
        return parts.joined(separator: " · ")
    }

    private func diskRow(_ entry: DiskEntry, _ slice: SunburstSlice?, _ t: TalosTheme) -> some View {
        let selected = !entry.protected && state.selectedDiskPaths.contains(entry.path)
        let highlighted = hoveredEntryId.map { $0 == entry.id } ?? (slice != nil && hoveredSliceId == slice?.id)
        return HStack(spacing: OrbitSpace.s8) {
            if entry.protected {
                Image(systemName: "lock.fill").foregroundStyle(t.textSecondary)
                    .help(entry.protectedReason ?? "受保护").accessibilityLabel(entry.protectedReason ?? "受保护")
                    .frame(width: 24)
            } else {
                Toggle("选择 \(entry.name)", isOn: Binding(
                    get: { state.selectedDiskPaths.contains(entry.path) },
                    set: { selected in
                        if selected { state.selectedDiskPaths.insert(entry.path) }
                        else { state.selectedDiskPaths.remove(entry.path) }
                    }
                ))
                .toggleStyle(.orbitCheck).labelsHidden().frame(width: 24).disabled(readOnly)
            }
            Capsule().fill(slice?.color ?? t.borderSubtle).frame(width: 4, height: 24)
                .accessibilityHidden(true)
            OperationIcon(image: entryIcon(entry), fallback: entry.isDir ? "folder" : "doc", size: OrbitArtworkSize.compact, theme: t)
            Group {
                if entry.isDir {
                    Button { state.scanDisk(path: entry.path) } label: {
                        HStack(spacing: 4) {
                            Text(entry.name).lineLimit(1).truncationMode(.middle)
                            Image(systemName: "chevron.right").font(.system(size: 12)).foregroundStyle(t.textTertiary)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading).contentShape(Rectangle())
                    }
                    .buttonStyle(.plain).help("打开 \(displayPath(entry.path))")
                } else {
                    Text(entry.name).lineLimit(1).truncationMode(.middle).help(displayPath(entry.path))
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .foregroundStyle(t.textPrimary)
            if entry.permissionGaps > 0 {
                Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(t.attention)
                    .help("\(entry.permissionGaps) 处无法读取").accessibilityLabel("\(entry.permissionGaps) 处无法读取")
            }
            VStack(alignment: .trailing, spacing: OrbitSpace.s4) {
                Text(formatBytes(entry.bytes)).fontWeight(.semibold).foregroundStyle(t.textPrimary)
                    .help(sizeDetails(entry))
                Text(entry.bytes > 0 && entry.percentOfParent == 0 ? "<0.1%" : String(format: "%.1f%%", entry.percentOfParent))
                    .font(.system(size: TalosTheme.typeBodySm)).foregroundStyle(t.textSecondary)
            }
            .monospacedDigit().fixedSize()
            Button {
                NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: entry.path)])
            } label: {
                Image(systemName: "magnifyingglass").frame(width: 28, height: 32)
            }
            .buttonStyle(.borderless).accessibilityLabel("在访达中显示 \(entry.name)").help("在访达中显示")
        }
        .font(.system(size: TalosTheme.typeBodyMd))
        .padding(.horizontal, OrbitSpace.s8).frame(minHeight: 48)
        .background(selected || highlighted ? t.selectionWash : .clear,
                    in: RoundedRectangle(cornerRadius: TalosTheme.radiusControl))
        .overlay {
            if selected {
                RoundedRectangle(cornerRadius: TalosTheme.radiusControl)
                    .strokeBorder(t.borderCurrent, lineWidth: 1).allowsHitTesting(false)
            }
        }
        .onHover { inside in
            if inside {
                hoveredEntryId = entry.id
                hoveredSliceId = slice?.id
            } else if hoveredEntryId == entry.id {
                hoveredEntryId = nil
                if hoveredSliceId == slice?.id { hoveredSliceId = nil }
            }
        }
    }

    private func buildSlices(_ result: DiskScanResult, _ t: TalosTheme) -> [SunburstSlice] {
        guard result.totalBytes > 0 else { return [] }
        let total = Double(result.totalBytes)
        var included: UInt64 = 0
        var slices: [SunburstSlice] = []
        let palette = [3, 1, 2, 4, 5]
        for entry in result.entries.prefix(16) where Double(entry.bytes) / total * 360 >= 2.2 {
            let start = Double(included) / total * 360
            included += entry.bytes
            let color = t.viz(palette[slices.count % palette.count])
            slices.append(SunburstSlice(id: entry.id, name: entry.name, path: entry.path, bytes: entry.bytes,
                                       isDir: entry.isDir, percent: entry.percentOfParent, color: color,
                                       startAngle: start, endAngle: Double(included) / total * 360))
        }
        if included < result.totalBytes {
            let rest = result.totalBytes - included
            slices.append(SunburstSlice(id: "__others__", name: "其他项目", path: "", bytes: rest, isDir: false,
                                       percent: Double(rest) / total * 100, color: t.borderStrong,
                                       startAngle: Double(included) / total * 360, endAngle: 360))
        }
        return slices
    }
}
