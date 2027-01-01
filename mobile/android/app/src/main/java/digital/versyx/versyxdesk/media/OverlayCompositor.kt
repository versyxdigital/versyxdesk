package digital.versyx.versyxdesk.media

import android.graphics.Bitmap
import digital.versyx.versyxdesk.core.RemoteCursorInfo
import digital.versyx.versyxdesk.core.RgbaDesktopFrame
import digital.versyx.versyxdesk.core.TileOverlayFrame
import java.io.Closeable

data class OverlayCursorState(
    val shapeId: Long,
    val visible: Boolean,
    val standardKind: String,
    val width: Int,
    val height: Int,
    val hotspotX: Int,
    val hotspotY: Int,
    val bitmap: Bitmap?,
)

/**
 * Pure pixel-buffer compositor shared between Android `Bitmap` rendering and headless JVM unit
 * tests. Maintains:
 * 1. Full RGBA framebuffer pixels (Direct RDP, Direct VNC, or Native Tile-mode fallback).
 * 2. Transparent ARGB overlay pixels for lossless LZ4 RGB444 text-refinement tiles (`MobileTileOverlay`)
 *    and `MoveRect` blits aligned 1:1 over the hardware `SurfaceView` video decoder.
 */
class OverlayPixelBuffer {
    var width: Int = 0
        private set
    var height: Int = 0
        private set
    var argbPixels: IntArray = IntArray(0)
        private set
    var hasVisibleContent: Boolean = false
        private set
    var generation: Long = 0L
        private set

    fun ensureSize(newWidth: Int, newHeight: Int, clearExisting: Boolean = true) {
        if (newWidth <= 0 || newHeight <= 0) return
        val total = newWidth.toLong() * newHeight.toLong()
        if (total > MAX_PIXELS) return
        if (width != newWidth || height != newHeight) {
            width = newWidth
            height = newHeight
            argbPixels = IntArray(total.toInt())
            hasVisibleContent = false
        } else if (clearExisting) {
            argbPixels.fill(0)
            hasVisibleContent = false
        }
    }

    fun applyRgbaFrame(frame: RgbaDesktopFrame): Boolean {
        if (frame.width <= 0 || frame.height <= 0) return false
        val pixelCount = frame.width.toLong() * frame.height.toLong()
        val expectedBytes = pixelCount * 4L
        if (pixelCount > MAX_PIXELS || frame.rgba.size.toLong() < expectedBytes) {
            return false
        }
        ensureSize(frame.width, frame.height, clearExisting = false)
        rgbaBytesToArgbInts(frame.rgba, argbPixels, width * height)
        hasVisibleContent = true
        generation += 1L
        return true
    }

    fun applyTileOverlay(overlay: TileOverlayFrame): Boolean {
        if (overlay.frameWidth <= 0 || overlay.frameHeight <= 0) return false
        if (overlay.frameWidth.toLong() * overlay.frameHeight.toLong() > MAX_PIXELS) return false
        ensureSize(overlay.frameWidth, overlay.frameHeight, clearExisting = overlay.isFullFrame)

        for (move in overlay.moves) {
            blitMoveRect(
                srcX = move.srcX,
                srcY = move.srcY,
                dstX = move.dstX,
                dstY = move.dstY,
                rectW = move.width,
                rectH = move.height,
            )
        }

        for (tile in overlay.tiles) {
            if (tile.x < 0 || tile.y < 0 || tile.x >= width || tile.y >= height) continue
            if (tile.width <= 0 || tile.height <= 0) continue
            val tileBytesNeeded = tile.width.toLong() * tile.height.toLong() * 4L
            if (tile.rgba.size.toLong() < tileBytesNeeded) continue
            val maxRow = minOf(tile.height, height - tile.y)
            val maxCol = minOf(tile.width, width - tile.x)
            if (maxRow <= 0 || maxCol <= 0) continue
            for (row in 0 until maxRow) {
                val dstRowStart = (tile.y + row) * width + tile.x
                val srcRowStart = row * tile.width * 4
                for (col in 0 until maxCol) {
                    val srcIdx = srcRowStart + col * 4
                    val r = tile.rgba[srcIdx].toInt() and 0xFF
                    val g = tile.rgba[srcIdx + 1].toInt() and 0xFF
                    val b = tile.rgba[srcIdx + 2].toInt() and 0xFF
                    val a = tile.rgba[srcIdx + 3].toInt() and 0xFF
                    argbPixels[dstRowStart + col] = (a shl 24) or (r shl 16) or (g shl 8) or b
                }
            }
            hasVisibleContent = true
        }

        generation += 1L
        return true
    }

    fun clearToTransparent() {
        if (argbPixels.isNotEmpty()) {
            argbPixels.fill(0)
        }
        hasVisibleContent = false
        generation += 1L
    }

