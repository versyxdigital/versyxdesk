package digital.versyx.versyxdesk.files

import android.content.ContentResolver
import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import digital.versyx.versyxdesk.core.DesktopSessionHandle
import digital.versyx.versyxdesk.core.FileTransferProgressCallbacks
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.Closeable
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.IOException

enum class TransferDirection {
    UPLOAD,
    DOWNLOAD,
}

enum class TransferJobState {
    STAGING,
    RUNNING,
    COMPLETED,
    FAILED,
    CANCELLED,
}

data class ActiveTransferItem(
    val transferId: Long,
    val direction: TransferDirection,
    val filename: String,
    val remoteDir: String?,
    val bytesTransferred: Long = 0L,
    val totalBytes: Long = 0L,
    val state: TransferJobState = TransferJobState.STAGING,
    val savedPath: String? = null,
    val sha256Hex: String? = null,
    val errorDetail: String? = null,
) {
    val progressFraction: Float
        get() = if (totalBytes > 0L) (bytesTransferred.toFloat() / totalBytes.toFloat()).coerceIn(0f, 1f) else 0f
}

/**
 * Coordinates streaming `256 KiB` chunked uploads & resumable downloads (`<= 2 GiB`, SHA-256
 * verified, zero full-file RAM buffering) via `versyxdesk-mobile-core`, plus recursive folder
 * downloads (`walkRemoteFolder`) and Android Share Sheet (`ACTION_SEND` / `ACTION_SEND_MULTIPLE`)
 * upload staging.
 */
