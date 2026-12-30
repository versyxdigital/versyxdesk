package digital.versyx.versyxdesk.vault

import android.content.ContentResolver
import android.net.Uri
import digital.versyx.versyxdesk.core.BackupImportData
import digital.versyx.versyxdesk.core.BackupRestoreMode
import digital.versyx.versyxdesk.core.MobileCoreBridge
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.io.InputStream
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/**
 * Coordinates passphrase-encrypted `.vxdbackup` import and export over Android Storage Access
 * Framework (SAF `OpenDocument` / `CreateDocument`) using `versyxdesk-mobile-core`'s stateless
 * Argon2id + XChaCha20-Poly1305 archive engine. Zero disk temp files, hard 16 MiB cap.
 */
class BackupCoordinator(
    private val coreBridge: MobileCoreBridge,
    private val vaultManager: BiometricVaultManager,
) {
    fun previewImport(rawBytes: ByteArray, passphrase: String): Result<BackupImportData> = runCatching {
        if (rawBytes.isEmpty()) {
            throw IllegalArgumentException("Selected backup file is empty.")
        }
        if (rawBytes.size > MAX_BACKUP_BYTES) {
            throw IllegalArgumentException(
                "Backup archive exceeds maximum supported size of ${MAX_BACKUP_BYTES / (1024 * 1024)} MiB.",
            )
        }
        coreBridge.decryptBackupArchive(rawBytes, passphrase)
    }

    fun applyImport(importData: BackupImportData, mode: BackupRestoreMode): Result<Int> =
        vaultManager.applyBackupImport(importData, mode)

    fun exportArchiveBytes(
        includeHostSecrets: Boolean,
        passphrase: String,
    ): Result<ByteArray> = runCatching {
        val snap = vaultManager.snapshot.value
        if (snap.lockState !is VaultLockState.Unlocked) {
            throw IllegalStateException("Unlock the Security Vault before exporting a backup.")
        }
        coreBridge.createEncryptedBackupArchive(
            includeHostSecrets = includeHostSecrets,
            targets = snap.targets,
            keyDeck = snap.keyDeck,
            uiLanguage = snap.uiLanguage,
            passphrase = passphrase,
        )
    }

    fun readBoundedFromUri(contentResolver: ContentResolver, uri: Uri): Result<ByteArray> =
        runCatching {
            contentResolver.openInputStream(uri)?.use { stream ->
                readBoundedStream(stream, MAX_BACKUP_BYTES)
            } ?: throw IOException("Unable to open selected backup document.")
        }

    fun writeToUri(
        contentResolver: ContentResolver,
        uri: Uri,
        archiveBytes: ByteArray,
    ): Result<Unit> = runCatching {
        contentResolver.openOutputStream(uri, "wt")?.use { out ->
            out.write(archiveBytes)
            out.flush()
        } ?: throw IOException("Unable to open destination backup document for writing.")
    }

    fun readBoundedPemFromUri(contentResolver: ContentResolver, uri: Uri): Result<String> =
        runCatching {
            val bytes = contentResolver.openInputStream(uri)?.use { stream ->
                readBoundedStream(stream, MAX_SSH_PEM_BYTES)
            } ?: throw IOException("Unable to open selected SSH private key file.")
            bytes.toString(Charsets.UTF_8)
        }

    companion object {
        const val MAX_BACKUP_BYTES = 16 * 1024 * 1024
        const val MAX_SSH_PEM_BYTES = 1 * 1024 * 1024

        fun suggestedBackupFilename(): String {
            val stamp = SimpleDateFormat("yyyyMMdd-HHmm", Locale.US).format(Date())
            return "versyxdesk-backup-$stamp.vxdbackup"
        }

        internal fun readBoundedStream(input: InputStream, maxBytes: Int): ByteArray {
            val out = ByteArrayOutputStream()
            val buf = ByteArray(16 * 1024)
            var total = 0
            while (true) {
                val read = input.read(buf)
                if (read <= 0) break
                total += read
                if (total > maxBytes) {
                    throw IllegalArgumentException(
                        "File exceeds maximum allowed size of ${maxBytes / (1024 * 1024)} MiB.",
                    )
                }
                out.write(buf, 0, read)
            }
            return out.toByteArray()
        }
    }
}
