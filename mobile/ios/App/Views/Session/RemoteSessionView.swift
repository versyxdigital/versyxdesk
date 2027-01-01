import SwiftUI
import VersyxDeskLogic

/// Edge-to-edge remote desktop canvas hosting zero-copy Metal rendering, Trackpad/Direct Touch,
/// Apple Pencil / Hardware KBM / Gamepad bridges, Gaming Keymap HUD & Editor, Floating Virtual Mouse,
/// 3-Mode Keyboard Bar, ConPTY Remote Shell Drawer, Laser/Freehand Annotations, Display Keep/Revert
/// countdown banner, compact edge-docked Session Menu, and Power-User sheets.
struct RemoteSessionView: View {
    @Environment(\.scenePhase) private var scenePhase
    @EnvironmentObject private var l10n: LocalizationStore
    @EnvironmentObject private var vault: VaultCoordinator

    @StateObject private var viewModel: SessionViewModel
    @Binding var pendingShareBatchId: String?
    let onDismiss: () -> Void
    #if DEBUG
    private let showcaseControlsDetent: PresentationDetent
    private let onShowcaseViewModelReady: ((SessionViewModel) -> Void)?
    #endif

    init(
        spec: HostConnectionSpec,
        coreBridge: VersyxCoreBridgeProtocol,
        keymapStore: KeymapProfileStore,
        shareInbox: ShareInboxService,
        keyDeck: [ShortcutButtonModel],
        initialTouchMode: TouchInputMode,
        naturalScrolling: Bool,
        autoSyncClipboard: Bool,
        controllerFallbackToKeymap: Bool,
        pendingShareBatchId: Binding<String?>,
        onDismiss: @escaping () -> Void
    ) {
        _viewModel = StateObject(
            wrappedValue: SessionViewModel(
                spec: spec,
                coreBridge: coreBridge,
                keymapStore: keymapStore,
                shareInbox: shareInbox,
                keyDeck: keyDeck,
                initialTouchMode: initialTouchMode,
                naturalScrolling: naturalScrolling,
                autoSyncClipboard: autoSyncClipboard,
                controllerFallbackToKeymap: controllerFallbackToKeymap
            )
        )
        self._pendingShareBatchId = pendingShareBatchId
        self.onDismiss = onDismiss
        #if DEBUG
        self.showcaseControlsDetent = .medium
        self.onShowcaseViewModelReady = nil
        #endif
    }

    #if DEBUG
    init(
        spec: HostConnectionSpec,
        coreBridge: VersyxCoreBridgeProtocol,
        keymapStore: KeymapProfileStore,
        shareInbox: ShareInboxService,
        keyDeck: [ShortcutButtonModel],
        initialTouchMode: TouchInputMode,
        naturalScrolling: Bool,
        autoSyncClipboard: Bool,
        controllerFallbackToKeymap: Bool,
        pendingShareBatchId: Binding<String?>,
        showcaseControlsDetent: PresentationDetent,
        onShowcaseViewModelReady: @escaping (SessionViewModel) -> Void,
        onDismiss: @escaping () -> Void
    ) {
        let vm = SessionViewModel(
            spec: spec,
            coreBridge: coreBridge,
            keymapStore: keymapStore,
            shareInbox: shareInbox,
            keyDeck: keyDeck,
            initialTouchMode: initialTouchMode,
            naturalScrolling: naturalScrolling,
            autoSyncClipboard: autoSyncClipboard,
            controllerFallbackToKeymap: controllerFallbackToKeymap
        )
        vm.isScreenshotShowcaseMode = true
        _viewModel = StateObject(wrappedValue: vm)
        self._pendingShareBatchId = pendingShareBatchId
        self.onDismiss = onDismiss
        self.showcaseControlsDetent = showcaseControlsDetent
        self.onShowcaseViewModelReady = onShowcaseViewModelReady
    }
    #endif