class FileTransferManager(
    private val stagingRootDir: File,
    private val sessionProvider: () -> DesktopSessionHandle?,
    private val scope: CoroutineScope,
    private val maxChunkedBytesProvider: () -> Long = { MAX_CHUNKED_FILE_BYTES },
    private val ownPackageName: String? = null,
) : Closeable {

    private val _transfers = MutableStateFlow<List<ActiveTransferItem>>(emptyList())
    val transfers: StateFlow<List<ActiveTransferItem>> = _transfers.asStateFlow()

    /**
     * Streams a local Android SAF [Uri] to a private staging file (zero full-file RAM load) and
     * runs `session.uploadFileChunked(...)` with an immediately-allocated `transferId` so the UI
     * Cancel button works even during pre-upload SHA-256 hashing.
     */
    fun enqueueUriUpload(
        contentResolver: ContentResolver,
        uri: Uri,
        remoteDir: String? = null,
        fallbackName: String? = null,
    ): Long? {
        if (!validateExternalContentUri(uri, ownPackageName)) {
            return null
        }
        val session = sessionProvider() ?: return null
        val transferId = session.allocateTransferId()
        val displayName = sanitizeFilename(
            resolveDisplayName(contentResolver, uri) ?: fallbackName ?: "upload-$transferId.bin",
        )
        upsertItem(
            ActiveTransferItem(
                transferId = transferId,
                direction = TransferDirection.UPLOAD,
                filename = displayName,
                remoteDir = remoteDir,
                state = TransferJobState.STAGING,
            ),
        )

        scope.launch {
            var stagedTarget: File? = null
            try {
                val (canonicalTarget, stagedBytes) = withContext(Dispatchers.IO) {
                    val stagingDir = File(stagingRootDir, UPLOAD_STAGING_DIR).apply { mkdirs() }
                    val candidate = File(stagingDir, "up_${transferId}_$displayName")
                    val canonicalRoot = stagingDir.canonicalFile
                    val canonicalFile = candidate.canonicalFile
                    if (!canonicalFile.path.startsWith(canonicalRoot.path + File.separator)) {
                        throw SecurityException("Invalid staging path.")
                    }
                    val bytes = try {
                        copyUriToFileBounded(
                            contentResolver = contentResolver,
                            uri = uri,
                            dest = canonicalFile,
                            maxBytes = maxChunkedBytesProvider(),
                            ownPackageName = ownPackageName,
                        )
                    } catch (t: Throwable) {
                        runCatching { canonicalFile.delete() }
                        throw t
                    }
                    canonicalFile to bytes
                }
                stagedTarget = canonicalTarget
                if (isCancelled(transferId)) {
                    withContext(Dispatchers.IO) { runCatching { canonicalTarget.delete() } }
                    return@launch
                }
                updateItem(transferId) {
                    it.copy(totalBytes = stagedBytes, state = TransferJobState.RUNNING)
                }
                val result = session.uploadFileChunked(
                    transferId = transferId,
                    localPath = canonicalTarget.absolutePath,
                    filename = displayName,
                    remoteDir = remoteDir,
                    relativePath = null,
                    observer = makeProgressCallbacks(transferId),
                )
                updateItem(transferId) {
                    it.copy(
                        bytesTransferred = result.bytesTransferred,
                        totalBytes = result.totalBytes,
                        state = TransferJobState.COMPLETED,
                        savedPath = result.savedPath,
                        sha256Hex = result.sha256Hex,
                        errorDetail = null,
                    )
                }
            } catch (e: Exception) {
                val alreadyCancelled = isCancelled(transferId)
                updateItem(transferId) {
                    it.copy(
                        state = if (alreadyCancelled) TransferJobState.CANCELLED else TransferJobState.FAILED,
                        errorDetail = if (alreadyCancelled) "Cancelled" else (e.message ?: "Upload failed."),
                    )
                }
            } finally {
                val targetToDelete = stagedTarget
                if (targetToDelete != null) {
                    withContext(Dispatchers.IO) { runCatching { targetToDelete.delete() } }
                }
            }
        }
        return transferId
    }

    /** Enqueues a chunked upload straight from an already-local regular file (e.g. unit tests or cache). */
    fun enqueueLocalFileUpload(
        localFile: File,
        remoteDir: String? = null,
        relativePath: String? = null,
    ): Long? {
        val session = sessionProvider() ?: return null
        val transferId = session.allocateTransferId()
        val displayName = sanitizeFilename(localFile.name)
        val total = localFile.length().coerceAtLeast(0L)
        upsertItem(
            ActiveTransferItem(
                transferId = transferId,
                direction = TransferDirection.UPLOAD,
                filename = displayName,
                remoteDir = remoteDir,
                totalBytes = total,
                state = TransferJobState.RUNNING,
            ),
        )
        scope.launch {
            try {
                val result = session.uploadFileChunked(
                    transferId = transferId,
                    localPath = localFile.absolutePath,
                    filename = displayName,
                    remoteDir = remoteDir,
                    relativePath = relativePath,
                    observer = makeProgressCallbacks(transferId),
                )
                updateItem(transferId) {
                    it.copy(
                        bytesTransferred = result.bytesTransferred,
                        totalBytes = result.totalBytes,
                        state = TransferJobState.COMPLETED,
                        savedPath = result.savedPath,
                        sha256Hex = result.sha256Hex,
                        errorDetail = null,
                    )
                }
            } catch (e: Exception) {
                val cancelled = isCancelled(transferId)
                updateItem(transferId) {
                    it.copy(
                        state = if (cancelled) TransferJobState.CANCELLED else TransferJobState.FAILED,
                        errorDetail = if (cancelled) "Cancelled" else (e.message ?: "Upload failed."),
                    )
                }
            }
        }
        return transferId
    }

    /**
     * Streams a remote file (`<= 2 GiB`, SHA-256 verified, `.vxdpart` resumable) into private
     * downloads storage (preserving optional sanitized [localSubdir] to avoid filename clobbering)
     * and optionally copies it out to a user-selected Android SAF [exportToUri].
     */
    fun enqueueDownload(
        remoteFilename: String,
        remoteDir: String?,
        localSubdir: String? = null,
        exportContentResolver: ContentResolver? = null,
        exportToUri: Uri? = null,
    ): Long? {
        val session = sessionProvider() ?: return null
        val transferId = session.allocateTransferId()
        val safeName = sanitizeFilename(remoteFilename)
        val baseDownloadsDir = File(stagingRootDir, DOWNLOADS_DIR).apply { mkdirs() }
        val targetDir = sanitizeRelativeSubdir(localSubdir)?.let { rel ->
            File(baseDownloadsDir, rel).apply { mkdirs() }
        } ?: baseDownloadsDir
        val destFile = File(targetDir, safeName)

        upsertItem(
            ActiveTransferItem(
                transferId = transferId,
                direction = TransferDirection.DOWNLOAD,
                filename = safeName,
                remoteDir = remoteDir,
                state = TransferJobState.RUNNING,
            ),
        )

        scope.launch {
            try {
                val result = session.downloadFileChunked(
                    transferId = transferId,
                    remoteFilename = remoteFilename,
                    remoteDir = remoteDir,
                    localDestPath = destFile.absolutePath,
                    observer = makeProgressCallbacks(transferId),
                )
                if (exportContentResolver != null && exportToUri != null && destFile.exists()) {
                    withContext(Dispatchers.IO) {
                        copyFileToUri(exportContentResolver, destFile, exportToUri)
                    }
                }
                updateItem(transferId) {
                    it.copy(
                        bytesTransferred = result.bytesTransferred,
                        totalBytes = result.totalBytes,
                        state = TransferJobState.COMPLETED,
                        savedPath = result.savedPath ?: destFile.absolutePath,
                        sha256Hex = result.sha256Hex,
                        errorDetail = null,
                    )
                }
            } catch (e: Exception) {
                val cancelled = isCancelled(transferId)
                updateItem(transferId) {
                    it.copy(
                        state = if (cancelled) TransferJobState.CANCELLED else TransferJobState.FAILED,
                        errorDetail = if (cancelled) "Cancelled" else (e.message ?: "Download failed."),
                    )
                }
            }
        }
        return transferId
    }

    /**
     * Walks a remote folder via `walkRemoteFolder` pagination and enqueues chunked downloads for
     * every enumerated file into a matching subdirectory under private downloads storage.
     */
    suspend fun enqueueFolderDownload(baseDir: String?, folderName: String): Result<Int> = runCatching {
        val session = sessionProvider() ?: throw IllegalStateException("Session disconnected.")
        var cursor = 0
        var enqueued = 0
        while (true) {
            val page = session.walkRemoteFolder(baseDir, folderName, cursor = cursor, maxEntries = 256)
            if (!page.ok) {
                throw IllegalStateException(page.error ?: "Failed walking remote folder.")
            }
            for (entry in page.walkFiles) {
                val normalized = entry.relativePath
                    .replace('\\', '/')
                    .trimStart('/')
                if (normalized.isEmpty()) continue
                val parentPosix = normalized.substringBeforeLast('/', "")
                val nameOnly = normalized.substringAfterLast('/')
                if (nameOnly.isEmpty()) continue

                val winParent = parentPosix.replace('/', '\\')
                val cleanBase = baseDir?.trimEnd('\\', '/').orEmpty()
                val cleanFolder = folderName.trim('\\', '/')
                val effectiveDir = buildString {
                    if (cleanBase.isNotEmpty()) {
                        append(cleanBase)
                        if (cleanFolder.isNotEmpty()) {
                            append('\\')
                            append(cleanFolder)
                        }
                    } else if (cleanFolder.isNotEmpty()) {
                        append(cleanFolder)
                    }
                    if (winParent.isNotEmpty()) {
                        if (isNotEmpty()) append('\\')
                        append(winParent)
                    }
                }.ifBlank { null }

                val localSubdir = listOf(cleanFolder, parentPosix)
                    .filter { it.isNotBlank() }
                    .joinToString("/")
                if (enqueueDownload(
                        remoteFilename = nameOnly,
                        remoteDir = effectiveDir,
                        localSubdir = localSubdir,
                    ) != null
                ) {
                    enqueued += 1
                }
            }
            val next = page.nextCursor
            if (!page.truncated || next == null || next <= cursor) break
            cursor = next
        }
        enqueued
    }

    fun cancelTransfer(transferId: Long) {
        updateItem(transferId) {
            if (it.state == TransferJobState.STAGING || it.state == TransferJobState.RUNNING) {
                it.copy(state = TransferJobState.CANCELLED, errorDetail = "Cancelled")
            } else {
                it
            }
        }
        sessionProvider()?.cancelFileTransfer(transferId)
    }

    fun clearFinished() {
        _transfers.update { list ->
            list.filter { it.state == TransferJobState.STAGING || it.state == TransferJobState.RUNNING }
        }
    }

    override fun close() {
        val active = _transfers.value
            .filter { it.state == TransferJobState.STAGING || it.state == TransferJobState.RUNNING }
            .map { it.transferId }
        active.forEach { id -> runCatching { sessionProvider()?.cancelFileTransfer(id) } }
        runCatching { File(stagingRootDir, UPLOAD_STAGING_DIR).deleteRecursively() }
    }

    private fun makeProgressCallbacks(transferId: Long): FileTransferProgressCallbacks =
        object : FileTransferProgressCallbacks {
            override fun onProgress(transferId: Long, bytesTransferred: Long, totalBytes: Long) {
                updateItem(transferId) {
                    it.copy(
                        bytesTransferred = bytesTransferred,
                        totalBytes = totalBytes.coerceAtLeast(it.totalBytes),
                        state = TransferJobState.RUNNING,
                    )
                }
            }

            override fun onCompleted(transferId: Long, savedPath: String?, sha256Hex: String?) {
                updateItem(transferId) {
                    it.copy(
                        bytesTransferred = it.totalBytes.coerceAtLeast(it.bytesTransferred),
                        state = TransferJobState.COMPLETED,
                        savedPath = savedPath ?: it.savedPath,
                        sha256Hex = sha256Hex ?: it.sha256Hex,
                        errorDetail = null,
                    )
                }
            }

            override fun onFailed(transferId: Long, cancelled: Boolean, detail: String) {
                updateItem(transferId) {
                    it.copy(
                        state = if (cancelled) TransferJobState.CANCELLED else TransferJobState.FAILED,
                        errorDetail = detail,
                    )
                }
            }
        }

    private fun isCancelled(transferId: Long): Boolean =
        _transfers.value.firstOrNull { it.transferId == transferId }?.state == TransferJobState.CANCELLED

    private fun upsertItem(item: ActiveTransferItem) {
        _transfers.update { list -> listOf(item) + list.filterNot { it.transferId == item.transferId } }
    }

    private fun updateItem(transferId: Long, transform: (ActiveTransferItem) -> ActiveTransferItem) {
        _transfers.update { list ->
            list.map { if (it.transferId == transferId) transform(it) else it }
        }
    }

    companion object {
        const val UPLOAD_STAGING_DIR = "transfer_staging"
        const val DOWNLOADS_DIR = "shared_downloads"
        const val MAX_CHUNKED_FILE_BYTES: Long = 2L * 1024L * 1024L * 1024L

        fun sanitizeFilename(raw: String): String {
            val base = raw.substringAfterLast('/').substringAfterLast('\\').trim()
            val cleaned = base.replace(Regex("[<>:\"/\\\\|?*\\u0000-\\u001F]"), "_").trim('.')
            return cleaned.ifBlank { "file.bin" }.take(200)
        }

        fun sanitizeRelativeSubdir(raw: String?): String? {
            if (raw.isNullOrBlank()) return null
            val segments = raw.replace('\\', '/')
                .split('/')
                .map { it.trim() }
                .filter { it.isNotEmpty() && it != "." && it != ".." }
                .map { sanitizeFilename(it) }
                .filter { it.isNotBlank() && it != "file.bin" }
            return segments.takeIf { it.isNotEmpty() }?.joinToString(File.separator)
        }

        fun resolveDisplayName(contentResolver: ContentResolver, uri: Uri): String? =
            runCatching {
                contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
                    if (c.moveToFirst()) c.getString(0) else null
                }
            }.getOrNull() ?: uri.lastPathSegment

        const val MAX_SHARED_FILE_BATCH = 16

        /**
         * Validates an external share or picker [Uri]: requires `content://` scheme with a
         * non-blank authority and rejects this app's own `FileProvider` / package authority
         * so untrusted intents can never coerce VersyxDesk into exfiltrating private app files.
         */
        fun validateExternalContentUri(uri: Uri, ownPackageName: String?): Boolean =
            validateExternalContentUriParts(uri.scheme, uri.authority, ownPackageName)

        internal fun validateExternalContentUriParts(
            scheme: String?,
            authority: String?,
            ownPackageName: String?,
        ): Boolean {
            if (!ContentResolver.SCHEME_CONTENT.equals(scheme, ignoreCase = true)) {
                return false
            }
            val rawAuth = authority?.trim().orEmpty()
            // Fail closed on multi-user `userId@authority` prefixes which ContentResolver strips
            // before dispatching to the provider (e.g. `0@digital.versyx.versyxdesk.fileprovider`).
            if (rawAuth.isEmpty() || rawAuth.contains('@')) return false
            val hostAuth = rawAuth.substringAfterLast('@').substringBefore(':').trim()
            if (hostAuth.isEmpty()) return false
            val pkg = ownPackageName?.trim().orEmpty()
            if (pkg.isNotEmpty()) {
                if (hostAuth.equals(pkg, ignoreCase = true) ||
                    hostAuth.equals("$pkg.fileprovider", ignoreCase = true) ||
                    hostAuth.startsWith("$pkg.", ignoreCase = true)
                ) {
                    return false
                }
            }
            return true
        }

        /** Removes orphaned temporary upload staging files left behind by interrupted sessions. */
        fun pruneStaleStagingFiles(stagingRootDir: File) {
            val stagingDir = File(stagingRootDir, UPLOAD_STAGING_DIR)
            if (!stagingDir.isDirectory) return
            stagingDir.listFiles()?.forEach { f ->
                runCatching { if (f.isFile) f.delete() }
            }
        }

        internal fun copyUriToFileBounded(
            contentResolver: ContentResolver,
            uri: Uri,
            dest: File,
            maxBytes: Long,
            ownPackageName: String? = null,
        ): Long {
            if (!validateExternalContentUri(uri, ownPackageName)) {
                throw SecurityException("Unsupported or restricted file URI.")
            }
            val input = contentResolver.openInputStream(uri)
                ?: throw IOException("Unable to read selected file.")
            var total = 0L
            input.use { src ->
                FileOutputStream(dest).use { dst ->
                    val buf = ByteArray(256 * 1024)
                    while (true) {
                        val read = src.read(buf)
                        if (read <= 0) break
                        total += read
                        if (total > maxBytes) {
                            throw IllegalArgumentException("File exceeds maximum transfer limit of ${maxBytes / (1024 * 1024)} MiB.")
                        }
                        dst.write(buf, 0, read)
                    }
                    dst.flush()
                }
            }
            return total
        }

        internal fun copyFileToUri(contentResolver: ContentResolver, srcFile: File, destUri: Uri) {
            val out = contentResolver.openOutputStream(destUri, "wt")
                ?: throw IOException("Unable to open destination file for saving.")
            FileInputStream(srcFile).use { src ->
                out.use { dst ->
                    val buf = ByteArray(256 * 1024)
                    while (true) {
                        val read = src.read(buf)
                        if (read <= 0) break
                        dst.write(buf, 0, read)
                    }
                    dst.flush()
                }
            }
        }

        fun defaultRoot(context: Context): File = context.cacheDir
    }
}
