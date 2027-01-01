package digital.versyx.versyxdesk.vault

import digital.versyx.versyxdesk.FakeMobileCoreBridge
import digital.versyx.versyxdesk.core.BackupRestoreMode
import digital.versyx.versyxdesk.core.SavedTarget
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.ByteArrayInputStream
import java.security.GeneralSecurityException

class VaultCryptoAndBackupTest {

    @get:Rule
    val tempFolder = TemporaryFolder()

    @Test
    fun aesGcmEnvelopeRoundTripAndTamperDetection() {
        val crypto = SoftwareAesGcmCryptoEngine()
        val plaintext = "VXD-DEMO-SECRET-PAYLOAD".toByteArray(Charsets.UTF_8)
        val encrypted = crypto.encrypt(plaintext)
        val decrypted = crypto.decrypt(encrypted)
        assertEquals("VXD-DEMO-SECRET-PAYLOAD", decrypted.toString(Charsets.UTF_8))

        // Flip a ciphertext byte and confirm authentication tag fails cleanly.
        val tampered = encrypted.copyOf()
        tampered[tampered.lastIndex] = (tampered[tampered.lastIndex].toInt() xor 0xFF).toByte()
        var failed = false
        try {
            crypto.decrypt(tampered)
        } catch (_: GeneralSecurityException) {
            failed = true
        }
        assertTrue("Tampered vault blob must fail GCM authentication", failed)
    }

    @Test
    fun vaultStartsFailClosedAndSelectsApiAppropriateBiometricAuthenticators() {
        val bridge = FakeMobileCoreBridge()
        val manager = BiometricVaultManager(
            storageDir = tempFolder.newFolder("vault-fail-closed"),
            crypto = SoftwareAesGcmCryptoEngine(),
            defaultKeyDeckProvider = { bridge.defaultMobileKeyDeck() },
        )
        assertEquals(VaultLockState.Initializing, manager.snapshot.value.lockState)
        assertTrue(
            "Mutations must fail closed before initialize() loads persisted vault",
            manager.upsertTarget(SavedTarget(id = "pre", name = "Pre", hostname = "192.0.2.5")).isFailure,
        )

        val api28 = BiometricVaultManager.allowedAuthenticators(sdkInt = 28)
        val api30 = BiometricVaultManager.allowedAuthenticators(sdkInt = 30)
        assertEquals(
            androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_WEAK or
                androidx.biometric.BiometricManager.Authenticators.DEVICE_CREDENTIAL,
            api28,
        )
        assertEquals(
            androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_STRONG or
                androidx.biometric.BiometricManager.Authenticators.DEVICE_CREDENTIAL,
            api30,
        )
    }

    @Test
    fun lockVaultWipesInMemoryTargetsAndAutoLockTriggersAfterIdleWindow() {
        var nowMs = 1_000_000L
        val crypto = SoftwareAesGcmCryptoEngine()
        val bridge = FakeMobileCoreBridge()
        val manager = BiometricVaultManager(
            storageDir = tempFolder.newFolder("vault-auto-lock"),
            crypto = crypto,
            defaultKeyDeckProvider = { bridge.defaultMobileKeyDeck() },
            clockMs = { nowMs },
        )
        manager.initialize(requireBiometricUnlock = false)
        manager.upsertTarget(
            SavedTarget(
                id = "pc-1",
                name = "Work PC",
                hostname = "192.0.2.15",
                password = "VXD-DEMO-TOKEN",
            ),
        )
        assertEquals(1, manager.currentTargets().size)

        // Advance 6 minutes (> 5 min timeout) -> idle auto-lock wipes RAM secrets.
        nowMs += 6 * 60_000L
        val locked = manager.checkIdleAutoLock(timeoutMinutes = 5, biometricLockEnabled = true)
        assertTrue(locked)
        assertTrue(manager.snapshot.value.lockState is VaultLockState.Locked)
        assertTrue("Decrypted targets must be wiped from RAM on lock", manager.currentTargets().isEmpty())

        // Re-unlock decrypts persisted vault cleanly.
        assertTrue(manager.unlockAfterBiometricSuccess().isSuccess)
        assertEquals(1, manager.currentTargets().size)
        assertEquals("VXD-DEMO-TOKEN", manager.currentTargets().first().password)
    }