    var body: some View {
        GeometryReader { geo in
            ZStack {
                VersyxTheme.stage.ignoresSafeArea()

                // Zero-copy Metal viewport + raw touch / pencil / hardware KBM / pointer-lock layer
                RemoteViewportCanvasView(viewModel: viewModel)
                    .ignoresSafeArea()

                // Live Gaming Keymap HUD (playable)
                if viewModel.state.isConnected,
                   viewModel.isKeymapOverlayEnabled,
                   !viewModel.isKeymapEditMode,
                   !viewModel.capabilities.isViewOnly,
                   let profile = viewModel.keymapStore.activeProfile {
                    GamingKeymapOverlayView(profile: profile, viewModel: viewModel)
                }

                // Live Laser & Freehand Annotation overlay
                if viewModel.state.isConnected && viewModel.annotationMode != .off {
                    AnnotationOverlayView(viewModel: viewModel)
                }

                // Top compact telemetry HUD, status badges, unified controls/disconnect buttons,
                // and Display Revert countdown banner
                if viewModel.state.isConnected {
                    VStack(spacing: 8) {
                        HStack(alignment: .center, spacing: 8) {
                            SessionTelemetryHUD(
                                viewModel: viewModel,
                                telemetryStore: viewModel.telemetryStore
                            )
                            Spacer(minLength: 6)
                            if !viewModel.isKeymapEditMode {
                                SessionTopControlsCluster(
                                    viewModel: viewModel,
                                    onDisconnect: {
                                        viewModel.disconnect()
                                        onDismiss()
                                    }
                                )
                            }
                        }

                        if hasActiveStatusBadges {
                            HStack(spacing: 5) {
                                topRightStatusBadges
                                Spacer()
                            }
                        }

                        if let revertSecs = viewModel.displayRevertCountdownSeconds {
                            DisplayRevertBanner(
                                remainingSeconds: revertSecs,
                                onKeep: { Task { await viewModel.confirmDisplayModeChange() } },
                                onRevert: { Task { await viewModel.restoreDisplayMode() } }
                            )
                            .transition(.move(edge: .top).combined(with: .opacity))
                        }

                        if let banner = viewModel.statusBanner {
                            HStack(spacing: 6) {
                                Text(banner)
                                    .font(VersyxTheme.mono(11))
                                    .foregroundStyle(VersyxTheme.textPrimary)
                                    .lineLimit(2)
                                Button {
                                    viewModel.statusBanner = nil
                                } label: {
                                    Image(systemName: "xmark")
                                        .font(.system(size: 10, weight: .bold))
                                        .foregroundStyle(VersyxTheme.textSecondary)
                                }
                                .buttonStyle(.plain)
                            }
                            .padding(.horizontal, 10)
                            .padding(.vertical, 6)
                            .background(Capsule().fill(VersyxTheme.elevated.opacity(0.95)))
                            .overlay(Capsule().stroke(VersyxTheme.hairlineStrong, lineWidth: 1))
                        }

                        Spacer()
                    }
                    .padding(.horizontal, 12)
                    .padding(.top, max(8, geo.safeAreaInsets.top + 4))
                    .ignoresSafeArea(edges: .top)
                }

                // Floating Virtual Mouse + right-edge scroll strip
                if viewModel.state.isConnected && viewModel.showVirtualMouse && !viewModel.isKeymapEditMode {
                    FloatingVirtualMouseOverlay(
                        viewModel: viewModel,
                        containerSize: geo.size,
                        safeAreaInsets: geo.safeAreaInsets
                    )
                }

                // Interactive Keymap Layout Editor overlay
                if viewModel.state.isConnected,
                   viewModel.isKeymapEditMode,
                   let profile = viewModel.keymapStore.activeProfile {
                    KeymapEditorOverlayView(
                        viewModel: viewModel,
                        keymapStore: viewModel.keymapStore,
                        profile: profile
                    )
                }

                // Connecting / Knock-to-Connect / Reconnecting / Disconnected overlays
                if !viewModel.state.isConnected {
                    SessionStateOverlay(
                        host: viewModel.host,
                        state: viewModel.state,
                        knockRemainingSeconds: viewModel.knockRemainingSeconds,
                        isTlsPinMismatch: viewModel.isTlsPinMismatch,
                        onRetryNow: { viewModel.reconnectNow() },
                        onClose: {
                            viewModel.disconnect()
                            onDismiss()
                        }
                    )
                }

                // Edge-to-edge full-width bottom-docked ConPTY Remote Shell Drawer
                if viewModel.isShellDrawerPresented && viewModel.state.isConnected {
                    VStack(spacing: 0) {
                        Spacer()
                        RemoteShellDrawer(
                            viewModel: viewModel,
                            bottomSafeArea: geo.safeAreaInsets.bottom
                        )
                    }
                    .ignoresSafeArea(.container, edges: .bottom)
                    .transition(.move(edge: .bottom).combined(with: .opacity))
                }

                // Bottom-docked 3-Mode Keyboard Bar (`Input` | `Shortcuts` | `PC Keys`)
                if let kbMode = viewModel.keyboardBarMode, viewModel.state.isConnected, !viewModel.isShellDrawerPresented {
                    VStack(spacing: 0) {
                        Spacer()
                        MobileKeyboardBar(
                            viewModel: viewModel,
                            mode: kbMode,
                            containerHeight: geo.size.height
                        )
                    }
                }
            }
        }
        .statusBarHidden(true)
        .persistentSystemOverlays(.hidden)
        .sheet(item: $viewModel.activeSheet, onDismiss: {
            viewModel.consumePendingNextSheet()
        }) { sheet in
            switch sheet {
            case .controls:
                #if DEBUG
                SessionControlsSheet(
                    viewModel: viewModel,
                    initialDetent: showcaseControlsDetent,
                    onDisconnect: {
                        viewModel.disconnect()
                        onDismiss()
                    }
                )
                .environmentObject(l10n)
                .environmentObject(vault)
                .environment(\.locale, l10n.swiftUILocale)
                #else
                SessionControlsSheet(
                    viewModel: viewModel,
                    onDisconnect: {
                        viewModel.disconnect()
                        onDismiss()
                    }
                )
                .environmentObject(l10n)
                .environmentObject(vault)
                .environment(\.locale, l10n.swiftUILocale)
                #endif
            case .displaySettings:
                DisplaySettingsSheet(viewModel: viewModel)
                    .environmentObject(l10n)
                    .environmentObject(vault)
                    .environment(\.locale, l10n.swiftUILocale)
            case .fileTransfers:
                FileTransferSheet(viewModel: viewModel)
                    .environmentObject(l10n)
                    .environmentObject(vault)
                    .environment(\.locale, l10n.swiftUILocale)
            case .remoteFileBrowser:
                RemoteFileBrowserSheet(viewModel: viewModel)
                    .environmentObject(l10n)
                    .environmentObject(vault)
                    .environment(\.locale, l10n.swiftUILocale)
            case .supportChat:
                SupportChatSheet(viewModel: viewModel)
                    .environmentObject(l10n)
                    .environmentObject(vault)
                    .environment(\.locale, l10n.swiftUILocale)
            case .remotePower:
                RemotePowerSheet(viewModel: viewModel)
                    .environmentObject(l10n)
                    .environmentObject(vault)
                    .environment(\.locale, l10n.swiftUILocale)
            }
        }
        .onAppear {
            viewModel.start()
            #if DEBUG
            onShowcaseViewModelReady?(viewModel)
            #endif
        }
        .onDisappear {
            viewModel.disconnect()
        }
        .onChange(of: viewModel.state) { _, next in
            if next.isConnected, let batchId = pendingShareBatchId {
                pendingShareBatchId = nil
                viewModel.uploadShareInboxBatch(batchId: batchId)
            }
        }
        .onChange(of: pendingShareBatchId) { _, batchId in
            if viewModel.state.isConnected, let batchId {
                pendingShareBatchId = nil
                viewModel.uploadShareInboxBatch(batchId: batchId)
            }
        }
        .onChange(of: scenePhase) { _, phase in
            viewModel.handleScenePhase(active: phase == .active, vaultLocked: vault.isLocked)
        }
        .onChange(of: vault.isLocked) { _, locked in
            if locked {
                viewModel.activeSheet = nil
                viewModel.closeRemoteShell()
                viewModel.setKeymapEditMode(false)
            }
        }
    }

