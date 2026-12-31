package digital.versyx.versyxdesk.media

import digital.versyx.versyxdesk.FakeDesktopSessionHandle
import digital.versyx.versyxdesk.FakeMobileCoreBridge
import digital.versyx.versyxdesk.core.ActiveVideoCodec
import digital.versyx.versyxdesk.core.EncodedVideoFrame
import digital.versyx.versyxdesk.core.VideoCodecPreference
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class HardwareVideoDecoderStateTest {

    @Test
    fun dropsPFramesUntilIdrWithParameterSetsArrives() {
        val bridge = FakeMobileCoreBridge()
        val sm = VideoDecodeStateMachine()
        sm.onSurfaceChanged(hasValidSurface = true)

        // P-frame without SPS/PPS -> must drop until IDR arrives.
        val pFrame = EncodedVideoFrame(
            monitorIndex = 0,
            codec = ActiveVideoCodec.H264,
            width = 1920,
            height = 1080,
            seq = 1,
            isKeyframe = false,
            bitrateKbps = 4000,
            annexB = byteArrayOf(0, 0, 0, 1, 0x41, 0x9A.toByte()),
        )
        val parsedP = bridge.parseAnnexBAccessUnit(ActiveVideoCodec.H264, pFrame.annexB)
        assertEquals(VideoDecodeStateMachine.Action.DropUntilIdr, sm.processFrame(pFrame, parsedP, true))

        // Keyframe carrying SPS + PPS + IDR -> triggers ConfigureAndDecode with CSD-0/CSD-1.
        val idrFrame = pFrame.copy(
            seq = 2,
            isKeyframe = true,
            annexB = byteArrayOf(0, 0, 0, 1, 0x67, 0x42, 0, 0, 0, 1, 0x65, 0x88.toByte()),
        )
        val parsedIdr = bridge.parseAnnexBAccessUnit(ActiveVideoCodec.H264, idrFrame.annexB)
        val cfgAction = sm.processFrame(idrFrame, parsedIdr, true)
        assertTrue(cfgAction is VideoDecodeStateMachine.Action.ConfigureAndDecode)
        val cfg = cfgAction as VideoDecodeStateMachine.Action.ConfigureAndDecode
        assertTrue(cfg.csd0.isNotEmpty())
        assertTrue(cfg.csd1.isNotEmpty())

        // Subsequent P-frame now decodes directly without reconfiguring.
        val nextAction = sm.processFrame(pFrame.copy(seq = 3), parsedP, true)
        assertTrue(nextAction is VideoDecodeStateMachine.Action.Decode)
    }

    @Test
    fun surfaceChangeAndCodecFaultRequireFreshKeyframes() {
        val bridge = FakeMobileCoreBridge()
        val sm = VideoDecodeStateMachine()
        sm.onSurfaceChanged(true)

        val idr = EncodedVideoFrame(
            0, ActiveVideoCodec.H264, 1920, 1080, 1, true, 4000,
            byteArrayOf(0, 0, 0, 1, 0x67, 0x42, 0, 0, 0, 1, 0x65),
        )
        val p = idr.copy(seq = 2, isKeyframe = false, annexB = byteArrayOf(0, 0, 0, 1, 0x41))

        assertTrue(sm.processFrame(idr, bridge.parseAnnexBAccessUnit(ActiveVideoCodec.H264, idr.annexB), true) is VideoDecodeStateMachine.Action.ConfigureAndDecode)

        // Surface recreated after rotation -> P-frames dropped until next IDR reconfigures codec.
        sm.onSurfaceChanged(true)
        assertEquals(VideoDecodeStateMachine.Action.DropUntilIdr, sm.processFrame(p, bridge.parseAnnexBAccessUnit(ActiveVideoCodec.H264, p.annexB), true))

        // Codec fault resets configured codec cleanly.
        sm.onCodecFault()
        assertTrue(sm.awaitingIdr)
        assertEquals(null, sm.configuredCodec)
    }

    @Test
    fun decodeErrorEscalatesAfterFiveConsecutiveFaults() {
        val session = FakeDesktopSessionHandle()
        repeat(4) {
            assertEquals(VideoCodecPreference.AUTO, session.reportVideoDecodeError(0))
        }
        // 5th consecutive error steps down codec.
        assertEquals(VideoCodecPreference.H264, session.reportVideoDecodeError(0))
        session.reportVideoDecodeOk()
        assertEquals(0, session.decodeErrorCount)
    }

    @Test
    fun hardwareCodecFilterRejectsGoogleAndAndroidSoftwareDecoders() {
        assertFalse(HardwareVideoDecoder.isHardwareDecoderName("OMX.google.h264.decoder"))
        assertFalse(HardwareVideoDecoder.isHardwareDecoderName("c2.android.avc.decoder"))
        assertFalse(HardwareVideoDecoder.isHardwareDecoderName("c2.android.hevc.decoder"))
        assertTrue(HardwareVideoDecoder.isHardwareDecoderName("c2.qti.avc.decoder"))
        assertTrue(HardwareVideoDecoder.isHardwareDecoderName("c2.exynos.hevc.decoder"))
        assertTrue(HardwareVideoDecoder.isHardwareDecoderName("OMX.MTK.VIDEO.DECODER.AVC"))
        assertFalse(HardwareVideoDecoder.isHardwareDecoderName("c2.vendor.avc", isHardwareAcceleratedFlag = false))
    }

    @Test
    fun exactCsdByteChangeTriggersReconfigureWithoutHashCollisionRisk() {
        val bridge = FakeMobileCoreBridge()
        val sm = VideoDecodeStateMachine()
        sm.onSurfaceChanged(true)

        val idr1 = EncodedVideoFrame(
            0, ActiveVideoCodec.H264, 1920, 1080, 1, true, 4000,
            byteArrayOf(0, 0, 0, 1, 0x67, 0x42, 0x00, 0x1E, 0, 0, 0, 1, 0x65),
        )
        val parsed1 = bridge.parseAnnexBAccessUnit(ActiveVideoCodec.H264, idr1.annexB)
        assertTrue(sm.processFrame(idr1, parsed1, true) is VideoDecodeStateMachine.Action.ConfigureAndDecode)

        // Identical CSD on next IDR -> Decode directly without reconfiguring codec.
        assertTrue(sm.processFrame(idr1.copy(seq = 2), parsed1, true) is VideoDecodeStateMachine.Action.Decode)

        // Modified CSD bytes with same resolution -> triggers ConfigureAndDecode cleanly.
        val modifiedParsed = parsed1.copy(csd0 = byteArrayOf(0, 0, 0, 1, 0x67, 0x64, 0x00, 0x28))
        assertTrue(
            sm.processFrame(idr1.copy(seq = 3), modifiedParsed, true)
                is VideoDecodeStateMachine.Action.ConfigureAndDecode,
        )
    }
}
