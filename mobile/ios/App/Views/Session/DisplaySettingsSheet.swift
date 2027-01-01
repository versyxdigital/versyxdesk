import SwiftUI
import VersyxDeskLogic

/// Multi-Monitor Switcher, Dynamic Resolution / DPI Picker, and 1-tap Match Mobile Display sheet.
struct DisplaySettingsSheet: View {
    @ObservedObject var viewModel: SessionViewModel
    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var l10n: LocalizationStore
    @EnvironmentObject private var vault: VaultCoordinator

    @State private var autoRestoreOnDisconnect: Bool = true
    @State private var selectedDpi: UInt32 = 125

    private let dpiOptions: [UInt32] = [100, 125, 150, 175, 200]

    var body: some View {
        NavigationStack {
            List {
                if !viewModel.capabilities.monitors.isEmpty {
                    Section(l10n.tr(.sessionMonitors, fallback: "Monitors")) {
                        ForEach(viewModel.capabilities.monitors) { mon in
                            let active = (viewModel.activeMonitorIndex == mon.index)
                            Button {
                                viewModel.selectMonitor(mon.index)
                                Task { await viewModel.fetchDisplayModes() }
                            } label: {
                                HStack {
                                    VStack(alignment: .leading, spacing: 2) {
                                        HStack(spacing: 6) {
                                            Text(l10n.trFmt(.sessionDisplayNum, fallback: "Display {num}", args: [("num", String(mon.index + 1))]))
                                                .font(VersyxTheme.ui(14, weight: .semibold))
                                                .foregroundStyle(VersyxTheme.textPrimary)
                                            if mon.isPrimary {
                                                VersyxBadge(text: l10n.tr(.sessionDisplayPrimary, fallback: "PRIMARY"), tint: VersyxTheme.textSecondary)
                                            }
                                            if mon.isHdr {
                                                VersyxBadge(text: "HDR", tint: VersyxTheme.warningAmber)
                                            }
                                        }
                                        Text("\(mon.width)×\(mon.height) · \(mon.name)")
                                            .font(VersyxTheme.mono(11))
                                            .foregroundStyle(VersyxTheme.textMuted)
                                    }
                                    Spacer()
                                    if active {
                                        Image(systemName: "checkmark")
                                            .foregroundStyle(VersyxTheme.liveGreen)
                                    }
                                }
                            }
                            .listRowBackground(VersyxTheme.surface)
                        }
                    }
                }

                if viewModel.capabilities.displayResizeAllowed && viewModel.capabilities.isOwnerScope {
                    Section(l10n.tr(.sessionDisplayResizeHeader, fallback: "Dynamic Display Resize")) {
                        Button {
                            Task {
                                await viewModel.matchMobileDisplay()
                                dismiss()
                            }
                        } label: {
                            HStack {
                                Label(
                                    l10n.tr(.sessionMatchMobileDisplay, fallback: "Match Mobile Display"),
                                    systemImage: "rectangle.arrowtriangle.2.outward"
                                )
                                .foregroundStyle(VersyxTheme.textPrimary)
                                Spacer()
                                Image(systemName: "sparkles")
                                    .foregroundStyle(VersyxTheme.liveGreen)
                            }
                        }
                        .listRowBackground(VersyxTheme.surface)

                        Picker(l10n.tr(.sessionDisplayDpiScale, fallback: "DPI Scale"), selection: $selectedDpi) {
                            ForEach(dpiOptions, id: \.self) { dpi in
                                Text("\(dpi)%").tag(dpi)
                            }
                        }
                        .listRowBackground(VersyxTheme.surface)

                        Toggle(l10n.tr(.sessionDisplayAutoRestore, fallback: "Auto-restore on disconnect"), isOn: $autoRestoreOnDisconnect)
                            .tint(VersyxTheme.liveGreen)
                            .listRowBackground(VersyxTheme.surface)

                        if viewModel.displayModeResponse?.modified == true {
                            Button(l10n.tr(.sessionDisplayRestoreOriginal, fallback: "Restore Original Resolution")) {
                                Task { await viewModel.restoreDisplayMode() }
                            }
                            .foregroundStyle(VersyxTheme.warningAmber)
                            .listRowBackground(VersyxTheme.surface)
                        }
                    }

                    if let modes = viewModel.displayModeResponse?.supportedModes, !modes.isEmpty {
                        Section(l10n.tr(.sessionDisplaySupportedModes, fallback: "Supported Modes")) {
                            ForEach(modes.prefix(24)) { mode in
                                Button {
                                    Task {
                                        await viewModel.applyDisplayResolution(
                                            width: mode.width,
                                            height: mode.height,
                                            refreshHz: mode.refreshHz,
                                            dpiScalePct: selectedDpi,
                                            autoRestore: autoRestoreOnDisconnect
                                        )
                                        dismiss()
                                    }
                                } label: {
                                    HStack {
                                        Text("\(mode.width) × \(mode.height)")
                                            .font(VersyxTheme.mono(13, weight: .medium))
                                            .foregroundStyle(VersyxTheme.textPrimary)
                                        Spacer()
                                        Text("\(mode.refreshHz) Hz")
                                            .font(VersyxTheme.mono(11))
                                            .foregroundStyle(VersyxTheme.textMuted)
                                    }
                                }
                                .listRowBackground(VersyxTheme.surface)
                            }
                        }
                    }
                } else {
                    Section {
                        Text(l10n.tr(.sessionDisplayResizeUnavailable, fallback: "Display resizing isn't available for this connection. Enable it in VersyxDesk Host settings using an Owner access token."))
                            .font(VersyxTheme.ui(12))
                            .foregroundStyle(VersyxTheme.textSecondary)
                    }
                    .listRowBackground(VersyxTheme.surface)
                }
            }
            .listStyle(.insetGrouped)
            .scrollContentBackground(.hidden)
            .background(VersyxTheme.stage)
            .navigationTitle(l10n.tr(.sessionMonitors, fallback: "Display"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button(l10n.common(.done, fallback: "Done")) { dismiss() }
                }
            }
        }
        .preferredColorScheme(.dark)
        .task {
            await viewModel.fetchDisplayModes()
            if let currentDpi = viewModel.displayModeResponse?.currentDpiScalePct, dpiOptions.contains(currentDpi) {
                selectedDpi = currentDpi
            }
        }
        .onChange(of: vault.isLocked) { _, locked in
            if locked { dismiss() }
        }
        .overlay {
            if vault.isLocked || vault.isAppPrivacyVeilActive {
                VersyxTheme.stage.ignoresSafeArea()
            }
        }
    }
}