    private fun blitMoveRect(srcX: Int, srcY: Int, dstX: Int, dstY: Int, rectW: Int, rectH: Int) {
        if (rectW <= 0 || rectH <= 0) return
        if (srcX < 0 || srcY < 0 || dstX < 0 || dstY < 0) return
        if (srcX >= width || dstX >= width || srcY >= height || dstY >= height) return
        val clampedW = minOf(rectW, width - maxOf(srcX, dstX))
        val clampedH = minOf(rectH, height - maxOf(srcY, dstY))
        if (clampedW <= 0 || clampedH <= 0) return

        val reverseY = dstY > srcY
        val rowRange = if (reverseY) (clampedH - 1 downTo 0) else (0 until clampedH)
        for (row in rowRange) {
            val sOff = (srcY + row) * width + srcX
            val dOff = (dstY + row) * width + dstX
            System.arraycopy(argbPixels, sOff, argbPixels, dOff, clampedW)
        }
    }

    companion object {
        const val MAX_PIXELS: Long = 7680L * 4320L
        const val MAX_CURSOR_DIM: Int = 512

        fun rgbaBytesToArgbInts(rgba: ByteArray, dst: IntArray, pixelCount: Int) {
            var src = 0
            for (i in 0 until pixelCount) {
                val r = rgba[src].toInt() and 0xFF
                val g = rgba[src + 1].toInt() and 0xFF
                val b = rgba[src + 2].toInt() and 0xFF
                val a = rgba[src + 3].toInt() and 0xFF
                dst[i] = (a shl 24) or (r shl 16) or (g shl 8) or b
                src += 4
            }
        }
    }
}

/**
 * Thread-safe Android `Bitmap` manager backing [RemoteViewportSurface]'s transparent overlay layer.
 *
 * Publishes immutable `ARGB_8888` snapshots and relies on Android API 26+ `NativeAllocationRegistry`
 * garbage collection rather than cross-thread `.recycle()` calls or in-place mutation, preventing
 * `Canvas: trying to use a recycled bitmap` crashes on HWUI RenderThread.
 */
class OverlayCompositor : Closeable {
    private val lock = Any()
    private val pixelBuffer = OverlayPixelBuffer()
    private var publishedBitmap: Bitmap? = null
    private var cursorState: OverlayCursorState? = null
    private var lastCursorShapeId: Long = -1L

    fun applyRgbaFrame(frame: RgbaDesktopFrame): Bitmap? = synchronized(lock) {
        if (!pixelBuffer.applyRgbaFrame(frame)) return null
        createSnapshotLocked()
    }

    fun applyTileOverlay(overlay: TileOverlayFrame): Bitmap? = synchronized(lock) {
        if (!pixelBuffer.applyTileOverlay(overlay)) return null
        if (!pixelBuffer.hasVisibleContent) {
            publishedBitmap = null
            return null
        }
        createSnapshotLocked()
    }

    fun clearOverlay(): Bitmap? = synchronized(lock) {
        pixelBuffer.clearToTransparent()
        publishedBitmap = null
        null
    }

    fun updateCursor(cursor: RemoteCursorInfo): OverlayCursorState = synchronized(lock) {
        val existingCursor = cursorState
        if (cursor.shapeId == lastCursorShapeId && existingCursor != null) {
            val updated = existingCursor.copy(
                visible = cursor.visible,
                hotspotX = cursor.hotspotX,
                hotspotY = cursor.hotspotY,
            )
            cursorState = updated
            return updated
        }

        val validDims = cursor.width in 1..OverlayPixelBuffer.MAX_CURSOR_DIM &&
            cursor.height in 1..OverlayPixelBuffer.MAX_CURSOR_DIM
        val neededBytes = if (validDims) cursor.width.toLong() * cursor.height.toLong() * 4L else Long.MAX_VALUE
        val nextBitmap = if (validDims && cursor.rgba != null && cursor.rgba.size.toLong() >= neededBytes) {
            val pixelCount = cursor.width * cursor.height
            val argb = IntArray(pixelCount)
            OverlayPixelBuffer.rgbaBytesToArgbInts(cursor.rgba, argb, pixelCount)
            Bitmap.createBitmap(argb, cursor.width, cursor.height, Bitmap.Config.ARGB_8888)
        } else {
            null
        }

        lastCursorShapeId = cursor.shapeId
        val state = OverlayCursorState(
            shapeId = cursor.shapeId,
            visible = cursor.visible,
            standardKind = cursor.standardKind,
            width = cursor.width,
            height = cursor.height,
            hotspotX = cursor.hotspotX,
            hotspotY = cursor.hotspotY,
            bitmap = nextBitmap,
        )
        cursorState = state
        state
    }

    fun currentBitmap(): Bitmap? = synchronized(lock) {
        publishedBitmap?.takeIf { pixelBuffer.hasVisibleContent }
    }

    fun currentCursor(): OverlayCursorState? = synchronized(lock) { cursorState }

    private fun createSnapshotLocked(): Bitmap? {
        val w = pixelBuffer.width
        val h = pixelBuffer.height
        if (w <= 0 || h <= 0) return null
        val snapshot = Bitmap.createBitmap(pixelBuffer.argbPixels, 0, w, w, h, Bitmap.Config.ARGB_8888)
        publishedBitmap = snapshot
        return snapshot
    }

    override fun close() = synchronized(lock) {
        pixelBuffer.clearToTransparent()
        publishedBitmap = null
        cursorState = null
        lastCursorShapeId = -1L
    }
}
