import SwiftUI
import UIKit
import VersyxDeskLogic

/// Native dark-mode Markdown renderer for AI Co-Pilot responses supporting GFM tables,
/// copyable fenced code blocks, headings, bullet & numbered lists, blockquotes, horizontal
/// rules, and inline Markdown (`**bold**`, `*italic*`, `` `code` ``, links).
struct MarkdownMessageView: View {
    let markdown: String

    private var blocks: [MarkdownBlock] {
        MarkdownParser.parse(markdown)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ForEach(Array(blocks.enumerated()), id: \.offset) { _, block in
                blockView(block)
            }
        }
        .textSelection(.enabled)
    }

    @ViewBuilder
    private func blockView(_ block: MarkdownBlock) -> some View {
        switch block {
        case .heading(let level, let text):
            inlineMarkdownText(text)
                .font(headingFont(for: level))
                .foregroundStyle(.primary)
                .padding(.top, level <= 2 ? 4 : 2)
                .fixedSize(horizontal: false, vertical: true)

        case .paragraph(let text):
            inlineMarkdownText(text)
                .font(.subheadline)
                .foregroundStyle(.primary)
                .fixedSize(horizontal: false, vertical: true)

        case .table(let headers, let alignments, let rows):
            MarkdownTableBlockView(headers: headers, alignments: alignments, rows: rows)

        case .codeBlock(let language, let code):
            MarkdownCodeBlockView(language: language, code: code)

        case .bulletList(let items):
            VStack(alignment: .leading, spacing: 5) {
                ForEach(Array(items.enumerated()), id: \.offset) { _, item in
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Text("•")
                            .font(.subheadline.weight(.semibold))
                            .foregroundStyle(.secondary)
                        inlineMarkdownText(item)
                            .font(.subheadline)
                            .foregroundStyle(.primary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            }

        case .orderedList(let start, let items):
            VStack(alignment: .leading, spacing: 5) {
                ForEach(Array(items.enumerated()), id: \.offset) { idx, item in
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Text("\(start + idx).")
                            .font(.subheadline.monospacedDigit())
                            .foregroundStyle(.secondary)
                        inlineMarkdownText(item)
                            .font(.subheadline)
                            .foregroundStyle(.primary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            }

        case .blockquote(let text):
            HStack(alignment: .top, spacing: 10) {
                RoundedRectangle(cornerRadius: 1.5, style: .continuous)
                    .fill(Color.white.opacity(0.28))
                    .frame(width: 2.5)
                inlineMarkdownText(text)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .fixedSize(horizontal: false, vertical: true)
            .padding(.vertical, 2)

        case .thematicBreak:
            Rectangle()
                .fill(Color.white.opacity(0.14))
                .frame(height: 0.5)
                .padding(.vertical, 2)
        }
    }

    private func headingFont(for level: Int) -> Font {
        switch level {
        case 1: return .headline
        case 2: return .subheadline.weight(.bold)
        default: return .subheadline.weight(.semibold)
        }
    }
}

private struct MarkdownTableBlockView: View {
    let headers: [String]
    let alignments: [MarkdownTableAlignment]
    let rows: [[String]]

    private var colWidths: [CGFloat] {
        MarkdownTableLayout.columnWidths(headers: headers, rows: rows).map { CGFloat($0) }
    }

    private var totalWidth: CGFloat {
        colWidths.reduce(0, +)
    }

    var body: some View {
        let widths = colWidths
        let tableWidth = totalWidth

        ScrollView(.horizontal, showsIndicators: true) {
            VStack(alignment: .leading, spacing: 0) {
                // Header row
                HStack(alignment: .top, spacing: 0) {
                    ForEach(Array(headers.enumerated()), id: \.offset) { colIdx, header in
                        tableCell(
                            header,
                            colIdx: colIdx,
                            width: colIdx < widths.count ? widths[colIdx] : 120,
                            font: .caption.weight(.semibold),
                            color: .secondary,
                            verticalPadding: 8
                        )
                    }
                }
                .background(Color.white.opacity(0.06))

                // Body rows
                ForEach(Array(rows.enumerated()), id: \.offset) { rowIdx, row in
                    Rectangle()
                        .fill(Color.white.opacity(0.10))
                        .frame(width: tableWidth, height: 0.5)

                    HStack(alignment: .top, spacing: 0) {
                        ForEach(Array(row.enumerated()), id: \.offset) { colIdx, cell in
                            tableCell(
                                cell,
                                colIdx: colIdx,
                                width: colIdx < widths.count ? widths[colIdx] : 120,
                                font: .footnote,
                                color: colIdx == 0 ? .primary : .secondary,
                                verticalPadding: 8
                            )
                        }
                    }
                    .background(rowIdx.isMultiple(of: 2) ? Color.clear : Color.white.opacity(0.025))
                }
            }
            .fixedSize(horizontal: false, vertical: true)
        }
        .fixedSize(horizontal: false, vertical: true)
        .frame(maxWidth: tableWidth, alignment: .leading)
        .background(VersyxTheme.stage.opacity(0.65))
        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .strokeBorder(Color.white.opacity(0.12), lineWidth: 0.5)
        )
    }

    private func tableCell(
        _ text: String,
        colIdx: Int,
        width: CGFloat,
        font: Font,
        color: Color,
        verticalPadding: CGFloat
    ) -> some View {
        let innerWidth = max(32, width - 20)
        return inlineMarkdownText(text)
            .font(font)
            .foregroundStyle(color)
            .multilineTextAlignment(textAlignment(for: colIdx))
            .fixedSize(horizontal: false, vertical: true)
            .frame(width: innerWidth, alignment: topFrameAlignment(for: colIdx))
            .padding(.horizontal, 10)
            .padding(.vertical, verticalPadding)
    }

    private func alignment(for colIdx: Int) -> MarkdownTableAlignment {
        guard colIdx < alignments.count else { return .leading }
        return alignments[colIdx]
    }

    private func topFrameAlignment(for colIdx: Int) -> Alignment {
        switch alignment(for: colIdx) {
        case .leading: return .topLeading
        case .center: return .top
        case .trailing: return .topTrailing
        }
    }

    private func textAlignment(for colIdx: Int) -> TextAlignment {
        switch alignment(for: colIdx) {
        case .leading: return .leading
        case .center: return .center
        case .trailing: return .trailing
        }
    }
}

private struct MarkdownCodeBlockView: View {
    let language: String?
    let code: String

    @EnvironmentObject private var l10n: LocalizationStore
    @State private var copied: Bool = false
    @State private var copyResetTask: Task<Void, Never>?

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                Text({
                    if let language, !language.isEmpty { return language }
                    return l10n.tr(.commonCode, fallback: "Code")
                }())
                    .font(VersyxTheme.mono(10.5, weight: .medium))
                    .foregroundStyle(.secondary)
                Spacer()
                Button {
                    UIPasteboard.general.string = code
                    copied = true
                    copyResetTask?.cancel()
                    copyResetTask = Task { @MainActor in
                        try? await Task.sleep(nanoseconds: 1_500_000_000)
                        guard !Task.isCancelled else { return }
                        copied = false
                    }
                } label: {
                    HStack(spacing: 4) {
                        Image(systemName: copied ? "checkmark" : "doc.on.doc")
                            .font(.system(size: 11, weight: .medium))
                        Text(copied ? l10n.common(.copied, fallback: "Copied") : l10n.common(.copy, fallback: "Copy"))
                            .font(.caption2.weight(.medium))
                    }
                    .foregroundStyle(copied ? VersyxTheme.liveGreen : .secondary)
                }
                .buttonStyle(.plain)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
            .background(Color.white.opacity(0.05))

            Rectangle()
                .fill(Color.white.opacity(0.08))
                .frame(height: 0.5)

            ScrollView(.horizontal, showsIndicators: true) {
                Text(code)
                    .font(VersyxTheme.mono(12))
                    .foregroundStyle(.primary)
                    .fixedSize(horizontal: true, vertical: true)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 9)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .fixedSize(horizontal: false, vertical: true)
        }
        .background(VersyxTheme.stage.opacity(0.75))
        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .strokeBorder(Color.white.opacity(0.12), lineWidth: 0.5)
        )
        .onDisappear {
            copyResetTask?.cancel()
            copyResetTask = nil
        }
    }
}

private func inlineMarkdownText(_ raw: String) -> Text {
    if let attr = try? AttributedString(
        markdown: raw,
        options: AttributedString.MarkdownParsingOptions(
            interpretedSyntax: .inlineOnlyPreservingWhitespace
        )
    ) {
        return Text(attr)
    }
    return Text(raw)
}
