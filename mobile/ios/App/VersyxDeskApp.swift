import SwiftUI
import VersyxDeskLogic

@main
struct VersyxDeskApp: App {
    @Environment(\.scenePhase) private var scenePhase

    private let coreBridge: UniFfiCoreBridge
    @StateObject private var vault: VaultCoordinator
    @StateObject private var store: MissionControlStore
    @State private var activeSession: ActiveSessionLaunch?

    init() {
        let bridge = UniFfiCoreBridge()
        _ = bridge.initializeCore()

        let resolvedLocale = bridge.resolveOsLocale(Locale.preferredLanguages.first ?? "en")
        L10n.shared.configure(
            localeBcp47: resolvedLocale,
            lookup: { locale, key in bridge.translate(localeBcp47: locale, key: key) },
            formatLookup: { locale, key, args in bridge.translateFormatted(localeBcp47: locale, key: key, args: args) }
        )

        let keychain = KeychainVaultStore()
        let biometrics = BiometricAuthService()
        let storage = CatalogFileStorage()
        let vaultCoord = VaultCoordinator(keychain: keychain, biometricAuth: biometrics, coreBridge: bridge)
        let mcStore = MissionControlStore(catalogStorage: storage, coreBridge: bridge, vault: vaultCoord)

        self.coreBridge = bridge
        _vault = StateObject(wrappedValue: vaultCoord)
        _store = StateObject(wrappedValue: mcStore)
    }

    var body: some Scene {
        WindowGroup {
            ZStack {
                MissionControlView(
                    store: store,
                    coreBridge: coreBridge,
                    activeSession: $activeSession
                )
                .allowsHitTesting(activeSession == nil && !vault.isLocked && !vault.isAppPrivacyVeilActive)

                // Render RemoteSessionView inside the root ZStack (NOT .fullScreenCover) so
                // VaultLockOverlayView always sits cleanly above live desktop frames during both
                // App Switcher privacy snapshots and background Vault lock (`disconnectOnLock == false`).
                if let launch = activeSession {
                    RemoteSessionView(
                        spec: launch.spec,
                        coreBridge: coreBridge,
                        keyDeck: store.effectiveKeyDeck,
                        initialTouchMode: store.preferredTouchMode,
                        naturalScrolling: store.naturalScrolling,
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
            .preferredColorScheme(.dark)
            .tint(VersyxTheme.textPrimary)
            .onAppear {
                vault.onVaultLockedDisconnectRequested = {
                    activeSession = nil
                }
            }
            .onOpenURL { url in
                guard url.scheme?.lowercased() == "versyxdesk" else { return }
                _ = store.handleIncomingPairingString(url.absoluteString)
            }
            .onChange(of: scenePhase) { _, newPhase in
                vault.handleScenePhase(
                    active: newPhase == .active,
                    background: newPhase == .background
                )
            }
        }
    }
}
