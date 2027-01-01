package digital.versyx.versyxdesk.audio

import digital.versyx.versyxdesk.FakeMobileCoreBridge
import digital.versyx.versyxdesk.core.IncomingAudioPacket
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class MobileAudioPlayerTest {

    private class FakeAudioOutputSink : AudioOutputSink {
        override val backendName: String = "FakeAudioTrack"
        var started = false
        var currentGain: Float = 1f
        var flushCount = 0
        var writtenSamples = 0
        var simulatedQueuedFrames = 0
        var closed = false

        override fun start(): Boolean {
            started = true
            return true
        }

        override fun stop() {
            started = false
        }

        override fun writePcm(samples: FloatArray, count: Int): Int {
            writtenSamples += count
            return count
        }

        override fun setGain(gain: Float) {
            this.currentGain = gain
        }

        override fun flush() {
            flushCount += 1
            simulatedQueuedFrames = 0
        }

        override fun queuedFrames(): Int = simulatedQueuedFrames

        override fun close() {
            closed = true
        }
    }

    @Test
    fun opusGapInjectsBoundedPlcAndRdpPcmPassesThrough() {
        val bridge = FakeMobileCoreBridge()
        val sink = FakeAudioOutputSink()
        val player = MobileAudioPlayer(bridge) { sink }

        assertTrue(player.start())
        assertEquals("FakeAudioTrack", player.activeBackendName)

        // Packet seq=1 decoded normally.
        player.enqueuePacket(IncomingAudioPacket.Opus(seq = 1, payload = byteArrayOf(1, 2, 3)))
        assertEquals(0, player.totalPlcFrames)
        assertEquals(1920, sink.writtenSamples)

        // Duplicate seq=1 and late out-of-order seq=0 are dropped quietly without rewinding.
        player.enqueuePacket(IncomingAudioPacket.Opus(seq = 1, payload = byteArrayOf(1, 2, 3)))
        player.enqueuePacket(IncomingAudioPacket.Opus(seq = 0, payload = byteArrayOf(1, 2, 3)))
        assertEquals(1920, sink.writtenSamples)

        // Small gap seq=1 -> seq=5 (3 missing frames) -> 3 PLC frames + 1 live frame.
        player.enqueuePacket(IncomingAudioPacket.Opus(seq = 5, payload = byteArrayOf(4, 5, 6)))
        assertEquals(3, player.totalPlcFrames)
        assertEquals(1920 * 5, sink.writtenSamples)

        // Large gap seq=5 -> seq=20 (> 3 missing) -> resets decoder and decodes live frame without stale PLC burst.
        player.enqueuePacket(IncomingAudioPacket.Opus(seq = 20, payload = byteArrayOf(7, 8, 9)))
        assertEquals(3, player.totalPlcFrames)
        assertEquals(1920 * 6, sink.writtenSamples)

        // Direct RDP 48 kHz PCM packet writes straight through without invoking Opus decoder.
        val pcmBefore = sink.writtenSamples
        player.enqueuePacket(IncomingAudioPacket.PcmStereo48k(seq = 21, samples = FloatArray(960) { 0.25f }))
        assertEquals(pcmBefore + 960, sink.writtenSamples)

        player.close()
        assertTrue(sink.closed)
    }

    @Test
    fun focusDuckingBecomingNoisyAndJitterTrimBehaveCleanly() {
        val bridge = FakeMobileCoreBridge()
        val sink = FakeAudioOutputSink()
        val player = MobileAudioPlayer(bridge) { sink }
        player.start()
        player.setVolume(0.8f)
        assertEquals(0.8f, sink.currentGain, 0.001f)

        // Transient duck lowers gain to 25% of user volume.
        player.onFocusStateChanged(AudioFocusState.DUCKED)
        assertEquals(0.2f, sink.currentGain, 0.001f)

        // Focus restored.
        player.onFocusStateChanged(AudioFocusState.GAINED)
        assertEquals(0.8f, sink.currentGain, 0.001f)

        // Simulated queued latency > 250 ms triggers jitter trim safety flush before writing.
        sink.simulatedQueuedFrames = MobileAudioPlayer.MAX_QUEUED_FRAMES_48K + 500
        player.enqueuePacket(IncomingAudioPacket.PcmStereo48k(seq = 1, samples = FloatArray(16)))
        assertEquals(1, player.totalJitterTrims)
        assertEquals(1, sink.flushCount)

        // ACTION_AUDIO_BECOMING_NOISY immediately mutes and drops gain to 0.
        player.onBecomingNoisy()
        assertTrue(player.isMuted())
        assertEquals(0f, sink.currentGain, 0.001f)

        // Enqueued packets while muted are dropped cleanly.
        val writtenBeforeMute = sink.writtenSamples
        player.enqueuePacket(IncomingAudioPacket.PcmStereo48k(seq = 2, samples = FloatArray(16)))
        assertEquals(writtenBeforeMute, sink.writtenSamples)
        assertFalse(OboeNativeBridge.isAvailable())
    }
}
