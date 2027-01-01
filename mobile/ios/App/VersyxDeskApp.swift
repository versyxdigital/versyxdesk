import SwiftUI
import VersyxDeskLogic

private enum RootShellTab: Hashable {
    case targets
    case companion
}

@main
struct VersyxDeskApp: App {
    #if DEBUG
    private let screenshotConfig: ScreenshotShowcaseConfig? = ScreenshotShowcaseConfig.fromProcessArguments()
    #endif

    var body: some Scene {
        WindowGroup {
            #if DEBUG
            if let screenshotConfig {
                ScreenshotShowcaseRootView(config: screenshotConfig)
            } else {
                LiveVersyxDeskRootView()
            }
            #else
            LiveVersyxDeskRootView()
            #endif
        }
    }
}

@MainActor
private final class LiveAppContainer: ObservableObject {
    let coreBridge: UniFfiCoreBridge
    let shareInbox: ShareInboxService
    let notificationService: CompanionNotificationService
    let vault: VaultCoordinator
    let store: MissionControlStore
    let l10n: LocalizationStore
    let keymapStore: KeymapProfileStore
    let companionStore: CompanionStore

    init() {
        let bridge = UniFfiCoreBridge()
        _ = bridge.initializeCore()

        let keychain = KeychainVaultStore()
        let biometrics = BiometricAuthService()
        let catalogStorage = CatalogFileStorage()
        let keymapStorage = KeymapFileStorage()
        let shareSvc = ShareInboxService()
        shareSvc.pruneStaleBatches()

        let notifSvc = CompanionNotificationService()
        notifSvc.configureCategories()

        let vaultCoord = VaultCoordinator(keychain: keychain, biometricAuth: biometrics, coreBridge: bridge)
        let mcStore = MissionControlStore(catalogStorage: catalogStorage, coreBridge: bridge, vault: vaultCoord)
        let locStore = LocalizationStore(coreBridge: bridge, initialSavedLanguage: mcStore.uiLanguageBcp47)
        let kmStore = KeymapProfileStore(storage: keymapStorage, coreBridge: bridge)
        let compStore = CompanionStore(coreBridge: bridge, vault: vaultCoord, initialCompanions: mcStore.companions)

        self.coreBridge = bridge
        self.shareInbox = shareSvc
        self.notificationService = notifSvc
        self.vault = vaultCoord
        self.store = mcStore
        self.l10n = locStore
        self.keymapStore = kmStore
        self.companionStore = compStore
    }
}

@MainActor
private struct LiveVersyxDeskRootView: View {
    @StateObject private var container = LiveAppContainer()

    var body: some View {
        LiveVersyxDeskContentView(
            coreBridge: container.coreBridge,
            shareInbox: container.shareInbox,
            notificationService: container.notificationService,
            vault: container.vault,
            store: container.store,
            l10n: container.l10n,
            keymapStore: container.keymapStore,
            companionStore: container.companionStore
        )
    }
}

@MainActor
private struct LiveVersyxDeskContentView: View {
    @Environment(\.scenePhase) private var scenePhase

    let coreBridge: UniFfiCoreBridge
    let shareInbox: ShareInboxService
    let notificationService: CompanionNotificationService
    @ObservedObject var vault: VaultCoordinator
    @ObservedObject var store: MissionControlStore
    @ObservedObject var l10n: LocalizationStore
    @ObservedObject var keymapStore: KeymapProfileStore
    @ObservedObject var companionStore: CompanionStore
    @State private var selectedTab: RootShellTab = .targets
    @State private var activeSession: ActiveSessionLaunch?
    @State private var showRootQRScanner: Bool = false
    @State private var qrScanOriginTab: RootShellTab = .targets
    @State private var pendingScannedQrPayload: String?
    @State private var pendingLockedDeepLinkUrl: URL?

