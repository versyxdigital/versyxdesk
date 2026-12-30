import SwiftUI
import UIKit
import VersyxDeskLogic

/// Opt-in Owner-only Integrated ConPTY Remote Shell Drawer backed by Rust `MobileTerminalEmulator`
/// and `encodeTerminalKeystroke`. Renders ANSI/24-bit color style runs in `Geist Mono` with a
/// tactile mobile terminal accessory bar (`Ctrl+C`, `Tab`, `Esc`, arrows, `Paste`, `Copy`).
struct RemoteShellDrawer: View {
    @ObservedObject var viewModel: SessionViewModel
    @EnvironmentObject private var l10n: LocalizationStore
    @EnvironmentObject private var vault: VaultCoordinator

    @State private var commandInput: String = ""
    @State private var lastGridDims: TerminalGridLayout.GridDimensions = .init(cols: 80, rows: 24)

    var body: some View {
        VStack(spacing: 0) {
            // Drawer header
            HStack(spacing: 8) {
                Image(systemName: "terminal")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(VersyxTheme.liveGreen)

                Menu {
                    ForEach(RemoteShellKindModel.allCases, id: \.self) { kind in
                        Button(kind.label) {
                            viewModel.openRemoteShell(kind: kind, cols: lastGridDims.cols, rows: lastGridDims.rows)
                        }
                    }
                } label: {
                    HStack(spacing: 4) {
                        Text(viewModel.activeShellKind.label)
                            .font(VersyxTheme.mono(12, weight: .semibold))
                            .foregroundStyle(VersyxTheme.textPrimary)
                        Image(systemName: "chevron.down")
                            .font(.system(size: 9))
                            .foregroundStyle(VersyxTheme.textMuted)
                    }
                }

                if let status = viewModel.shellStatusText {
                    Text(status)
                        .font(VersyxTheme.mono(10))
                        .foregroundStyle(VersyxTheme.textMuted)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }

                Spacer()

                Button {
                    viewModel.copyShellOutputToClipboard()
                } label: {
                    Image(systemName: "doc.on.doc")
                        .font(.system(size: 12))
                        .foregroundStyle(VersyxTheme.textSecondary)
                }
                .buttonStyle(.plain)

                Button {
                    viewModel.closeRemoteShell()
                } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(VersyxTheme.textSecondary)
                        .padding(4)
                }
                .buttonStyle(.plain)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .background(VersyxTheme.elevated)

            HairlineDivider()

            // Terminal viewport
            GeometryReader { geo in
                ScrollView([.vertical, .horizontal]) {
                    VStack(alignment: .leading, spacing: 1) {
                        if let snap = viewModel.terminalSnapshot {
                            ForEach(Array(snap.visibleRows.enumerated()), id: \.offset) { _, row in
                                Text(styledAttributedString(for: row))
                                    .font(VersyxTheme.mono(11))
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                    .textSelection(.enabled)
                            }
                        } else {
                            Text(l10n.tr(.sessionRemoteShell, fallback: "Remote Shell"))
                                .font(VersyxTheme.mono(11))
                                .foregroundStyle(VersyxTheme.textMuted)
                        }
                    }
                    .padding(8)
                }
                .background(VersyxTheme.stage)
                .onAppear {
                    updateGrid(for: geo.size, openIfNeeded: true)
                }
                .onChange(of: geo.size) { _, nextSize in
                    updateGrid(for: nextSize, openIfNeeded: false)
                }
            }

            HairlineDivider()

            // Tactile terminal accessory bar
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 6) {
                    shellChip("Ctrl+C") { viewModel.sendShellKeystroke(key: "c", keyChar: "c", ctrl: true) }
                    shellChip("Tab") { viewModel.sendShellKeystroke(key: "tab") }
                    shellChip("Esc") { viewModel.sendShellKeystroke(key: "escape") }
                    shellChip("↑") { viewModel.sendShellKeystroke(key: "up") }
                    shellChip("↓") { viewModel.sendShellKeystroke(key: "down") }
                    shellChip("←") { viewModel.sendShellKeystroke(key: "left") }
                    shellChip("→") { viewModel.sendShellKeystroke(key: "right") }
                    shellChip("Paste") {
                        if let str = UIPasteboard.general.string, !str.isEmpty {
                            viewModel.sendShellText(str)
                        }
                    }
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
            }
            .background(VersyxTheme.surface)

            // Command entry bar
            HStack(spacing: 8) {
                TextField("Type command…", text: $commandInput)
                    .font(VersyxTheme.mono(12))
                    .foregroundStyle(VersyxTheme.textPrimary)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .submitLabel(.send)
                    .onSubmit(submitCommand)

                Button("Send", action: submitCommand)
                    .buttonStyle(VersyxChromeButtonStyle(variant: .primary, compact: true))
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .background(VersyxTheme.input)
        }
        .frame(maxWidth: .infinity)
        .frame(height: 310)
        .background(VersyxTheme.stage)
        .overlay(
            RoundedRectangle(cornerRadius: VersyxTheme.radiusMD, style: .continuous)
                .strokeBorder(VersyxTheme.hairlineStrong, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: VersyxTheme.radiusMD, style: .continuous))
        .onChange(of: vault.isLocked) { _, locked in
            if locked { viewModel.closeRemoteShell() }
        }
    }

    private func shellChip(_ title: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title)
                .font(VersyxTheme.mono(11, weight: .medium))
                .foregroundStyle(VersyxTheme.textPrimary)
                .padding(.horizontal, 9)
                .padding(.vertical, 5)
                .background(RoundedRectangle(cornerRadius: 5).fill(VersyxTheme.elevated))
                .overlay(RoundedRectangle(cornerRadius: 5).stroke(VersyxTheme.hairline, lineWidth: 1))
        }
        .buttonStyle(.plain)
    }

    private func submitCommand() {
        let payload = commandInput
        commandInput = ""
        if !payload.isEmpty {
            viewModel.sendShellText(payload)
        }
        viewModel.sendShellKeystroke(key: "enter")
    }

    private func updateGrid(for size: CGSize, openIfNeeded: Bool) {
        let dims = TerminalGridLayout.compute(
            availableWidth: Double(size.width),
            availableHeight: Double(size.height),
            cellWidth: 7.0,
            cellHeight: 15.0
        )
        lastGridDims = dims
        if openIfNeeded && viewModel.activeShellId == nil {
            viewModel.openRemoteShell(kind: viewModel.activeShellKind, cols: dims.cols, rows: dims.rows)
        } else if viewModel.activeShellId != nil {
            viewModel.resizeRemoteShell(cols: dims.cols, rows: dims.rows)
        }
    }

    private func styledAttributedString(for row: TerminalRowModel) -> AttributedString {
        guard !row.runs.isEmpty else {
            return AttributedString(row.text)
        }
        let utf8 = Array(row.text.utf8)
        var result = AttributedString()
        for run in row.runs {
            let start = min(Int(run.startByte), utf8.count)
            let end = min(Int(run.endByte), utf8.count)
            guard start < end else { continue }
            let slice = String(decoding: utf8[start..<end], as: UTF8.self)
            var piece = AttributedString(slice)
            piece.swiftUI.foregroundColor = Color(hex: run.fgRgb)
            if let bg = run.bgRgb {
                piece.swiftUI.backgroundColor = Color(hex: bg)
            }
            if run.underline {
                piece.swiftUI.underlineStyle = .single
            }
            result.append(piece)
        }
        return result.characters.isEmpty ? AttributedString(row.text) : result
    }
}
