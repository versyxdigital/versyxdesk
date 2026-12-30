import SwiftUI
import UIKit
import VersyxDeskLogic

/// Orientation-aware translucent floating controls pill.
/// - Portrait: anchored at bottom-center in the thumb zone below the 16:9 desktop frame
///   (lifts cleanly to top-trailing if the bottom keyboard bar or remote shell drawer is open).
/// - Landscape: anchored at top-center, clear of the Windows taskbar (bottom), window controls
///   (top-right), Telemetry HUD (top-left), and iPhone Dynamic Island / notch (sides).
/// Users can still drag the pill anywhere; rotating resets it to the optimal orientation anchor.
struct SessionMenuHandle: View {
    @ObservedObject var viewModel: SessionViewModel
    let containerSize: CGSize
    let safeAreaInsets: EdgeInsets

    @State private var customNormalizedPosition: CGPoint?
    @State private var dragStartPoint: CGPoint?
    @State private var didDrag: Bool = false
    @State private var lastIsLandscape: Bool?

    private let haptic = UIImpactFeedbackGenerator(style: .light)

    private var isLandscape: Bool {
        containerSize.width >= containerSize.height
    }

    private var hasBottomDrawer: Bool {
        viewModel.keyboardBarMode != nil || viewModel.isShellDrawerPresented
    }

    var body: some View {
        Button {
            if didDrag {
                didDrag = false
                return
            }
            haptic.impactOccurred()
            viewModel.activeSheet = .controls
        } label: {
            ZStack(alignment: .topTrailing) {
                HStack(spacing: 7) {
                    Circle()
                        .fill(viewModel.state.isConnected ? VersyxTheme.liveGreen : VersyxTheme.warningAmber)
                        .frame(width: 7, height: 7)
                    Image(systemName: "slider.horizontal.3")
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundStyle(.primary)
                }
                .padding(.horizontal, 14)
                .frame(height: 36)
                .background(.ultraThinMaterial, in: Capsule())
                .overlay(
                    Capsule()
                        .strokeBorder(Color.white.opacity(0.14), lineWidth: 0.5)
                )
                .shadow(color: Color.black.opacity(0.35), radius: 10, x: 0, y: 4)

                if viewModel.unreadSupportChatCount > 0 {
                    Circle()
                        .fill(VersyxTheme.liveGreen)
                        .frame(width: 9, height: 9)
                        .overlay(Circle().stroke(Color.black, lineWidth: 1.5))
                        .offset(x: 1, y: -1)
                }
            }
        }
        .buttonStyle(.plain)
        .contentShape(Capsule())
        .accessibilityLabel("Session controls")
        .simultaneousGesture(
            DragGesture(minimumDistance: 10, coordinateSpace: .global)
                .onChanged { value in
                    didDrag = true
                    let start = dragStartPoint ?? resolvedPosition
                    if dragStartPoint == nil { dragStartPoint = start }
                    guard containerSize.width > 1, containerSize.height > 1 else { return }
                    let nx = min(max((start.x + value.translation.width) / containerSize.width, 0.08), 0.92)
                    let ny = min(max((start.y + value.translation.height) / containerSize.height, 0.06), 0.94)
                    customNormalizedPosition = CGPoint(x: nx, y: ny)
                }
                .onEnded { _ in
                    dragStartPoint = nil
                    DispatchQueue.main.async {
                        didDrag = false
                    }
                }
        )
        .position(resolvedPosition)
        .onChange(of: isLandscape) { _, landscape in
            if let prev = lastIsLandscape, prev != landscape {
                customNormalizedPosition = nil
            }
            lastIsLandscape = landscape
        }
        .onAppear {
            lastIsLandscape = isLandscape
        }
    }

