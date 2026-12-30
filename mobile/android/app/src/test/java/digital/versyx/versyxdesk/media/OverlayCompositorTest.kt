package digital.versyx.versyxdesk.media

import digital.versyx.versyxdesk.core.DirtyTilePatch
import digital.versyx.versyxdesk.core.MoveRectPatch
import digital.versyx.versyxdesk.core.RgbaDesktopFrame
import digital.versyx.versyxdesk.core.TileOverlayFrame
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class OverlayCompositorTest {

    @Test
    fun fullRgbaFrameConvertsToArgbAccurately() {
        val buffer = OverlayPixelBuffer()
        // 2x1 RGBA: pixel 0 = red (255, 0, 0, 255), pixel 1 = semi-transparent green (0, 255, 0, 128)
        val rgba = byteArrayOf(
            0xFF.toByte(), 0x00, 0x00, 0xFF.toByte(),
            0x00, 0xFF.toByte(), 0x00, 0x80.toByte(),
        )
        val ok = buffer.applyRgbaFrame(RgbaDesktopFrame(0, 2, 1, 1L, rgba))
        assertTrue(ok)
        assertTrue(buffer.hasVisibleContent)
        assertEquals(0xFFFF0000.toInt(), buffer.argbPixels[0])
        assertEquals(0x8000FF00.toInt(), buffer.argbPixels[1])
    }

    @Test
    fun tileOverlayBlitsMoveRectsAndClipsOutOfBoundsTilesSafely() {
        val buffer = OverlayPixelBuffer()
        val bluePixel = byteArrayOf(0x00, 0x00, 0xFF.toByte(), 0xFF.toByte())
        val firstOverlay = TileOverlayFrame(
            monitorIndex = 0,
            frameWidth = 4,
            frameHeight = 4,
            seq = 1L,
            isFullFrame = true,
            moves = emptyList(),
            tiles = listOf(DirtyTilePatch(x = 0, y = 0, width = 1, height = 1, rgba = bluePixel)),
        )
        assertTrue(buffer.applyTileOverlay(firstOverlay))
        assertEquals(0xFF0000FF.toInt(), buffer.argbPixels[0])

        // Move pixel (0,0) -> (2,2) and also apply a partially out-of-bounds tile at (3,3) of size 2x2.
        val red2x2 = ByteArray(2 * 2 * 4) { idx ->
            when (idx % 4) {
                0, 3 -> 0xFF.toByte()
                else -> 0x00
            }
        }
        val secondOverlay = TileOverlayFrame(
            monitorIndex = 0,
            frameWidth = 4,
            frameHeight = 4,
            seq = 2L,
            isFullFrame = false,
            moves = listOf(MoveRectPatch(srcX = 0, srcY = 0, dstX = 2, dstY = 2, width = 1, height = 1)),
            tiles = listOf(DirtyTilePatch(x = 3, y = 3, width = 2, height = 2, rgba = red2x2)),
        )
        assertTrue(buffer.applyTileOverlay(secondOverlay))
        assertEquals(0xFF0000FF.toInt(), buffer.argbPixels[2 * 4 + 2])
        assertEquals(0xFFFF0000.toInt(), buffer.argbPixels[3 * 4 + 3])

        // Clear to transparent on fresh video keyframe.
        buffer.clearToTransparent()
        assertFalse(buffer.hasVisibleContent)
        assertEquals(0, buffer.argbPixels[2 * 4 + 2])
    }

    @Test
    fun rejectsMalformedUndersizedRgbaFrameAndNegativeTileCoords() {
        val buffer = OverlayPixelBuffer()
        assertFalse(buffer.applyRgbaFrame(RgbaDesktopFrame(0, 10, 10, 1L, ByteArray(16))))

        val negativeTile = TileOverlayFrame(
            monitorIndex = 0,
            frameWidth = 4,
            frameHeight = 4,
            seq = 3L,
            isFullFrame = true,
            moves = emptyList(),
            tiles = listOf(DirtyTilePatch(x = -2, y = -1, width = 1, height = 1, rgba = ByteArray(4) { 0xFF.toByte() })),
        )
        assertTrue(buffer.applyTileOverlay(negativeTile))
        assertFalse(buffer.hasVisibleContent)
    }
}
