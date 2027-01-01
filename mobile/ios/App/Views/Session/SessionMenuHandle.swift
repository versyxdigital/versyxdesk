import SwiftUI
import UIKit
import VersyxDeskLogic

/// Unified top-right live session controls cluster pinned directly inside the top HUD bar
/// (pixel-aligned with `SessionTelemetryHUD` in both portrait and landscape, never double-counting
/// safe-area insets or colliding with the Remote Shell drawer or keyboard bar):
/// - Controls button (`slider.horizontal.3`) opening the native `SessionControlsSheet` half-sheet
/// - Quick Disconnect button (`power.circle`) for instant 1-tap disconnect without scrolling menus
struct SessionTopControlsCluster: View {
    @ObservedObject var viewModel: SessionViewModel
    let onDisconnect: () -> Void

    @EnvironmentObject private var l10n: LocalizationStore
    private let haptic = UIImpactFeedbackGenerator(style: .light)

    var body: some View {
        HStack(spacing: 8) {
            Button {
                haptic.impactOccurred()
                viewModel.activeSheet = .controls
            } label: {
                ZStack(alignment: .topTrailing) {
                    HStack(spacing: 5) {
                        Circle()
                            .fill(viewModel.state.isConnected ? VersyxTheme.liveGreen : VersyxTheme.warningAmber)
                            .frame(width: 6, height: 6)
                        Image(systemName: "slider.horizontal.3")
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(.primary)
                    }
                    .padding(.horizontal, 11)
                    .frame(height: 30)
                    .background(.ultraThinMaterial, in: Capsule())
                    .overlay(
                        Capsule()
                            .strokeBorder(Color.white.opacity(0.14), lineWidth: 0.5)
                    )

                    if viewModel.unreadSupportChatCount > 0 {
                        Circle()
                            .fill(VersyxTheme.liveGreen)
                            .frame(width: 8, height: 8)
                            .overlay(Circle().stroke(Color.black, lineWidth: 1.5))
                            .offset(x: 1, y: -1)
                    }
                }
            }
            .buttonStyle(.plain)
            .accessibilityLabel(l10n.tr(.sessionControlsA11y, fallback: "Session controls"))

            Button {
                haptic.impactOccurred()
                onDisconnect()
            } label: {
                Image(systemName: "power.circle.fill")
                    .font(.system(size: 16, weight: .medium))
                    .foregroundStyle(VersyxTheme.errorRed)
                    .frame(width: 30, height: 30)
                    .background(.ultraThinMaterial, in: Circle())
                    .overlay(
                        Circle()
                            .strokeBorder(Color.white.opacity(0.14), lineWidth: 0.5)
                    )
            }
            .buttonStyle(.plain)
            .accessibilityLabel(l10n.common(.disconnect, fallback: "Disconnect"))
        }
    }
}

/// Native iOS half-sheet session controls using SwiftUI's inset-grouped `List`,
/// native `Picker(.menu)`, `Toggle`, SF Symbols, uniform primary labels, and exact title-aligned
/// inset hairline separators across every row type.
struct SessionControlsSheet: View {
    @ObservedObject var viewModel: SessionViewModel
    let onDisconnect: () -> Void

    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var l10n: LocalizationStore
    @EnvironmentObject private var vault: VaultCoordinator
    @State private var selectedDetent: PresentationDetent

    init(
        viewModel: SessionViewModel,
        initialDetent: PresentationDetent = .medium,
        onDisconnect: @escaping () -> Void
    ) {
        self.viewModel = viewModel
        self.onDisconnect = onDisconnect
        _selectedDetent = State(initialValue: initialDetent)
    }

    private var hasAnyToolCapability: Bool {
        viewModel.capabilities.clipboardAllowed
            || viewModel.capabilities.filesAllowed
            || (viewModel.capabilities.remoteShellAllowed && viewModel.capabilities.isOwnerScope)
            || viewModel.capabilities.annotationsAllowed
            || viewModel.capabilities.supportChatAllowed
            || (viewModel.capabilities.privacyCurtainAllowed && viewModel.capabilities.isOwnerScope)
            || (viewModel.capabilities.powerActionsAllowed && viewModel.capabilities.isOwnerScope)
    }