    private var hasActiveStatusBadges: Bool {
        viewModel.privacyCurtainActive
            || viewModel.isPointerLocked
            || !viewModel.connectedControllers.isEmpty
            || viewModel.stylusDetected
            || (viewModel.capabilities.tokenRole?.isRestricted == true)
            || viewModel.touchMode == .directTouch
    }

    @ViewBuilder
    private var topRightStatusBadges: some View {
        HStack(spacing: 5) {
            if viewModel.privacyCurtainActive {
                VersyxBadge(
                    text: l10n.tr(.sessionBadgeCurtainOn, fallback: "CURTAIN ON"),
                    tint: VersyxTheme.warningAmber,
                    fill: VersyxTheme.warningAmber.opacity(0.18),
                    border: VersyxTheme.warningAmber.opacity(0.55)
                )
            }

            if viewModel.isPointerLocked {
                Button {
                    viewModel.togglePointerLock()
                } label: {
                    VersyxBadge(
                        text: l10n.tr(.inputPointerCaptured, fallback: "Pointer Locked"),
                        tint: VersyxTheme.liveGreen,
                        fill: VersyxTheme.liveGreen.opacity(0.16),
                        border: VersyxTheme.liveGreen.opacity(0.5)
                    )
                }
                .buttonStyle(.plain)
            }

            if !viewModel.connectedControllers.isEmpty {
                VersyxBadge(
                    text: "PAD ×\(viewModel.connectedControllers.count)",
                    tint: VersyxTheme.liveGreen,
                    fill: VersyxTheme.surface.opacity(0.86),
                    border: VersyxTheme.liveGreen.opacity(0.45)
                )
            }

            if viewModel.stylusDetected {
                VersyxBadge(
                    text: viewModel.pencilEraserActive
                        ? l10n.tr(.sessionBadgeEraser, fallback: "ERASER")
                        : l10n.tr(.peripheralsStylusConnected, fallback: "Stylus"),
                    tint: VersyxTheme.textPrimary,
                    fill: VersyxTheme.surface.opacity(0.86),
                    border: VersyxTheme.hairlineStrong
                )
            }

            if let role = viewModel.capabilities.tokenRole, role.isRestricted {
                VersyxBadge(
                    text: viewModel.capabilities.isViewOnly
                        ? l10n.tr(.inputViewOnlyBanner, fallback: role.displayBadge.uppercased())
                        : role.displayBadge.uppercased(),
                    tint: VersyxTheme.warningAmber,
                    fill: VersyxTheme.warningAmber.opacity(0.16),
                    border: VersyxTheme.warningAmber.opacity(0.45)
                )
            } else if viewModel.touchMode == .directTouch {
                Button {
                    viewModel.viewportPanZoomMode.toggle()
                } label: {
                    VersyxBadge(
                        text: viewModel.viewportPanZoomMode
                            ? l10n.tr(.sessionBadgePanZoom, fallback: "PAN/ZOOM")
                            : l10n.tr(.sessionBadgeTouch, fallback: "TOUCH"),
                        tint: viewModel.viewportPanZoomMode ? VersyxTheme.warningAmber : VersyxTheme.textSecondary,
                        fill: VersyxTheme.surface.opacity(0.86),
                        border: viewModel.viewportPanZoomMode ? VersyxTheme.warningAmber : VersyxTheme.hairline
                    )
                }
                .buttonStyle(.plain)
            }
        }
    }
}
