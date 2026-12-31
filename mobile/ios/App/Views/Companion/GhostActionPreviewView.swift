import SwiftUI
import UIKit
import VersyxDeskLogic

/// Renders a Companion Bridge JPEG viewport snapshot overlaid with a Ghost Action Preview
/// vector indicator (target reticle, semantic `resolvedRect` box, drag start→end arrow,
/// or text/hotkey badge) aligned to the exact aspect-fitted image frame.
struct GhostActionPreviewView: View {
    let approval: CompanionApprovalDTO
    let snapshot: CompanionSnapshotModel?
    @EnvironmentObject private var l10n: LocalizationStore

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ZStack {
                RoundedRectangle(cornerRadius: VersyxTheme.radiusSM)
                    .fill(VersyxTheme.stage)

                if let snapshot, let uiImage = UIImage(data: snapshot.bytes) {
                    GeometryReader { geo in
                        let fitted = aspectFitRect(
                            imageWidth: CGFloat(max(1, snapshot.desktopWidth)),
                            imageHeight: CGFloat(max(1, snapshot.desktopHeight)),
                            in: geo.size
                        )
                        ZStack(alignment: .topLeading) {
                            Image(uiImage: uiImage)
                                .resizable()
                                .aspectRatio(contentMode: .fit)
                                .frame(width: geo.size.width, height: geo.size.height)

                            if let action = approval.action {
                                Canvas { context, _ in
                                    drawGhostAction(
                                        context: &context,
                                        action: action,
                                        desktopW: CGFloat(max(1, approval.desktopWidth)),
                                        desktopH: CGFloat(max(1, approval.desktopHeight)),
                                        fitted: fitted
                                    )
                                }
                            }
                        }
                    }
                } else {
                    VStack(spacing: 6) {
                        ProgressView().tint(VersyxTheme.textSecondary)
                        Text(l10n.tr(.companionGhostLoading, fallback: "Loading snapshot…"))
                            .font(VersyxTheme.mono(10))
                            .foregroundStyle(VersyxTheme.textMuted)
                    }
                }
            }
            .frame(height: 196)
            .clipShape(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM))
            .overlay(
                RoundedRectangle(cornerRadius: VersyxTheme.radiusSM)
                    .strokeBorder(VersyxTheme.hairlineStrong, lineWidth: 1)
            )
            .overlay(alignment: .topLeading) {
                HStack(spacing: 6) {
                    VersyxBadge(
                        text: l10n.tr(.companionGhostPreviewBadge, fallback: "Ghost Preview"),
                        tint: VersyxTheme.liveGreen,
                        fill: VersyxTheme.stage.opacity(0.86),
                        border: VersyxTheme.liveGreen.opacity(0.6)
                    )
                    if approval.actionMeta?.willSubmit == true {
                        VersyxBadge(
                            text: l10n.tr(.companionGhostSubmitBadge, fallback: "SUBMIT"),
                            tint: VersyxTheme.warningAmber,
                            fill: VersyxTheme.stage.opacity(0.88),
                            border: VersyxTheme.warningAmber.opacity(0.65)
                        )
                    }
                }
                .padding(8)
            }

            if let text = approval.action?.text, !text.isEmpty {
                Text(l10n.trFmt(.companionGhostType, fallback: "Type: \"{text}\"", args: [("text", String(text.prefix(120)))]))
                    .font(VersyxTheme.mono(11))
                    .foregroundStyle(VersyxTheme.textSecondary)
                    .lineLimit(2)
            } else if let keys = approval.action?.keys, !keys.isEmpty {
                Text(l10n.trFmt(.companionGhostHotkey, fallback: "Hotkey: {keys}", args: [("keys", keys.joined(separator: "+"))]))
                    .font(VersyxTheme.mono(11))
                    .foregroundStyle(VersyxTheme.textSecondary)
            } else if let key = approval.action?.key, !key.isEmpty {
                Text(l10n.trFmt(.companionGhostKey, fallback: "Key: {key}", args: [("key", key)]))
                    .font(VersyxTheme.mono(11))
                    .foregroundStyle(VersyxTheme.textSecondary)
            }
        }
    }

    private func aspectFitRect(imageWidth: CGFloat, imageHeight: CGFloat, in container: CGSize) -> CGRect {
        let scale = min(container.width / imageWidth, container.height / imageHeight)
        let w = imageWidth * scale
        let h = imageHeight * scale
        return CGRect(
            x: (container.width - w) * 0.5,
            y: (container.height - h) * 0.5,
            width: w,
            height: h
        )
    }

    private func mapPoint(x: Int, y: Int, desktopW: CGFloat, desktopH: CGFloat, fitted: CGRect) -> CGPoint {
        let nx = max(0, min(1, CGFloat(x) / desktopW))
        let ny = max(0, min(1, CGFloat(y) / desktopH))
        return CGPoint(x: fitted.minX + nx * fitted.width, y: fitted.minY + ny * fitted.height)
    }

    private func drawGhostAction(
        context: inout GraphicsContext,
        action: CompanionActionPreviewDTO,
        desktopW: CGFloat,
        desktopH: CGFloat,
        fitted: CGRect
    ) {
        let accent = VersyxTheme.liveGreen

        if let rect = action.resolvedRect {
            let p0 = mapPoint(x: rect.x, y: rect.y, desktopW: desktopW, desktopH: desktopH, fitted: fitted)
            let p1 = mapPoint(x: rect.x + rect.width, y: rect.y + rect.height, desktopW: desktopW, desktopH: desktopH, fitted: fitted)
            let box = CGRect(x: p0.x, y: p0.y, width: max(4, p1.x - p0.x), height: max(4, p1.y - p0.y))
            context.fill(Path(box), with: .color(accent.opacity(0.18)))
            context.stroke(Path(box), with: .color(accent), lineWidth: 1.5)
        }

        if let drag = action.dragSegment {
            let start = mapPoint(x: drag.fromX, y: drag.fromY, desktopW: desktopW, desktopH: desktopH, fitted: fitted)
            let end = mapPoint(x: drag.toX, y: drag.toY, desktopW: desktopW, desktopH: desktopH, fitted: fitted)
            var line = Path()
            line.move(to: start)
            line.addLine(to: end)
            context.stroke(line, with: .color(accent), style: StrokeStyle(lineWidth: 2, dash: [5, 3]))
            context.fill(Path(ellipseIn: CGRect(x: start.x - 5, y: start.y - 5, width: 10, height: 10)), with: .color(accent))
            context.stroke(Path(ellipseIn: CGRect(x: end.x - 7, y: end.y - 7, width: 14, height: 14)), with: .color(accent), lineWidth: 2)
            return
        }

        if let pt = action.effectivePoint {
            let center = mapPoint(x: pt.x, y: pt.y, desktopW: desktopW, desktopH: desktopH, fitted: fitted)
            context.fill(Path(ellipseIn: CGRect(x: center.x - 14, y: center.y - 14, width: 28, height: 28)), with: .color(accent.opacity(0.22)))
            context.stroke(Path(ellipseIn: CGRect(x: center.x - 12, y: center.y - 12, width: 24, height: 24)), with: .color(accent), lineWidth: 2)
            context.fill(Path(ellipseIn: CGRect(x: center.x - 3, y: center.y - 3, width: 6, height: 6)), with: .color(accent))
        }
    }
}