    private var resolvedPosition: CGPoint {
        let minX = max(36, safeAreaInsets.leading + 36)
        let maxX = max(minX, containerSize.width - max(36, safeAreaInsets.trailing + 36))
        let minY = max(24, safeAreaInsets.top + 22)
        let maxY = max(minY, containerSize.height - max(28, safeAreaInsets.bottom + 24))

        if let custom = customNormalizedPosition {
            return CGPoint(
                x: min(max(custom.x * containerSize.width, minX), maxX),
                y: min(max(custom.y * containerSize.height, minY), maxY)
            )
        }

        if isLandscape {
            // Top-center in landscape: clear of taskbar, window close X, telemetry HUD, and Dynamic Island.
            return CGPoint(
                x: containerSize.width * 0.5,
                y: max(22, safeAreaInsets.top + 18)
            )
        } else if hasBottomDrawer {
            // Top-trailing in portrait while keyboard or shell occupies the bottom area.
            return CGPoint(
                x: max(minX, containerSize.width - max(16, safeAreaInsets.trailing) - 34),
                y: max(24, safeAreaInsets.top + 22)
            )
        } else {
            // Bottom-center thumb zone in portrait, cleanly below the 16:9 remote desktop.
            return CGPoint(
                x: containerSize.width * 0.5,
                y: maxY
            )
        }
    }
}

