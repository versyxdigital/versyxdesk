package digital.versyx.versyxdesk.vault

import android.content.Context
import android.os.Build
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricPrompt
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import digital.versyx.versyxdesk.core.BackupImportData
import digital.versyx.versyxdesk.core.BackupRestoreMode
import digital.versyx.versyxdesk.core.CustomShortcutButton
import digital.versyx.versyxdesk.core.SavedCompanionBridge
import digital.versyx.versyxdesk.core.SavedTarget
import digital.versyx.versyxdesk.core.VaultPayload
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.serialization.json.Json
import java.io.File
import java.io.FileOutputStream
import java.util.Arrays

sealed class VaultLockState {
    /** Fail-closed startup state until [BiometricVaultManager.initialize] loads policy and storage. */
    data object Initializing : VaultLockState()
    data object Unlocked : VaultLockState()
    data class Locked(val reason: String? = null) : VaultLockState()
    data class KeyInvalidated(val message: String) : VaultLockState()
}

data class VaultSnapshot(
    val lockState: VaultLockState = VaultLockState.Initializing,
    val targets: List<SavedTarget> = emptyList(),
    val keyDeck: List<CustomShortcutButton> = emptyList(),
    val companions: List<SavedCompanionBridge> = emptyList(),
    val uiLanguage: String? = null,
)

/**
 * Hardware-backed encrypted local Vault storing saved Windows targets, access tokens, RDP/VNC
 * credentials, SSH Jump Host PEM keys, paired Mobile AI Co-Pilot Companion Bridges, and synced
 * Custom Key Deck chords inside private app storage (`vault.vxdenc`). Starts fail-closed
 * ([VaultLockState.Initializing]) and wipes all decrypted state (including Companion tokens)
 * from RAM immediately upon locking. Companion Bridge tokens are strictly excluded from
 * `.vxdbackup` import/export (`AGENTS.md` §4.11).
 */