    @Test
    fun invalidatedKeyTransitionsToRecoveryStateAndAllowsReset() {
        val dir = tempFolder.newFolder("vault-invalidated")
        val crypto = SoftwareAesGcmCryptoEngine()
        val bridge = FakeMobileCoreBridge()
        val seed = BiometricVaultManager(dir, crypto, { bridge.defaultMobileKeyDeck() })
        seed.initialize(false)
        seed.upsertTarget(SavedTarget(id = "a", name = "A", hostname = "192.0.2.1"))

        val invalidatedCrypto = object : VaultCryptoEngine by crypto {
            var invalidated = true
            override fun decrypt(envelope: ByteArray, associatedData: ByteArray): ByteArray {
                if (invalidated) throw VaultKeyInvalidatedException("Biometrics changed")
                return crypto.decrypt(envelope, associatedData)
            }
            override fun resetKey() {
                invalidated = false
                crypto.resetKey()
            }
        }

        val reopened = BiometricVaultManager(dir, invalidatedCrypto, { bridge.defaultMobileKeyDeck() })
        reopened.initialize(false)
        assertTrue(reopened.snapshot.value.lockState is VaultLockState.KeyInvalidated)
        assertTrue(reopened.resetCorruptedOrInvalidatedVault().isSuccess)
        assertEquals(VaultLockState.Unlocked, reopened.snapshot.value.lockState)
    }

    @Test
    fun backupExportPreviewMergeAndReplaceRespectSizeCap() {
        val bridge = FakeMobileCoreBridge()
        val manager = BiometricVaultManager(
            storageDir = tempFolder.newFolder("vault-backup"),
            crypto = SoftwareAesGcmCryptoEngine(),
            defaultKeyDeckProvider = { bridge.defaultMobileKeyDeck() },
        )
        manager.initialize(false)
        val pc1 = SavedTarget(id = "pc-1", name = "Office", hostname = "192.0.2.10", password = "VXD-DEMO-A")
        val pc2 = SavedTarget(id = "pc-2", name = "Home", hostname = "198.51.100.20", password = "VXD-DEMO-B")
        manager.upsertTarget(pc1)
        val coordinator = BackupCoordinator(bridge, manager)

        val archiveBytes = coordinator.exportArchiveBytes(
            includeHostSecrets = true,
            passphrase = "demo-strong-passphrase-123",
        ).getOrThrow()

        // Mutate local vault, then preview and merge back.
        manager.upsertTarget(pc2)
        manager.deleteTarget("pc-1")
        assertEquals(listOf("pc-2"), manager.currentTargets().map { it.id })

        val preview = coordinator.previewImport(archiveBytes, "demo-strong-passphrase-123").getOrThrow()
        assertEquals(1, preview.hostsCount)
        assertTrue(preview.includesHostSecrets)

        coordinator.applyImport(preview, BackupRestoreMode.MERGE).getOrThrow()
        assertEquals(setOf("pc-1", "pc-2"), manager.currentTargets().map { it.id }.toSet())

        coordinator.applyImport(preview, BackupRestoreMode.REPLACE).getOrThrow()
        assertEquals(listOf("pc-1"), manager.currentTargets().map { it.id })

        // Verify wrong passphrase fails cleanly.
        assertFalse(coordinator.previewImport(archiveBytes, "wrong-passphrase-999").isSuccess)

        // Verify hard 16 MiB stream bound rejects oversized files before allocation.
        var threwOversized = false
        try {
            BackupCoordinator.readBoundedStream(ByteArrayInputStream(ByteArray(2048)), maxBytes = 1024)
        } catch (_: IllegalArgumentException) {
            threwOversized = true
        }
        assertTrue(threwOversized)
    }
}