    var body: some View {
        ZStack {
                TabView(selection: $selectedTab) {
                    MissionControlView(
                        store: store,
                        coreBridge: coreBridge,
                        activeSession: $activeSession,
                        shareInbox: shareInbox,
                        onOpenQRScanner: {
                            qrScanOriginTab = .targets
                            showRootQRScanner = true
                        }
                    )
                    .tabItem {
                        Label(l10n.tr(.navMissionControl, fallback: "Targets"), systemImage: "desktopcomputer")
                    }
                    .tag(RootShellTab.targets)

                    CompanionHomeView(
                        companionStore: companionStore,
                        missionStore: store,
                        coreBridge: coreBridge,
                        onScanQR: {
                            qrScanOriginTab = .companion
                            showRootQRScanner = true
                        }
                    )
                    .tabItem {
                        Label(l10n.tr(.navCompanion, fallback: "AI Co-Pilot"), systemImage: "sparkles")
                    }
                    .badge(companionStore.pendingApprovalCount)
                    .tag(RootShellTab.companion)
                }
                .allowsHitTesting(activeSession == nil && !vault.isLocked && !vault.isAppPrivacyVeilActive)

                // Render RemoteSessionView inside the root ZStack (NOT .fullScreenCover) so
                // VaultLockOverlayView always sits cleanly above live desktop frames during both
                // App Switcher privacy snapshots and background Vault lock (`disconnectOnLock == false`).
                if let launch = activeSession {
                    RemoteSessionView(
                        spec: launch.spec,
                        coreBridge: coreBridge,
                        keymapStore: keymapStore,
                        shareInbox: shareInbox,
                        keyDeck: store.effectiveKeyDeck,
                        initialTouchMode: store.preferredTouchMode,
                        naturalScrolling: store.naturalScrolling,
                        autoSyncClipboard: store.autoSyncClipboard,
                        controllerFallbackToKeymap: store.controllerFallbackToKeymap,
                        pendingShareBatchId: $store.pendingShareBatchId,
                        onDismiss: {
                            activeSession = nil
                        }
                    )
                    .id(launch.id)
                    .allowsHitTesting(!vault.isLocked && !vault.isAppPrivacyVeilActive)
                    .transition(.opacity)
                    .zIndex(50)
                }

                // Face ID / Touch ID lock gate and App Switcher monochrome privacy veil
                if vault.isLocked || vault.isAppPrivacyVeilActive {
                    VaultLockOverlayView(
                        vault: vault,
                        showUnlockPrompt: vault.isLocked && scenePhase == .active
                    )
                    .transition(.opacity)
                    .zIndex(100)
                }
            }
            .environmentObject(l10n)
            .environmentObject(vault)
            .environment(\.locale, l10n.swiftUILocale)
            .preferredColorScheme(.dark)
            .sheet(isPresented: $showRootQRScanner, onDismiss: {
                let originTab = qrScanOriginTab
                if let payload = pendingScannedQrPayload {
                    pendingScannedQrPayload = nil
                    if store.handleIncomingPairingString(payload), store.pendingHostPairing != nil {
                        selectedTab = .targets
                        if originTab == .companion && store.toast?.tone != .warning {
                            store.showToast(
                                l10n.tr(
                                    .hostsQrHostInCopilotToast,
                                    fallback: "That's a Windows Host QR code, so it opened in Mission Control. To set up AI Co-Pilot, scan the Mobile Companion QR code in the VersyxDesk desktop app (Security Vault → Mobile Companion)."
                                ),
                                tone: .info
                            )
                        }
                    }
                }
            }) {
                QRScannerSheet { payload in
                    pendingScannedQrPayload = payload
                }
                .environmentObject(l10n)
                .environment(\.locale, l10n.swiftUILocale)
                .overlay {
                    if vault.isLocked || vault.isAppPrivacyVeilActive {
                        VaultLockOverlayView(vault: vault, showUnlockPrompt: false)
                            .environmentObject(l10n)
                            .environment(\.locale, l10n.swiftUILocale)
                    }
                }
            }
            .onAppear {
                wireCallbacks()
                scanShareInboxIfReady()
            }
            .onOpenURL { url in
                guard url.scheme?.lowercased() == "versyxdesk" else { return }
                if vault.isLocked {
                    pendingLockedDeepLinkUrl = url
                    return
                }
                if store.handleIncomingUrl(url), store.pendingHostPairing != nil {
                    selectedTab = .targets
                }
            }
            .onChange(of: scenePhase) { _, newPhase in
                vault.handleScenePhase(
                    active: newPhase == .active,
                    background: newPhase == .background
                )
                if newPhase == .active {
                    l10n.refreshSystemLocaleIfFollowingSystem()
                    scanShareInboxIfReady()
                }
            }
            .onChange(of: vault.isLocked) { _, locked in
                if locked {
                    showRootQRScanner = false
                    pendingScannedQrPayload = nil
                    store.clearPendingPairingsOnLock()
                } else if let deferred = pendingLockedDeepLinkUrl {
                    pendingLockedDeepLinkUrl = nil
                    if store.handleIncomingUrl(deferred), store.pendingHostPairing != nil {
                        selectedTab = .targets
                    }
                }
            }
    }

    private func scanShareInboxIfReady() {
        shareInbox.pruneStaleBatches()
        guard store.pendingShareBatchId == nil else { return }
        if let latest = shareInbox.listPendingBatchIds().first {
            store.pendingShareBatchId = latest
        }
    }

    private func wireCallbacks() {
        vault.onVaultLockedDisconnectRequested = {
            activeSession = nil
        }
        vault.onVaultLockedCompanionWipeRequested = {
            store.clearPendingPairingsOnLock()
            companionStore.handleLocalVaultLocked()
            notificationService.clearDeliveredNotifications()
        }
        store.onCompanionPairingReceived = { draft in
            companionStore.receivePairingDraft(draft)
            selectedTab = .companion
        }
        store.onLanguageChanged = { saved in
            l10n.applyLanguageSelection(saved)
        }
        companionStore.onCompanionsChanged = { updated in
            store.updateCompanions(updated)
        }
        companionStore.onNewPendingApproval = { approval in
            let title = l10n.tr(.companionNotifApprovalTitle, fallback: "AI Approval Required")
            Task {
                if await notificationService.requestAuthorizationIfNeeded() {
                    notificationService.postApprovalAlert(approval: approval, title: title)
                }
            }
        }
        companionStore.onNewWatcherAlert = { alert in
            let title = l10n.tr(.companionNotifWatcherTitle, fallback: "Region Watcher Alert")
            Task {
                if await notificationService.requestAuthorizationIfNeeded() {
                    notificationService.postWatcherAlert(alert: alert, title: title)
                }
            }
        }
        notificationService.onNotificationTapped = {
            selectedTab = .companion
        }
    }
}
