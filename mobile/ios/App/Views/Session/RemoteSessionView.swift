import SwiftUI
import VersyxDeskLogic

/// Edge-to-edge remote desktop canvas hosting zero-copy Metal rendering, Trackpad/Direct Touch,
/// Floating Virtual Mouse, 3-Mode Keyboard Bar, compact edge-docked Session Menu, and state overlays.
struct RemoteSessionView: View {
    @Environment(\.scenePhase) private var scenePhase
    @StateObject private var viewModel: SessionViewModel
    let onDismiss: () -> Void

    init(
        spec: HostConnectionSpec,
        coreBridge: VersyxCoreBridgeProtocol,
        keyDeck: [ShortcutButtonModel],
        initialTouchMode: TouchInputMode,
        naturalScrolling: Bool,
        onDismiss: @escaping () -> Void
    ) {
        _viewModel = StateObject(
            wrappedValue: SessionViewModel(
                spec: spec,
                coreBridge: coreBridge,
                keyDeck: keyDeck,
                initialTouchMode: initialTouchMode,
                naturalScrolling: naturalScrolling
            )
        )
        self.onDismiss = onDismiss
    }

    var body: some View {
        GeometryReader { geo in
            ZStack {
                VersyxTheme.stage.ignoresSafeArea()

                // Zero-copy Metal viewport + raw touch / trackpad layer
                RemoteViewportCanvasView(viewModel: viewModel)
                    .ignoresSafeArea()

                // Top compact telemetry HUD (visible when connected or expanded)
                if viewModel.state.isConnected {
                    VStack(spacing: 0) {
                        HStack {
                            SessionTelemetryHUD(viewModel: viewModel)
                            Spacer()
                            if viewModel.capabilities.isViewOnly {
                                VersyxBadge(
                                    text: "VIEW-ONLY",
                                    tint: VersyxTheme.warningAmber,
                                    fill: VersyxTheme.warningAmber.opacity(0.16),
                                    border: VersyxTheme.warningAmber.opacity(0.45)
                                )
                            } else if viewModel.touchMode == .directTouch {
                                Button {
                                    viewModel.viewportPanZoomMode.toggle()
                                } label: {
                                    VersyxBadge(
                                        text: viewModel.viewportPanZoomMode ? "PAN/ZOOM" : "TOUCH",
                                        tint: viewModel.viewportPanZoomMode ? VersyxTheme.warningAmber : VersyxTheme.textSecondary,
                                        fill: VersyxTheme.surface.opacity(0.86),
                                        border: viewModel.viewportPanZoomMode ? VersyxTheme.warningAmber : VersyxTheme.hairline
                                    )
                                }
                                .buttonStyle(.plain)
                            }
                        }
                        .padding(.horizontal, 12)
                        .padding(.top, max(8, geo.safeAreaInsets.top + 4))
                        Spacer()
                    }
                    .ignoresSafeArea(edges: .top)
                }

                // Floating Virtual Mouse + right-edge scroll strip
                if viewModel.state.isConnected && viewModel.showVirtualMouse {
                    FloatingVirtualMouseOverlay(
                        viewModel: viewModel,
                        containerSize: geo.size,
                        safeAreaInsets: geo.safeAreaInsets
                    )
                }

                // Draggable edge-docked session menu handle & floating action dock
                SessionMenuHandle(
                    viewModel: viewModel,
                    containerSize: geo.size,
                    safeAreaInsets: geo.safeAreaInsets,
                    onDisconnect: {
                        viewModel.disconnect()
                        onDismiss()
                    }
                )

                // Connecting / Knock-to-Connect / Reconnecting / Disconnected overlays
                if !viewModel.state.isConnected {
                    SessionStateOverlay(
                        host: viewModel.host,
                        state: viewModel.state,
                        isTlsPinMismatch: viewModel.isTlsPinMismatch,
                        onRetryNow: { viewModel.reconnectNow() },
                        onClose: {
                            viewModel.disconnect()
                            onDismiss()
                        }
                    )
                }

                // Bottom-docked 3-Mode Keyboard Bar (`Input` | `Shortcuts` | `PC Keys`)
                if let kbMode = viewModel.keyboardBarMode, viewModel.state.isConnected {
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
        .onAppear {
            viewModel.start()
        }
        .onDisappear {
            viewModel.disconnect()
        }
        .onChange(of: scenePhase) { _, phase in
            viewModel.handleScenePhase(active: phase == .active)
        }
    }
}
