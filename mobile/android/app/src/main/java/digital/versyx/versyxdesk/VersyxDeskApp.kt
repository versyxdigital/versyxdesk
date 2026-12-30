package digital.versyx.versyxdesk

import android.app.Application
import digital.versyx.versyxdesk.core.AppPreferencesStore
import digital.versyx.versyxdesk.core.L10n
import digital.versyx.versyxdesk.core.MobileCoreBridge
import digital.versyx.versyxdesk.core.UniFfiMobileCoreBridge
import digital.versyx.versyxdesk.discovery.NsdHostDiscovery
import digital.versyx.versyxdesk.keymap.KeymapProfileStore
import digital.versyx.versyxdesk.notifications.CompanionNotificationManager
import digital.versyx.versyxdesk.vault.AndroidKeystoreCrypto
import digital.versyx.versyxdesk.vault.BackupCoordinator
import digital.versyx.versyxdesk.vault.BiometricVaultManager

class VersyxDeskApp : Application() {
    lateinit var coreBridge: MobileCoreBridge
        private set
    lateinit var preferencesStore: AppPreferencesStore
        private set
    lateinit var vaultManager: BiometricVaultManager
        private set
    lateinit var backupCoordinator: BackupCoordinator
        private set
    lateinit var nsdHostDiscovery: NsdHostDiscovery
        private set
    lateinit var keymapProfileStore: KeymapProfileStore
        private set
    lateinit var companionNotificationManager: CompanionNotificationManager
        private set

    override fun onCreate() {
        super.onCreate()
        coreBridge = UniFfiMobileCoreBridge()
        runCatching { coreBridge.initCore() }
        L10n.configure(coreBridge)

        preferencesStore = AppPreferencesStore(this)
        vaultManager = BiometricVaultManager(
            storageDir = filesDir,
            crypto = AndroidKeystoreCrypto(),
            defaultKeyDeckProvider = {
                runCatching { coreBridge.defaultMobileKeyDeck() }.getOrDefault(emptyList())
            },
        )
        backupCoordinator = BackupCoordinator(coreBridge, vaultManager)
        nsdHostDiscovery = NsdHostDiscovery(this, coreBridge)
        keymapProfileStore = KeymapProfileStore(filesDir, coreBridge)
        companionNotificationManager = CompanionNotificationManager(this)
    }
}