    var body: some View {
        NavigationStack {
            List {
                inputSection
                displaySection
                if hasAnyToolCapability {
                    toolsSection
                }
                actionsSection
            }
            .listStyle(.insetGrouped)
            .scrollContentBackground(.hidden)
            .background(VersyxTheme.stage)
            .navigationTitle(viewModel.host.name)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button(l10n.common(.done, fallback: "Done")) { dismiss() }
                }
            }
        }
        .preferredColorScheme(.dark)
        .presentationDetents([.medium, .large], selection: $selectedDetent)
        .presentationDragIndicator(.visible)
        .onChange(of: vault.isLocked) { _, locked in
            if locked { dismiss() }
        }
        .overlay {
            if vault.isLocked || vault.isAppPrivacyVeilActive {
                VersyxTheme.stage.ignoresSafeArea()
            }
        }
    }

    // MARK: - Input Section

    private var inputSection: some View {
        Section {
            Picker(selection: Binding(
                get: { viewModel.touchMode },
                set: { viewModel.setTouchMode($0) }
            )) {
                Text(l10n.tr(.inputTrackpad, fallback: "Trackpad"))
                    .tag(TouchInputMode.trackpad)
                Text(l10n.tr(.inputDirectTouch, fallback: "Direct Touch"))
                    .tag(TouchInputMode.directTouch)
            } label: {
                controlRowLabel(l10n.tr(.sessionTouchMode, fallback: "Touch mode"), systemImage: "hand.tap")
            }
            .pickerStyle(.menu)
            .tint(.secondary)
            .controlRowSeparator()

            Button {
                let opening = (viewModel.keyboardBarMode == nil)
                viewModel.setKeyboardBarMode(opening ? .input : nil)
                dismiss()
            } label: {
                HStack {
                    controlRowLabel(l10n.tr(.inputKeyboard, fallback: "Keyboard"), systemImage: "keyboard")
                    Spacer()
                    Text(viewModel.keyboardBarMode != nil ? l10n.tr(.commonShown, fallback: "Shown") : l10n.common(.off, fallback: "Off"))
                        .font(.body)
                        .foregroundStyle(.secondary)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .controlRowSeparator()

            Toggle(isOn: $viewModel.showVirtualMouse) {
                controlRowLabel(l10n.tr(.inputVirtualMouse, fallback: "Virtual mouse"), systemImage: "computermouse")
            }
            .controlRowSeparator()

            Toggle(isOn: Binding(
                get: { !viewModel.audioMuted },
                set: { enabled in
                    if enabled == viewModel.audioMuted {
                        viewModel.toggleAudioMute()
                    }
                }
            )) {
                controlRowLabel(l10n.tr(.sessionAudio, fallback: "Audio"), systemImage: viewModel.audioMuted ? "speaker.slash" : "speaker.wave.2")
            }
            .controlRowSeparator()

            if !viewModel.capabilities.isViewOnly {
                Toggle(isOn: Binding(
                    get: { viewModel.isKeymapOverlayEnabled },
                    set: { enabled in
                        if enabled != viewModel.isKeymapOverlayEnabled {
                            viewModel.toggleKeymapOverlay()
                        }
                    }
                )) {
                    controlRowLabel(l10n.tr(.keymapTitle, fallback: "Gaming keymap"), systemImage: "gamecontroller")
                }
                .controlRowSeparator()

                Button {
                    viewModel.setKeymapEditMode(true)
                    dismiss()
                } label: {
                    HStack {
                        controlRowLabel(
                            l10n.tr(.keymapEditLayout, fallback: "Edit keymap layout"),
                            systemImage: "slider.horizontal.below.rectangle"
                        )
                        Spacer()
                        Image(systemName: "chevron.right")
                            .font(.footnote.weight(.semibold))
                            .foregroundStyle(.tertiary)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .controlRowSeparator()

                if viewModel.hardwareMouseConnected || viewModel.capabilities.relativeMouseSupported {
                    Toggle(isOn: Binding(
                        get: { viewModel.isPointerLocked },
                        set: { locked in
                            if locked != viewModel.isPointerLocked {
                                viewModel.togglePointerLock()
                            }
                        }
                    )) {
                        controlRowLabel(
                            l10n.tr(.sessionLockMousePointer, fallback: "Lock mouse pointer"),
                            systemImage: viewModel.isPointerLocked ? "lock.fill" : "cursorarrow.click.2"
                        )
                    }
                    .controlRowSeparator()
                }
            }
        } header: {
            sectionTitle(l10n.tr(.sessionSectionInput, fallback: "Input"))
        }
        .listRowBackground(VersyxTheme.groupedBackground)
    }

    // MARK: - Display Section

    private var displaySection: some View {
        Section {
            Picker(selection: Binding(
                get: { viewModel.scaleMode },
                set: { viewModel.setScaleMode($0) }
            )) {
                ForEach(ViewportScaleModeModel.allCases, id: \.self) { mode in
                    Text(scaleLabel(for: mode)).tag(mode)
                }
            } label: {
                controlRowLabel(l10n.tr(.sessionZoom, fallback: "Zoom"), systemImage: "aspectratio")
            }
            .pickerStyle(.menu)
            .tint(.secondary)
            .controlRowSeparator()

            Button {
                viewModel.resetZoom()
                dismiss()
            } label: {
                HStack {
                    controlRowLabel(l10n.tr(.sessionResetZoom, fallback: "Reset zoom"), systemImage: "arrow.up.left.and.arrow.down.right")
                    Spacer()
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .controlRowSeparator()

            Button {
                viewModel.requestSheetTransition(to: .displaySettings)
            } label: {
                HStack {
                    controlRowLabel(
                        l10n.tr(.sessionMonitors, fallback: "Monitors & display"),
                        systemImage: "display.2"
                    )
                    Spacer()
                    Image(systemName: "chevron.right")
                        .font(.footnote.weight(.semibold))
                        .foregroundStyle(.tertiary)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .controlRowSeparator()
        } header: {
            sectionTitle(l10n.tr(.sessionSectionDisplay, fallback: "Display"))
        }
        .listRowBackground(VersyxTheme.groupedBackground)
    }

    // MARK: - Tools Section

    private var toolsSection: some View {
        Section {
            if viewModel.capabilities.clipboardAllowed {
                Button {
                    viewModel.syncLocalClipboardNow(onlyIfChanged: false)
                    dismiss()
                } label: {
                    HStack {
                        controlRowLabel(
                            l10n.tr(.sessionClipboardSync, fallback: "Sync clipboard"),
                            systemImage: "doc.on.clipboard"
                        )
                        Spacer()
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .controlRowSeparator()
            }

            if viewModel.capabilities.filesAllowed {
                Button {
                    viewModel.requestSheetTransition(to: .fileTransfers)
                } label: {
                    HStack {
                        controlRowLabel(
                            l10n.tr(.sessionFilesAndBrowser, fallback: "Files & transfers"),
                            systemImage: "folder"
                        )
                        Spacer()
                        if !viewModel.activeTransfers.isEmpty {
                            Text("\(viewModel.activeTransfers.count)")
                                .font(.subheadline)
                                .foregroundStyle(.secondary)
                        }
                        Image(systemName: "chevron.right")
                            .font(.footnote.weight(.semibold))
                            .foregroundStyle(.tertiary)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .controlRowSeparator()
            }

            if viewModel.capabilities.remoteShellAllowed && viewModel.capabilities.isOwnerScope {
                Button {
                    viewModel.isShellDrawerPresented.toggle()
                    dismiss()
                } label: {
                    HStack {
                        controlRowLabel(
                            l10n.tr(.sessionRemoteShell, fallback: "Remote shell"),
                            systemImage: "terminal"
                        )
                        Spacer()
                        Text(viewModel.isShellDrawerPresented ? l10n.tr(.commonOpen, fallback: "Open") : l10n.common(.off, fallback: "Off"))
                            .font(.body)
                            .foregroundStyle(.secondary)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .controlRowSeparator()
            }

            if viewModel.capabilities.annotationsAllowed {
                Picker(selection: $viewModel.annotationMode) {
                    ForEach(AnnotationToolMode.allCases, id: \.self) { mode in
                        Text(mode.label).tag(mode)
                    }
                } label: {
                    controlRowLabel(l10n.tr(.sessionAnnotations, fallback: "Annotations"), systemImage: "pencil.tip.crop.circle")
                }
                .pickerStyle(.menu)
                .tint(.secondary)
                .controlRowSeparator()
            }

            if viewModel.capabilities.supportChatAllowed {
                Button {
                    viewModel.requestSheetTransition(to: .supportChat)
                } label: {
                    HStack {
                        controlRowLabel(l10n.tr(.sessionSupportChat, fallback: "Support chat"), systemImage: "bubble.left.and.bubble.right")
                        Spacer()
                        if viewModel.unreadSupportChatCount > 0 {
                            Text("\(viewModel.unreadSupportChatCount)")
                                .font(.footnote.weight(.semibold))
                                .foregroundStyle(VersyxTheme.liveGreen)
                        }
                        Image(systemName: "chevron.right")
                            .font(.footnote.weight(.semibold))
                            .foregroundStyle(.tertiary)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .controlRowSeparator()
            }

            if viewModel.capabilities.privacyCurtainAllowed && viewModel.capabilities.isOwnerScope {
                Toggle(isOn: Binding(
                    get: { viewModel.privacyCurtainActive },
                    set: { enabled in
                        if enabled != viewModel.privacyCurtainActive {
                            viewModel.togglePrivacyCurtain(lockLocalInput: true)
                        }
                    }
                )) {
                    controlRowLabel(
                        l10n.tr(.sessionPrivacyCurtain, fallback: "Privacy curtain"),
                        systemImage: viewModel.privacyCurtainActive ? "eye.slash.fill" : "eye.slash"
                    )
                }
                .controlRowSeparator()
            }

            if viewModel.capabilities.powerActionsAllowed && viewModel.capabilities.isOwnerScope {
                Button {
                    viewModel.requestSheetTransition(to: .remotePower)
                } label: {
                    HStack {
                        controlRowLabel(l10n.tr(.sessionPowerOptions, fallback: "Power options"), systemImage: "power")
                        Spacer()
                        Image(systemName: "chevron.right")
                            .font(.footnote.weight(.semibold))
                            .foregroundStyle(.tertiary)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .controlRowSeparator()
            }
        } header: {
            sectionTitle(l10n.tr(.sessionSectionTools, fallback: "Tools"))
        }
        .listRowBackground(VersyxTheme.groupedBackground)
    }

    // MARK: - Actions Section

    private var actionsSection: some View {
        Section {
            Button {
                viewModel.requestKeyframe()
                dismiss()
            } label: {
                HStack {
                    controlRowLabel(l10n.tr(.sessionRefreshScreen, fallback: "Refresh screen"), systemImage: "arrow.clockwise")
                    Spacer()
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .controlRowSeparator()

            Button(role: .destructive) {
                dismiss()
                onDisconnect()
            } label: {
                HStack {
                    controlRowLabel(
                        l10n.common(.disconnect, fallback: "Disconnect"),
                        systemImage: "power.circle",
                        iconColor: VersyxTheme.errorRed,
                        titleColor: VersyxTheme.errorRed
                    )
                    Spacer()
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .controlRowSeparator()
        } header: {
            sectionTitle(l10n.tr(.sessionSectionActions, fallback: "Actions"))
        } footer: {
            Text("\(viewModel.host.endpointDisplay) · \(viewModel.capabilities.activeTransport.badge)")
                .font(.footnote)
                .foregroundStyle(.secondary)
        }
        .listRowBackground(VersyxTheme.groupedBackground)
    }

    /// Uniform row label (24pt icon frame + 12pt spacing = 36pt text offset). Separator inset is
    /// applied directly on each top-level row root via `.controlRowSeparator()` so `Picker`,
    /// `Toggle`, and `Button` rows never drift or flicker during `UICollectionView` cell reuse.
    private func controlRowLabel(
        _ title: String,
        systemImage: String,
        iconColor: Color = Color.accentColor,
        titleColor: Color = .primary
    ) -> some View {
        HStack(spacing: 12) {
            Image(systemName: systemImage)
                .font(.body)
                .foregroundStyle(iconColor)
                .frame(width: 24, alignment: .center)
            Text(title)
                .font(.body)
                .foregroundStyle(titleColor)
        }
    }

    private func sectionTitle(_ title: String) -> some View {
        Text(title)
            .font(VersyxTheme.sectionHeaderFont)
            .foregroundStyle(.secondary)
            .textCase(nil)
    }

    private func scaleLabel(for mode: ViewportScaleModeModel) -> String {
        switch mode {
        case .fit: return l10n.tr(.sessionScaleFit, fallback: mode.label)
        case .fill: return l10n.tr(.sessionScaleFill, fallback: mode.label)
        case .oneToOne: return mode.label
        }
    }
}

private extension View {
    /// Aligns the native `List` inset hairline separator directly to the leading edge of the row
    /// title (24pt icon frame + 12pt spacing = 36pt) at the row root so `Picker`, `Toggle`, and
    /// `Button` rows match identically without `UICollectionView` cell-reuse flicker on scroll.
    func controlRowSeparator() -> some View {
        self
            .frame(minHeight: 34)
            .alignmentGuide(.listRowSeparatorLeading) { d in d[.leading] + 36 }
    }
}
