package digital.versyx.versyxdesk.companion

import digital.versyx.versyxdesk.FakeMobileCoreBridge
import digital.versyx.versyxdesk.core.CoreBridgeException
import digital.versyx.versyxdesk.core.ParsedVersyxUri
import digital.versyx.versyxdesk.ui.companion.CompanionConnectionState
import digital.versyx.versyxdesk.ui.companion.CompanionViewModel
import digital.versyx.versyxdesk.vault.BackupCoordinator
import digital.versyx.versyxdesk.vault.BiometricVaultManager
import digital.versyx.versyxdesk.vault.VaultCryptoEngine
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

@OptIn(ExperimentalCoroutinesApi::class)
class CompanionViewModelTest {

    @get:Rule
    val tempFolder = TemporaryFolder()

    private val testDispatcher = StandardTestDispatcher()

    private class PassthroughTestCrypto : VaultCryptoEngine {
        override fun encrypt(plaintext: ByteArray, associatedData: ByteArray): ByteArray = plaintext.copyOf()
        override fun decrypt(envelope: ByteArray, associatedData: ByteArray): ByteArray = envelope.copyOf()
        override fun resetKey() {}
    }

    @Before
    fun setUp() {
        Dispatchers.setMain(testDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    @Test
    fun pairingSealsTokenRedactsLogsExcludesFromBackupAndWipesOnVaultLock() = runTest(testDispatcher) {
        val bridge = FakeMobileCoreBridge()
        val vault = BiometricVaultManager(
            storageDir = tempFolder.newFolder("vault"),
            crypto = PassthroughTestCrypto(),
            defaultKeyDeckProvider = { bridge.defaultMobileKeyDeck() },
        )
        vault.initialize(requireBiometricUnlock = false)

        val vm = CompanionViewModel(bridge, vault, ioDispatcher = testDispatcher)
        advanceUntilIdle()

        val fp = "a".repeat(64)
        val demoToken = "VXDC-DEMO-ABCD-1234-EFGH-5678"
        val uri = "versyxdesk://companion?host=198.51.100.10&port=4686&fp=$fp&token=$demoToken&name=StudioPC"
        val parsed = bridge.parseVersyxUri(uri) as ParsedVersyxUri.Companion

        val saved = vm.pairFromUri(parsed.pairing).getOrThrow()
        advanceUntilIdle()
        assertFalse("Device token must NEVER appear in toString()", saved.toString().contains(demoToken))
        assertTrue(saved.toString().contains("[REDACTED]"))
        assertEquals(1, vault.currentCompanions().size)
        // Verify bare JSON arrays & objects from versyxdesk-mobile-core decode cleanly
        assertEquals(1, vm.uiState.value.threads.size)
        assertEquals("thr-1", vm.uiState.value.threads.first().id)
        assertEquals(1, vm.uiState.value.playbooks.size)
        assertEquals("pb-1", vm.uiState.value.playbooks.first().id)
        vm.openThread("thr-1")
        advanceUntilIdle()
        assertEquals("thr-1", vm.uiState.value.activeThread?.id)

        // Verify .vxdbackup export strictly excludes Companion Bridge tokens (`AGENTS.md` §4.11)
        val backup = BackupCoordinator(bridge, vault)
        val exportedBytes = backup.exportArchiveBytes(includeHostSecrets = true, passphrase = "CorrectHorseBatteryStaple99").getOrThrow()
        assertFalse(exportedBytes.toString(Charsets.UTF_8).contains(demoToken))

        // Inject live approval via WS event and verify Ghost Action Preview geometry parsing
        val approvalPayload = """
            {
              "approvals": [{
                "kind": "agent_step",
                "sessionId": "sess-1",
                "hostId": "host-1",
                "hostName": "StudioPC",
                "itemId": "step-99",
                "label": "Click Submit",
                "actionSummary": "Click (640, 360)",
                "desktopWidth": 1920,
                "desktopHeight": 1080,
                "action": {"type": "click", "x": 640, "y": 360}
              }]
            }
        """.trimIndent()
        vm.handleStreamEvent("approval_queue_update", approvalPayload)
        advanceUntilIdle()
        assertEquals(1, vm.uiState.value.pendingApprovals.size)
        val geom = vm.uiState.value.pendingApprovals.first().extractGhostGeometry()
        assertTrue(geom is GhostPreviewGeometry.Point)
        assertEquals(640, (geom as GhostPreviewGeometry.Point).x)

        // Fail-closed 423 / WS 4423 Desktop Vault Lock wipes all live state immediately from RAM
        vm.handleDesktopVaultLocked("Desktop Security Vault locked")
        assertEquals(CompanionConnectionState.DESKTOP_VAULT_LOCKED, vm.uiState.value.connectionState)
        assertTrue(vm.uiState.value.pendingApprovals.isEmpty())
        assertTrue(vm.uiState.value.approvalSnapshots.isEmpty())
        assertTrue(vm.uiState.value.threads.isEmpty())
        assertNotNull(vm.uiState.value.vaultLockedReason)

        // Reconnect and verify WS 4401 DeviceRevoked also wipes sensitive state and closes client cleanly
        bridge.nextCompanionHandle.closed = false
        vm.connectActiveBridge()
        advanceUntilIdle()
        assertNotNull(bridge.nextCompanionHandle.streamCallbacks)
        vm.handleStreamEvent("approval_queue_update", approvalPayload)
        advanceUntilIdle()
        assertEquals(1, vm.uiState.value.pendingApprovals.size)
        bridge.nextCompanionHandle.streamCallbacks!!.onDisconnected(4401, "Mobile device access revoked")
        advanceUntilIdle()
        assertEquals(CompanionConnectionState.IDLE, vm.uiState.value.connectionState)
        assertTrue(vm.uiState.value.pendingApprovals.isEmpty())
        assertTrue(vm.uiState.value.approvalSnapshots.isEmpty())
        assertTrue(bridge.nextCompanionHandle.closed)

        // Reconnect and verify REST 401 (AUTH_FAILED) also fails closed and wipes RAM immediately
        bridge.nextCompanionHandle.closed = false
        bridge.nextCompanionHandle.nextError = null
        vm.connectActiveBridge()
        advanceUntilIdle()
        assertEquals(1, vm.uiState.value.threads.size)
        bridge.nextCompanionHandle.nextError = CoreBridgeException(
            CoreBridgeException.Kind.AUTH_FAILED,
            "HTTP 401 device revoked",
        )
        vm.refreshAll()
        advanceUntilIdle()
        assertEquals(CompanionConnectionState.ERROR, vm.uiState.value.connectionState)
        assertTrue(vm.uiState.value.threads.isEmpty())
        assertTrue(vm.uiState.value.playbooks.isEmpty())
        assertTrue(vm.uiState.value.pendingApprovals.isEmpty())
        assertTrue(bridge.nextCompanionHandle.closed)

        // Verify confirmation-gated pairing draft flow & fingerprint-matched replacement at a new IP
        vm.receivePairingDraft(parsed.pairing)
        assertNotNull(vm.uiState.value.pendingPairing)
        vm.dismissPendingPairing()
        assertEquals(null, vm.uiState.value.pendingPairing)

        bridge.nextCompanionHandle.closed = false
        bridge.nextCompanionHandle.nextError = null
        val newIpUri = "versyxdesk://companion?host=198.51.100.99&port=4686&fp=$fp&token=VXDC-DEMO-NEW1-2222-3333-4444&name=StudioPC"
        val parsedNewIp = bridge.parseVersyxUri(newIpUri) as ParsedVersyxUri.Companion
        vm.receivePairingDraft(parsedNewIp.pairing)
        val replaced = vm.confirmPendingPairing()!!.getOrThrow()
        advanceUntilIdle()
        assertEquals(saved.id, replaced.id)
        assertEquals("198.51.100.99", replaced.host)
        assertEquals(1, vault.currentCompanions().size)

        vm.close()
    }
}
