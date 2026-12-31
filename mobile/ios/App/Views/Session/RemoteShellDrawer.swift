import SwiftUI
import UIKit
import VersyxDeskLogic

/// Edge-to-edge full-width ConPTY Remote Shell Drawer backed by Rust `MobileTerminalEmulator`
/// and `encodeTerminalKeystroke`. Renders ANSI/24-bit color style runs flush top-left in
/// `Geist Mono` with a tactile terminal accessory bar (`Ctrl+C`, `Tab`, `Esc`, arrows, `Paste`).
struct RemoteShellDrawer: View {
    @ObservedObject var viewModel: SessionViewModel
    let bottomSafeArea: CGFloat

    @EnvironmentObject private var l10n: LocalizationStore
    @EnvironmentObject private var vault: VaultCoordinator

    @State private var commandInput: String = ""
    @State private var lastGridDims: TerminalGridLayout.GridDimensions = .init(cols: 80, rows: 24)
    @FocusState private var isCommandFocused: Bool

    var body: some View {
        VStack(spacing: 0) {
            // Drawer header
            HStack(spacing: 10) {
                Image(systemName: "terminal")
                    .font(.system(size: 14, weight: .semibold))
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
                            .font(.subheadline.weight(.semibold))
                            .foregroundStyle(.primary)
                        Image(systemName: "chevron.down")
                            .font(.caption2.weight(.semibold))
                            .foregroundStyle(.secondary)
                    }
                }

                if let status = viewModel.shellStatusText {
                    Text(status)
                        .font(VersyxTheme.mono(10))
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }

                Spacer()

                Button {
                    viewModel.copyShellOutputToClipboard()
                } label: {
                    Image(systemName: "doc.on.doc")
                        .font(.system(size: 14))
                        .foregroundStyle(.secondary)
                        .frame(width: 30, height: 30)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(l10n.tr(.sessionShellCopyOutput, fallback: "Copy shell output"))

                Button {
                    isCommandFocused = false
                    viewModel.closeRemoteShell()
                } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundStyle(.secondary)
                        .frame(width: 30, height: 30)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(l10n.tr(.sessionShellClose, fallback: "Close remote shell"))
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 8)
            .background(VersyxTheme.groupedBackground)

            Divider()

            // Full-width strictly top-left aligned terminal viewport
            GeometryReader { geo in
                ScrollView([.vertical, .horizontal], showsIndicators: true) {
                    VStack(alignment: .leading, spacing: 2) {
                        if let snap = viewModel.terminalSnapshot {
                            ForEach(Array(snap.visibleRows.enumerated()), id: \.offset) { _, row in
                                Text(styledAttributedString(for: row))
                                    .font(VersyxTheme.mono(11.5))
                                    .fixedSize(horizontal: true, vertical: false)
                                    .textSelection(.enabled)
                            }
                        } else {
                            Text(l10n.trFmt(.sessionShellStarting, fallback: "Starting {shell}…", args: [("shell", viewModel.activeShellKind.label)]))
                                .font(VersyxTheme.mono(11.5))
                                .foregroundStyle(.secondary)
                        }
                    }
                    .padding(.horizontal, 12)
                    .padding(.vertical, 10)
                    .frame(
                        minWidth: geo.size.width,
                        minHeight: geo.size.height,
                        alignment: .topLeading
                    )
                }
                .background(VersyxTheme.stage)
                .scrollDismissesKeyboard(.interactively)
                .onAppear {
                    updateGrid(for: geo.size, openIfNeeded: true)
                }
                .onChange(of: geo.size) { _, nextSize in
                    updateGrid(for: nextSize, openIfNeeded: false)
                }
            }
            .frame(height: 220)

            Divider()

            // Tactile terminal accessory bar + pinned keyboard dismiss control
            HStack(spacing: 0) {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 6) {
                        shellChip("Ctrl+C") { viewModel.sendShellKeystroke(key: "c", keyChar: "c", ctrl: true) }
                        shellChip("Tab") { viewModel.sendShellKeystroke(key: "tab") }
                        shellChip("Esc") { viewModel.sendShellKeystroke(key: "escape") }
                        shellChip("↑") { viewModel.sendShellKeystroke(key: "up") }
                        shellChip("↓") { viewModel.sendShellKeystroke(key: "down") }
                        shellChip("←") { viewModel.sendShellKeystroke(key: "left") }
                        shellChip("→") { viewModel.sendShellKeystroke(key: "right") }
                        shellChip(l10n.common(.paste, fallback: "Paste")) {
                            if let str = UIPasteboard.general.string, !str.isEmpty {
                                viewModel.sendShellText(str)
                            }
                        }
                    }
                    .padding(.horizontal, 14)
                    .padding(.vertical, 8)
                }

                if isCommandFocused {
                    Rectangle()
                        .fill(Color.white.opacity(0.14))
                        .frame(width: 0.5, height: 22)

                    Button {
                        isCommandFocused = false
                    } label: {
                        Image(systemName: "keyboard.chevron.compact.down")
                            .font(.system(size: 16, weight: .medium))
                            .foregroundStyle(.primary)
                            .frame(width: 40, height: 30)
                            .background(
                                RoundedRectangle(cornerRadius: 7, style: .continuous)
                                    .fill(VersyxTheme.groupedElevated)
                            )
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .padding(.horizontal, 10)
                    .accessibilityLabel(l10n.tr(.sessionShellDismissKeyboard, fallback: "Dismiss keyboard"))
                }
            }
            .background(VersyxTheme.groupedBackground)

            // Command entry bar
            HStack(spacing: 10) {
                TextField(l10n.tr(.sessionShellPlaceholder, fallback: "Type command…"), text: $commandInput)
                    .font(VersyxTheme.mono(13))
                    .foregroundStyle(.primary)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .submitLabel(.send)
                    .focused($isCommandFocused)
                    .onSubmit(submitCommand)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 9)
                    .background(
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .fill(VersyxTheme.groupedElevated)
                    )

                Button(l10n.common(.send, fallback: "Send"), action: submitCommand)
                    .buttonStyle(.borderedProminent)
                    .controlSize(.small)
            }
            .padding(.horizontal, 14)
            .padding(.top, 4)
            .padding(.bottom, max(12, bottomSafeArea + 6))
            .background(VersyxTheme.groupedBackground)
        }
        .frame(maxWidth: .infinity)
        .background(VersyxTheme.groupedBackground)
        .clipShape(
            UnevenRoundedRectangle(
                topLeadingRadius: 16,
                bottomLeadingRadius: 0,
                bottomTrailingRadius: 0,
                topTrailingRadius: 16,
                style: .continuous
            )
        )
        .overlay(alignment: .top) {
            Rectangle()
                .fill(Color.white.opacity(0.14))
                .frame(height: 0.5)
        }
        .onChange(of: vault.isLocked) { _, locked in
            if locked { viewModel.closeRemoteShell() }
        }
    }

    private func shellChip(_ title: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title)
                .font(VersyxTheme.mono(11, weight: .medium))
                .foregroundStyle(.primary)
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
                .background(
                    RoundedRectangle(cornerRadius: 7, style: .continuous)
                        .fill(VersyxTheme.groupedElevated)
                )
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
        let usableWidth = max(120.0, Double(size.width) - 24.0)
        let usableHeight = max(80.0, Double(size.height) - 20.0)
        let dims = TerminalGridLayout.compute(
            availableWidth: usableWidth,
            availableHeight: usableHeight,
            cellWidth: 7.2,
            cellHeight: 15.5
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