class BiometricVaultManager(
    private val storageDir: File,
    private val crypto: VaultCryptoEngine,
    private val defaultKeyDeckProvider: () -> List<CustomShortcutButton>,
    private val clockMs: () -> Long = { System.currentTimeMillis() },
) {
    private val json = Json {
        ignoreUnknownKeys = true
        encodeDefaults = true
        prettyPrint = false
    }

    private val vaultFile: File get() = File(storageDir, VAULT_FILENAME)
    private val lock = Any()

    private val _snapshot = MutableStateFlow(VaultSnapshot())
    val snapshot: StateFlow<VaultSnapshot> = _snapshot.asStateFlow()

    @Volatile
    private var lastActivityMs: Long = clockMs()

    fun initialize(requireBiometricUnlock: Boolean) {
        synchronized(lock) {
            if (requireBiometricUnlock) {
                _snapshot.value = VaultSnapshot(
                    lockState = VaultLockState.Locked("Unlock with biometrics or device PIN"),
                    targets = emptyList(),
                    keyDeck = emptyList(),
                    companions = emptyList(),
                )
            } else {
                unlockInternal()
            }
        }
    }

    fun recordUserActivity() {
        lastActivityMs = clockMs()
    }

    fun checkIdleAutoLock(timeoutMinutes: Int, biometricLockEnabled: Boolean): Boolean {
        if (!biometricLockEnabled || timeoutMinutes <= 0) return false
        if (_snapshot.value.lockState !is VaultLockState.Unlocked) return false
        val elapsedMs = clockMs() - lastActivityMs
        val thresholdMs = timeoutMinutes.toLong() * 60_000L
        if (elapsedMs >= thresholdMs) {
            lockVault("Locked after $timeoutMinutes min of inactivity")
            return true
        }
        return false
    }

    fun lockVault(reason: String? = null) {
        synchronized(lock) {
            _snapshot.value = VaultSnapshot(
                lockState = VaultLockState.Locked(reason),
                targets = emptyList(),
                keyDeck = emptyList(),
                companions = emptyList(),
                uiLanguage = null,
            )
        }
    }

    fun unlockAfterBiometricSuccess(): Result<Unit> = synchronized(lock) {
        unlockInternal()
    }

    fun resetCorruptedOrInvalidatedVault(): Result<Unit> = synchronized(lock) {
        runCatching {
            crypto.resetKey()
            if (vaultFile.exists()) {
                vaultFile.delete()
            }
            val fresh = VaultPayload(
                targets = emptyList(),
                keyDeck = runCatching { defaultKeyDeckProvider() }.getOrDefault(emptyList()),
                companions = emptyList(),
            )
            persistLocked(fresh)
            lastActivityMs = clockMs()
            _snapshot.value = VaultSnapshot(
                lockState = VaultLockState.Unlocked,
                targets = fresh.targets,
                keyDeck = fresh.keyDeck,
                companions = fresh.companions,
                uiLanguage = fresh.uiLanguage,
            )
        }
    }

    fun upsertTarget(target: SavedTarget): Result<SavedTarget> = synchronized(lock) {
        requireUnlocked()?.let { return Result.failure(it) }
        runCatching {
            val current = currentPayloadLocked()
            val updatedList = current.targets.toMutableList()
            val idx = updatedList.indexOfFirst { it.id == target.id }
            if (idx >= 0) {
                updatedList[idx] = target
            } else {
                updatedList.add(0, target)
            }
            val next = current.copy(targets = updatedList)
            persistLocked(next)
            publishUnlockedLocked(next)
            target
        }
    }

    fun deleteTarget(targetId: String): Result<Unit> = synchronized(lock) {
        requireUnlocked()?.let { return Result.failure(it) }
        runCatching {
            val current = currentPayloadLocked()
            val next = current.copy(targets = current.targets.filterNot { it.id == targetId })
            persistLocked(next)
            publishUnlockedLocked(next)
        }
    }

    fun upsertCompanion(bridge: SavedCompanionBridge): Result<SavedCompanionBridge> = synchronized(lock) {
        requireUnlocked()?.let { return Result.failure(it) }
        runCatching {
            val current = currentPayloadLocked()
            val updatedList = current.companions.toMutableList()
            val idx = updatedList.indexOfFirst {
                it.id == bridge.id ||
                    (it.host.equals(bridge.host, ignoreCase = true) && it.port == bridge.port)
            }
            if (idx >= 0) {
                updatedList[idx] = bridge.copy(id = updatedList[idx].id)
            } else {
                updatedList.add(0, bridge)
            }
            val next = current.copy(companions = updatedList)
            persistLocked(next)
            publishUnlockedLocked(next)
            if (idx >= 0) updatedList[idx] else bridge
        }
    }

    fun deleteCompanion(companionId: String): Result<Unit> = synchronized(lock) {
        requireUnlocked()?.let { return Result.failure(it) }
        runCatching {
            val current = currentPayloadLocked()
            val next = current.copy(companions = current.companions.filterNot { it.id == companionId })
            persistLocked(next)
            publishUnlockedLocked(next)
        }
    }

    fun updateKeyDeck(keyDeck: List<CustomShortcutButton>): Result<Unit> = synchronized(lock) {
        requireUnlocked()?.let { return Result.failure(it) }
        runCatching {
            val current = currentPayloadLocked()
            val next = current.copy(keyDeck = keyDeck)
            persistLocked(next)
            publishUnlockedLocked(next)
        }
    }

    fun updateUiLanguage(languageTag: String?): Result<Unit> = synchronized(lock) {
        requireUnlocked()?.let { return Result.failure(it) }
        runCatching {
            val current = currentPayloadLocked()
            val next = current.copy(uiLanguage = languageTag)
            persistLocked(next)
            publishUnlockedLocked(next)
        }
    }

    fun applyBackupImport(
        importData: BackupImportData,
        mode: BackupRestoreMode,
    ): Result<Int> = synchronized(lock) {
        requireUnlocked()?.let { return Result.failure(it) }
        runCatching {
            val current = currentPayloadLocked()
            val mergedTargets = when (mode) {
                BackupRestoreMode.REPLACE -> importData.targets
                BackupRestoreMode.MERGE -> {
                    val byId = LinkedHashMap<String, SavedTarget>()
                    current.targets.forEach { byId[it.id] = it }
                    importData.targets.forEach { byId[it.id] = it }
                    byId.values.toList()
                }
            }
            val mergedKeyDeck = when {
                importData.keyDeck.isEmpty() -> current.keyDeck
                mode == BackupRestoreMode.REPLACE -> importData.keyDeck
                else -> {
                    val byId = LinkedHashMap<String, CustomShortcutButton>()
                    current.keyDeck.forEach { byId[it.id] = it }
                    importData.keyDeck.forEach { byId[it.id] = it }
                    byId.values.toList()
                }
            }
            // Paired Companion Bridge device tokens stay device-local and are never imported/overwritten by .vxdbackup.
            val next = current.copy(
                targets = mergedTargets,
                keyDeck = mergedKeyDeck,
                uiLanguage = importData.uiLanguage ?: current.uiLanguage,
            )
            persistLocked(next)
            publishUnlockedLocked(next)
            importData.targets.size
        }
    }

    fun currentTargets(): List<SavedTarget> = _snapshot.value.targets

    fun currentCompanions(): List<SavedCompanionBridge> = _snapshot.value.companions

    fun currentKeyDeck(): List<CustomShortcutButton> =
        _snapshot.value.keyDeck.ifEmpty {
            runCatching { defaultKeyDeckProvider() }.getOrDefault(emptyList())
        }

    fun isDeviceBiometricAvailable(context: Context): Boolean {
        val manager = BiometricManager.from(context)
        val status = manager.canAuthenticate(allowedAuthenticators())
        return status == BiometricManager.BIOMETRIC_SUCCESS
    }

    fun promptBiometricUnlock(
        activity: FragmentActivity,
        title: String = "Unlock VersyxDesk Vault",
        subtitle: String = "Authenticate to access saved PCs and credentials",
        onSuccess: () -> Unit,
        onError: (String) -> Unit,
    ) {
        val executor = ContextCompat.getMainExecutor(activity)
        val prompt = BiometricPrompt(
            activity,
            executor,
            object : BiometricPrompt.AuthenticationCallback() {
                override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                    val unlocked = unlockAfterBiometricSuccess()
                    if (unlocked.isSuccess) {
                        onSuccess()
                    } else {
                        onError(unlocked.exceptionOrNull()?.message ?: "Failed to decrypt Vault.")
                    }
                }

                override fun onAuthenticationError(errorCode: Int, errString: CharSequence) {
                    if (errorCode != BiometricPrompt.ERROR_USER_CANCELED &&
                        errorCode != BiometricPrompt.ERROR_NEGATIVE_BUTTON
                    ) {
                        onError(errString.toString())
                    }
                }
            },
        )
        val info = BiometricPrompt.PromptInfo.Builder()
            .setTitle(title)
            .setSubtitle(subtitle)
            .setAllowedAuthenticators(allowedAuthenticators())
            .build()
        prompt.authenticate(info)
    }

    private fun unlockInternal(): Result<Unit> {
        return try {
            val payload = loadPayloadLocked()
            lastActivityMs = clockMs()
            publishUnlockedLocked(payload)
            Result.success(Unit)
        } catch (e: VaultKeyInvalidatedException) {
            _snapshot.value = VaultSnapshot(
                lockState = VaultLockState.KeyInvalidated(
                    e.message ?: "Biometric key invalidated. Restore from .vxdbackup or reset Vault.",
                ),
            )
            Result.failure(e)
        } catch (e: Exception) {
            _snapshot.value = VaultSnapshot(
                lockState = VaultLockState.Locked("Unable to decrypt Vault: ${e.message}"),
            )
            Result.failure(e)
        }
    }

    private fun requireUnlocked(): IllegalStateException? =
        if (_snapshot.value.lockState is VaultLockState.Unlocked) {
            null
        } else {
            IllegalStateException("Security Vault is not unlocked.")
        }

    private fun currentPayloadLocked(): VaultPayload {
        val s = _snapshot.value
        return VaultPayload(
            version = 2,
            targets = s.targets,
            keyDeck = s.keyDeck,
            uiLanguage = s.uiLanguage,
            companions = s.companions,
        )
    }

    private fun publishUnlockedLocked(payload: VaultPayload) {
        _snapshot.value = VaultSnapshot(
            lockState = VaultLockState.Unlocked,
            targets = payload.targets,
            keyDeck = payload.keyDeck.ifEmpty {
                runCatching { defaultKeyDeckProvider() }.getOrDefault(emptyList())
            },
            companions = payload.companions,
            uiLanguage = payload.uiLanguage,
        )
    }

    private fun loadPayloadLocked(): VaultPayload {
        if (!vaultFile.exists()) {
            return VaultPayload(
                version = 2,
                targets = emptyList(),
                keyDeck = runCatching { defaultKeyDeckProvider() }.getOrDefault(emptyList()),
                companions = emptyList(),
            )
        }
        val encrypted = vaultFile.readBytes()
        val plaintext = crypto.decrypt(encrypted)
        return try {
            json.decodeFromString(VaultPayload.serializer(), plaintext.toString(Charsets.UTF_8))
        } finally {
            Arrays.fill(plaintext, 0.toByte())
        }
    }

    private fun persistLocked(payload: VaultPayload) {
        if (!storageDir.exists()) {
            storageDir.mkdirs()
        }
        val rawJson = json.encodeToString(VaultPayload.serializer(), payload)
        val plaintext = rawJson.toByteArray(Charsets.UTF_8)
        val encrypted = try {
            crypto.encrypt(plaintext)
        } finally {
            Arrays.fill(plaintext, 0.toByte())
        }
        val tmpFile = File(storageDir, "$VAULT_FILENAME.tmp")
        FileOutputStream(tmpFile).use { fos ->
            fos.write(encrypted)
            fos.flush()
            fos.fd.sync()
        }
        if (!tmpFile.renameTo(vaultFile)) {
            vaultFile.writeBytes(encrypted)
            tmpFile.delete()
        }
    }

    companion object {
        const val VAULT_FILENAME = "vault.vxdenc"

        /**
         * `androidx.biometric:biometric:1.1.0` supports `BIOMETRIC_STRONG | DEVICE_CREDENTIAL`
         * starting on API 30 (`Build.VERSION_CODES.R`) and throws `IllegalArgumentException` on
         * API 26–29 where `BIOMETRIC_WEAK | DEVICE_CREDENTIAL` must be used instead.
         */
        fun allowedAuthenticators(sdkInt: Int = Build.VERSION.SDK_INT): Int =
            if (sdkInt >= Build.VERSION_CODES.R) {
                BiometricManager.Authenticators.BIOMETRIC_STRONG or
                    BiometricManager.Authenticators.DEVICE_CREDENTIAL
            } else {
                BiometricManager.Authenticators.BIOMETRIC_WEAK or
                    BiometricManager.Authenticators.DEVICE_CREDENTIAL
            }
    }
}