/// Native iOS half-sheet session controls using SwiftUI's inset-grouped `List`,
/// native `Picker(.menu)`, `Toggle`, SF Symbols, and standard destructive actions.
struct SessionControlsSheet: View {
    @ObservedObject var viewModel: SessionViewModel
    let onDisconnect: () -> Void

    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var l10n: LocalizationStore
    @EnvironmentObject private var vault: VaultCoordinator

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
                    Button("Done") { dismiss() }
                }
            }
        }
        .preferredColorScheme(.dark)
        .presentationDetents([.medium, .large])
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
                Label("Touch mode", systemImage: "hand.tap")
            }
            .pickerStyle(.menu)
            .tint(.secondary)
            .frame(minHeight: 34)

            Button {
                let opening = (viewModel.keyboardBarMode == nil)
                viewModel.setKeyboardBarMode(opening ? .input : nil)
                dismiss()
            } label: {
                HStack {
                    Label(l10n.tr(.inputKeyboard, fallback: "Keyboard"), systemImage: "keyboard")
                        .foregroundStyle(.primary)
                    Spacer()
                    Text(viewModel.keyboardBarMode != nil ? "Shown" : "Off")
                        .foregroundStyle(.secondary)
                }
            }
            .frame(minHeight: 34)

            Toggle(isOn: $viewModel.showVirtualMouse) {
                Label(l10n.tr(.inputVirtualMouse, fallback: "Virtual mouse"), systemImage: "computermouse")
            }
            .frame(minHeight: 34)

            Toggle(isOn: Binding(
                get: { !viewModel.audioMuted },
                set: { enabled in
                    if enabled == viewModel.audioMuted {
                        viewModel.toggleAudioMute()
                    }
                }
            )) {
                Label("Audio", systemImage: viewModel.audioMuted ? "speaker.slash" : "speaker.wave.2")
            }
            .frame(minHeight: 34)

            if !viewModel.capabilities.isViewOnly {
                Toggle(isOn: Binding(
                    get: { viewModel.isKeymapOverlayEnabled },
                    set: { enabled in
                        if enabled != viewModel.isKeymapOverlayEnabled {
                            viewModel.toggleKeymapOverlay()
                        }
                    }
                )) {
                    Label(l10n.tr(.keymapTitle, fallback: "Gaming keymap"), systemImage: "gamecontroller")
                }
                .frame(minHeight: 34)

                Button {
                    viewModel.setKeymapEditMode(true)
                    dismiss()
                } label: {
                    HStack {
                        Label(l10n.tr(.keymapEditLayout, fallback: "Edit keymap layout"), systemImage: "slider.horizontal.below.rectangle")
                            .foregroundStyle(.primary)
                        Spacer()
                        Image(systemName: "chevron.right")
                            .font(.footnote.weight(.semibold))
                            .foregroundStyle(.tertiary)
                    }
                }
                .frame(minHeight: 34)

                if viewModel.hardwareMouseConnected || viewModel.capabilities.relativeMouseSupported {
                    Toggle(isOn: Binding(
                        get: { viewModel.isPointerLocked },
                        set: { locked in
                            if locked != viewModel.isPointerLocked {
                                viewModel.togglePointerLock()
                            }
                        }
                    )) {
                        Label("Lock mouse pointer", systemImage: viewModel.isPointerLocked ? "lock.fill" : "cursorarrow.click.2")
                    }
                    .frame(minHeight: 34)
                }
            }
        } header: {
            sectionTitle("Input")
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
                Label("Zoom", systemImage: "aspectratio")
            }
            .pickerStyle(.menu)
            .tint(.secondary)
            .frame(minHeight: 34)

            Button {
                viewModel.resetZoom()
                dismiss()
            } label: {
                Label("Reset zoom", systemImage: "arrow.up.left.and.arrow.down.right")
                    .foregroundStyle(.primary)
            }
            .frame(minHeight: 34)

            Button {
                viewModel.requestSheetTransition(to: .displaySettings)
            } label: {
                HStack {
                    Label(l10n.tr(.sessionMonitors, fallback: "Monitors & display"), systemImage: "display.2")
                        .foregroundStyle(.primary)
                    Spacer()
                    Image(systemName: "chevron.right")
                        .font(.footnote.weight(.semibold))
                        .foregroundStyle(.tertiary)
                }
            }
            .frame(minHeight: 34)
        } header: {
            sectionTitle("Display")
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
                    Label(l10n.tr(.sessionClipboardSync, fallback: "Sync clipboard"), systemImage: "doc.on.clipboard")
                        .foregroundStyle(.primary)
                }
                .frame(minHeight: 34)
            }

            if viewModel.capabilities.filesAllowed {
                Button {
                    viewModel.requestSheetTransition(to: .fileTransfers)
                } label: {
                    HStack {
                        Label(l10n.tr(.sessionFilesAndBrowser, fallback: "Files & transfers"), systemImage: "folder")
                            .foregroundStyle(.primary)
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
                }
                .frame(minHeight: 34)
            }

            if viewModel.capabilities.remoteShellAllowed && viewModel.capabilities.isOwnerScope {
                Button {
                    viewModel.isShellDrawerPresented.toggle()
                    dismiss()
                } label: {
                    HStack {
                        Label(l10n.tr(.sessionRemoteShell, fallback: "Remote shell"), systemImage: "terminal")
                            .foregroundStyle(.primary)
                        Spacer()
                        Text(viewModel.isShellDrawerPresented ? "Open" : "Off")
                            .foregroundStyle(.secondary)
                    }
                }
                .frame(minHeight: 34)
            }

            if viewModel.capabilities.annotationsAllowed {
                Picker(selection: $viewModel.annotationMode) {
                    ForEach(AnnotationToolMode.allCases, id: \.self) { mode in
                        Text(mode.label).tag(mode)
                    }
                } label: {
                    Label("Annotations", systemImage: "pencil.tip.crop.circle")
                }
                .pickerStyle(.menu)
                .tint(.secondary)
                .frame(minHeight: 34)
            }

            if viewModel.capabilities.supportChatAllowed {
                Button {
                    viewModel.requestSheetTransition(to: .supportChat)
                } label: {
                    HStack {
                        Label("Support chat", systemImage: "bubble.left.and.bubble.right")
                            .foregroundStyle(.primary)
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
                }
                .frame(minHeight: 34)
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
                    Label("Privacy curtain", systemImage: viewModel.privacyCurtainActive ? "eye.slash.fill" : "eye.slash")
                }
                .frame(minHeight: 34)
            }

            if viewModel.capabilities.powerActionsAllowed && viewModel.capabilities.isOwnerScope {
                Button {
                    viewModel.requestSheetTransition(to: .remotePower)
                } label: {
                    HStack {
                        Label("Power options", systemImage: "power")
                            .foregroundStyle(.primary)
                        Spacer()
                        Image(systemName: "chevron.right")
                            .font(.footnote.weight(.semibold))
                            .foregroundStyle(.tertiary)
                    }
                }
                .frame(minHeight: 34)
            }
        } header: {
            sectionTitle("Tools")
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
                Label("Refresh screen", systemImage: "arrow.clockwise")
                    .foregroundStyle(.primary)
            }
            .frame(minHeight: 34)

            Button(role: .destructive) {
                dismiss()
                onDisconnect()
            } label: {
                Label("Disconnect", systemImage: "xmark.circle")
            }
            .frame(minHeight: 34)
        } footer: {
            Text("\(viewModel.host.endpointDisplay) · \(viewModel.capabilities.activeTransport.badge)")
                .font(.footnote)
                .foregroundStyle(.secondary)
        }
        .listRowBackground(VersyxTheme.groupedBackground)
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
