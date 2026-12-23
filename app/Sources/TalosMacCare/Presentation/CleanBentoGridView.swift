import AppKit
import SwiftUI

/// 「缓存清理」全宽 Bento 磁贴网格（消灭 124 行列表与常驻右侧检查器，点击磁贴按需展开详情）
struct CleanBentoGridView: View {
    let items: [PlanItem]
    @Binding var selection: Set<String>
    let readOnly: Bool
    let isDark: Bool
    let width: CGFloat
    let theme: TalosTheme
    let onInspect: (PlanItem) -> Void

    private var columns: [GridItem] {
        OrbitTileLayout.grid(width: width - 2 * OrbitSpace.s20, items: max(items.count, 6), minimum: 204)
    }

    var body: some View {
        ScrollView {
            LazyVGrid(columns: columns, spacing: OrbitSpace.s12) {
                ForEach(items) { item in
                    cacheTile(item)
                }
            }
            .padding(.horizontal, width < 720 ? OrbitSpace.s12 : OrbitSpace.s20)
            .padding(.top, OrbitSpace.s12)
            .padding(.bottom, OrbitSpace.s16)
        }
    }

    private func cacheTile(_ item: PlanItem) -> some View {
        let canSelect = !item.protected
        let checked = !item.protected && selection.contains(item.id)
        let impact = CleanupImpact(item)

        return OrbitStorageTile(name: shortTitle(displayPath(item.title)), bytes: item.bytes,
                                caption: impact.rawValue,
                                captionColor: impact == .review || impact == .download ? theme.attention : theme.textSecondary,
                                checked: checked, selectable: canSelect, readOnly: readOnly, theme: theme,
                                inspect: { onInspect(item) }, toggle: {
            guard canSelect && !readOnly else { return }
            if !selection.insert(item.id).inserted { selection.remove(item.id) }
        }) {
            RealObjectIconView(item: item, dark: isDark, theme: theme, size: 36)
        }
    }

    private func shortTitle(_ raw: String) -> String {
        raw
            .replacingOccurrences(of: "用户应用缓存 · ", with: "")
            .replacingOccurrences(of: "用户应用日志 · ", with: "")
    }
}

/// 点击缓存磁贴按需弹出的极简详情面板
struct CleanItemDetailSheet: View {
    let item: PlanItem
    @Binding var selection: Set<String>
    let readOnly: Bool
    let isDark: Bool
    let theme: TalosTheme
    let onClose: () -> Void

    var body: some View {
        let impact = CleanupImpact(item)
        let checked = !item.protected && selection.contains(item.id)
        VStack(alignment: .leading, spacing: OrbitSpace.s16) {
            HStack(spacing: OrbitSpace.s12) {
                RealObjectIconView(item: item, dark: isDark, theme: theme, size: 42)
                VStack(alignment: .leading, spacing: 2) {
                    Text(item.title).font(.title3.weight(.semibold)).lineLimit(2)
                    Text("\(item.category) · \(formatBytes(item.bytes)) · \(impact.rawValue)")
                        .font(.callout)
                        .foregroundStyle(theme.textSecondary)
                        .monospacedDigit()
                }
                Spacer()
                Button("完成", action: onClose)
                    .buttonStyle(OrbitPrimaryButton(theme: theme))
                    .controlSize(.small)
            }

            if let reason = item.reason, !reason.isEmpty {
                Text(reason)
                    .font(.callout)
                    .foregroundStyle(theme.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)
            }

            if let path = item.path {
                HStack {
                    Text(displayPath(path))
                        .font(.caption.monospaced())
                        .foregroundStyle(theme.textTertiary)
                        .lineLimit(2)
                        .truncationMode(.middle)
                        .textSelection(.enabled)
                    Spacer()
                    Button {
                        NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: path)])
                    } label: {
                        Label("访达", systemImage: "folder")
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                }
                .padding(OrbitSpace.s12)
                .background(theme.well, in: RoundedRectangle(cornerRadius: TalosTheme.radiusControl, style: .continuous))
            }

            if !item.protected && !readOnly {
                HStack {
                    Spacer()
                    Button(checked ? "移出清理清单" : "加入清理清单") {
                        if checked { selection.remove(item.id) } else { selection.insert(item.id) }
                    }
                    .buttonStyle(.bordered)
                }
            }
        }
        .padding(OrbitSpace.s20)
        .frame(width: 460)
        .background(theme.canvas)
    }
}
