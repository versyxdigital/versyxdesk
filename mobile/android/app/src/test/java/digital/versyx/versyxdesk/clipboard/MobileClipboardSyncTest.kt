package digital.versyx.versyxdesk.clipboard

import digital.versyx.versyxdesk.FakeMobileCoreBridge
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class MobileClipboardSyncTest {

    @Test
    fun textAndRgbaImageEchoSuppressionPreventsBounceLoops() {
        val bridge = FakeMobileCoreBridge().apply {
            // Simulate identical RGBA pixels producing the same canonical SHA-256 even if PNG bytes differ.
            customImageHashOverride = { bytes ->
                if (bytes.firstOrNull() == 0x89.toByte()) "canonical-rgba-hash-01" else "other-hash"
            }
        }
        val sentTexts = mutableListOf<String>()
        val sentImages = mutableListOf<ByteArray>()
        var allowed = true
        var autoSync = true

        val sync = MobileClipboardSync(
            context = null,
            coreBridge = bridge,
            onSendTextToRemote = { sentTexts += it },
            onSendImagePngToRemote = { sentImages += it },
            isClipboardAllowed = { allowed },
            isClipboardImageSupported = { true },
            isAutoSyncEnabled = { autoSync },
        )

        // Remote text sets lastSyncedText so local push of the exact same text does NOT bounce back
        assertTrue(sync.onRemoteClipboardText("Hello VersyxDesk"))
        assertFalse(sync.pushLocalTextIfChanged("Hello VersyxDesk"))
        assertTrue(sentTexts.isEmpty())

        // New local text dispatches once, duplicate suppressed
        assertTrue(sync.pushLocalTextIfChanged("Updated text"))
        assertFalse(sync.pushLocalTextIfChanged("Updated text"))
        assertEquals(listOf("Updated text"), sentTexts)

        // Remote PNG sets canonical RGBA hash -> re-encoded local PNG with same RGBA pixels is suppressed!
        val remotePng = byteArrayOf(0x89.toByte(), 0x50, 0x4E, 0x47, 0x01)
        val reencodedPng = byteArrayOf(0x89.toByte(), 0x50, 0x4E, 0x47, 0x99.toByte())
        assertTrue(sync.onRemoteClipboardImage(remotePng))
        assertFalse(sync.pushLocalPngIfChanged(reencodedPng))
        assertTrue(sentImages.isEmpty())

        // Disabled clipboard policy blocks both text and image pushes
        allowed = false
        assertFalse(sync.pushLocalTextIfChanged("Should be blocked"))
        assertFalse(sync.pushLocalPngIfChanged(byteArrayOf(0x01, 0x02)))
        assertEquals(1, sentTexts.size)
        assertTrue(sentImages.isEmpty())

        // autoSync=false blocks incoming remote overwrites
        allowed = true
        autoSync = false
        assertFalse(sync.onRemoteClipboardText("Ignored while paused"))
    }
}
