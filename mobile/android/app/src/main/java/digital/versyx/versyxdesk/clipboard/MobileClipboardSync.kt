package digital.versyx.versyxdesk.clipboard

import android.content.ClipData
import android.content.ClipboardManager
import android.content.ContentResolver
import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import androidx.core.content.FileProvider
import digital.versyx.versyxdesk.core.MobileCoreBridge
import java.io.ByteArrayOutputStream
import java.io.Closeable
import java.io.File
import java.io.FileOutputStream

/**
 * Bidirectional Android clipboard bridge for UTF-8 text (`0x04`/`0x15`) and PNG images
 * (`0x17`/`0x28`), using `versyxdesk-mobile-core`'s canonical `hashClipboardImageRgbaSha256`
 * (`VDXP-CLIP-IMG-V1`) echo suppression so PNG re-compression never creates sync loops.
 *
 * Host images are written into private `cacheDir/clipboard_images/` and exposed strictly via
 * AndroidX `FileProvider` (`${packageName}.fileprovider`). Zero raw clipboard contents are logged.
 */
class MobileClipboardSync(
    private val context: Context?,
    private val coreBridge: MobileCoreBridge,
    private val onSendTextToRemote: (String) -> Unit,
    private val onSendImagePngToRemote: (ByteArray) -> Unit,
    private val isClipboardAllowed: () -> Boolean = { true },
    private val isClipboardImageSupported: () -> Boolean = { true },
    private val isAutoSyncEnabled: () -> Boolean = { true },
) : Closeable {

    @Volatile
    private var lastSyncedText: String? = null

    @Volatile
    private var lastSyncedImageRgbaHash: String? = null

    @Volatile
    private var suppressedLocalChange = false

    private var clipboardManager: ClipboardManager? = null
    private var listener: ClipboardManager.OnPrimaryClipChangedListener? = null

    fun startObserving() {
        val ctx = context ?: return
        val mgr = ctx.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager ?: return
        clipboardManager = mgr
        val l = ClipboardManager.OnPrimaryClipChangedListener {
            if (suppressedLocalChange) {
                suppressedLocalChange = false
                return@OnPrimaryClipChangedListener
            }
            if (!isAutoSyncEnabled() || !isClipboardAllowed()) return@OnPrimaryClipChangedListener
            syncLocalClipboardToRemote()
        }
        listener = l
        mgr.addPrimaryClipChangedListener(l)
    }

    /** Manually or automatically reads the Android clipboard and pushes text or PNG to remote host. */
    fun syncLocalClipboardToRemote(): Boolean {
        if (!isClipboardAllowed()) return false
        val ctx = context ?: return false
        val mgr = clipboardManager ?: (ctx.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager)
            ?: return false
        val clip = runCatching { mgr.primaryClip }.getOrNull() ?: return false
        if (clip.itemCount <= 0) return false
        val item = clip.getItemAt(0)

        // Prefer image URI when present and host supports clipboard images.
        val uri = item.uri
        if (uri != null && isClipboardImageSupported()) {
            val mime = runCatching { ctx.contentResolver.getType(uri) }.getOrNull().orEmpty()
            if (mime.startsWith("image/")) {
                return sendPhotoUriToRemote(ctx.contentResolver, uri).isSuccess
            }
        }

        val text = item.coerceToText(ctx)?.toString()
        if (!text.isNullOrEmpty()) {
            return pushLocalTextIfChanged(text)
        }
        return false
    }

    /** Pure testable local -> remote text echo-suppressed dispatcher. */
    fun pushLocalTextIfChanged(text: String): Boolean {
        if (!isClipboardAllowed() || text.isEmpty() || text.length > MAX_CLIPBOARD_TEXT_CHARS) return false
        if (text == lastSyncedText) return false
        lastSyncedText = text
        onSendTextToRemote(text)
        return true
    }

    /** Pure testable local -> remote PNG echo-suppressed dispatcher using canonical RGBA SHA-256. */
    fun pushLocalPngIfChanged(pngBytes: ByteArray): Boolean {
        if (!isClipboardAllowed() || !isClipboardImageSupported()) return false
        if (pngBytes.isEmpty() || pngBytes.size > MAX_CLIPBOARD_IMAGE_BYTES) return false
        val hash = runCatching { coreBridge.hashClipboardImageRgbaSha256(pngBytes) }.getOrNull()
            ?: return false
        if (hash == lastSyncedImageRgbaHash) return false
        lastSyncedImageRgbaHash = hash
        onSendImagePngToRemote(pngBytes)
        return true
    }

    /** Applies incoming remote host text to the local Android clipboard without triggering echo. */
    fun onRemoteClipboardText(text: String): Boolean {
        if (!isAutoSyncEnabled() || !isClipboardAllowed()) return false
        if (text.isEmpty() || text.length > MAX_CLIPBOARD_TEXT_CHARS) return false
        if (text == lastSyncedText) return false
        lastSyncedText = text

        val ctx = context ?: return true
        val mgr = clipboardManager ?: (ctx.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager)
            ?: return true
        suppressedLocalChange = true
        runCatching {
            mgr.setPrimaryClip(ClipData.newPlainText("VersyxDesk", text))
        }.onFailure {
            suppressedLocalChange = false
        }
        return true
    }

    /**
     * Applies an incoming remote host PNG (`0x17`/`0x28`) into private `FileProvider` cache and
     * sets it on Android `ClipboardManager` while recording its canonical RGBA SHA-256 to prevent echo.
     */
    fun onRemoteClipboardImage(pngBytes: ByteArray): Boolean {
        if (!isAutoSyncEnabled() || !isClipboardAllowed()) return false
        if (pngBytes.isEmpty() || pngBytes.size > MAX_CLIPBOARD_IMAGE_BYTES) return false
        val hash = runCatching { coreBridge.hashClipboardImageRgbaSha256(pngBytes) }.getOrNull()
            ?: return false
        if (hash == lastSyncedImageRgbaHash) return false
        lastSyncedImageRgbaHash = hash

        val ctx = context ?: return true
        val mgr = clipboardManager ?: (ctx.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager)
            ?: return true
        val dir = File(ctx.cacheDir, CLIPBOARD_IMAGE_DIR).apply { mkdirs() }
        val outFile = File(dir, "remote_clip.png")
        runCatching {
            FileOutputStream(outFile).use { fos ->
                fos.write(pngBytes)
                fos.flush()
            }
            val uri = FileProvider.getUriForFile(ctx, "${ctx.packageName}.fileprovider", outFile)
            suppressedLocalChange = true
            mgr.setPrimaryClip(ClipData.newUri(ctx.contentResolver, "VersyxDesk Image", uri))
        }.onFailure {
            suppressedLocalChange = false
        }
        return true
    }

    /**
     * Reads a photo URI chosen from Android Photo Picker / gallery, decodes & transcodes cleanly
     * to PNG (`<= 16 MiB`), and sends it to the remote Windows clipboard (`0x17`/`0x28`).
     */
    fun sendPhotoUriToRemote(contentResolver: ContentResolver, uri: Uri): Result<Int> = runCatching {
        if (!isClipboardAllowed() || !isClipboardImageSupported()) {
            throw IllegalStateException("Remote clipboard image sync is unavailable on this host.")
        }
        val rawBytes = contentResolver.openInputStream(uri)?.use { stream ->
            val out = ByteArrayOutputStream()
            val buf = ByteArray(16 * 1024)
            var total = 0
            while (true) {
                val read = stream.read(buf)
                if (read <= 0) break
                total += read
                if (total > MAX_RAW_PHOTO_READ_BYTES) {
                    throw IllegalArgumentException("Selected photo exceeds 24 MiB limit.")
                }
                out.write(buf, 0, read)
            }
            out.toByteArray()
        } ?: throw IllegalArgumentException("Unable to open selected image.")

        val pngBytes = if (isPngHeader(rawBytes) && rawBytes.size <= MAX_CLIPBOARD_IMAGE_BYTES) {
            rawBytes
        } else {
            val decoded = BitmapFactory.decodeByteArray(rawBytes, 0, rawBytes.size)
                ?: throw IllegalArgumentException("Unsupported image format.")
            val scaled = downscaleIfHuge(decoded, maxEdge = 2560)
            val pngOut = ByteArrayOutputStream()
            scaled.compress(Bitmap.CompressFormat.PNG, 100, pngOut)
            pngOut.toByteArray()
        }
        if (pngBytes.size > MAX_CLIPBOARD_IMAGE_BYTES) {
            throw IllegalArgumentException("Encoded PNG exceeds 16 MiB clipboard limit.")
        }
        pushLocalPngIfChanged(pngBytes)
        pngBytes.size
    }

    override fun close() {
        listener?.let { l -> clipboardManager?.removePrimaryClipChangedListener(l) }
        listener = null
        clipboardManager = null
        context?.let { ctx ->
            runCatching { File(ctx.cacheDir, CLIPBOARD_IMAGE_DIR).deleteRecursively() }
        }
    }

    companion object {
        const val CLIPBOARD_IMAGE_DIR = "clipboard_images"
        const val MAX_CLIPBOARD_TEXT_CHARS = 1_048_576
        const val MAX_CLIPBOARD_IMAGE_BYTES = 16 * 1024 * 1024
        const val MAX_RAW_PHOTO_READ_BYTES = 24 * 1024 * 1024

        private fun isPngHeader(bytes: ByteArray): Boolean =
            bytes.size >= 8 &&
                bytes[0] == 0x89.toByte() &&
                bytes[1] == 0x50.toByte() &&
                bytes[2] == 0x4E.toByte() &&
                bytes[3] == 0x47.toByte()

        private fun downscaleIfHuge(src: Bitmap, maxEdge: Int): Bitmap {
            val longest = maxOf(src.width, src.height)
            if (longest <= maxEdge) return src
            val ratio = maxEdge.toFloat() / longest.toFloat()
            val w = (src.width * ratio).toInt().coerceAtLeast(1)
            val h = (src.height * ratio).toInt().coerceAtLeast(1)
            return Bitmap.createScaledBitmap(src, w, h, true)
        }
    }
}
