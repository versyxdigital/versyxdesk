package digital.versyx.versyxdesk.audio

import digital.versyx.versyxdesk.core.IncomingAudioPacket
import digital.versyx.versyxdesk.core.MobileCoreBridge
import digital.versyx.versyxdesk.core.OpusDecoderHandle
import java.io.Closeable
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger

/**
 * Low-latency 48 kHz stereo remote audio engine supporting Versyx Native v2 Opus packets (with
 * bounded Packet Loss Concealment on sequence gaps) and Direct RDP `RDPSND` 48 kHz float PCM.
 * Outputs through native Oboe (`OboeAudioSink`) with automatic low-latency `AudioTrack` fallback.
 */
class MobileAudioPlayer(
    private val coreBridge: MobileCoreBridge,
    private val sinkFactory: () -> AudioOutputSink = { createBestAudioOutputSink() },
) : Closeable {

    private val lock = Any()
    private var opusDecoder: OpusDecoderHandle? = null
    private var sink: AudioOutputSink? = null

    private val started = AtomicBoolean(false)
    private val muted = AtomicBoolean(false)
    @Volatile
    private var userVolume: Float = 1.0f
    @Volatile
    private var focusState: AudioFocusState = AudioFocusState.GAINED

    private var lastOpusSeq: Long = -1L
    private val plcFramesGenerated = AtomicInteger(0)
    private val jitterTrimsPerformed = AtomicInteger(0)

    val activeBackendName: String
        get() = synchronized(lock) { sink?.backendName ?: "Stopped" }

    val totalPlcFrames: Int get() = plcFramesGenerated.get()
    val totalJitterTrims: Int get() = jitterTrimsPerformed.get()

    fun start(): Boolean = synchronized(lock) {
        if (started.get()) return true
        val output = sink ?: sinkFactory().also { sink = it }
        if (!output.start()) {
            return false
        }
        if (opusDecoder == null) {
            opusDecoder = runCatching { coreBridge.createOpusDecoder() }.getOrNull()
        }
        lastOpusSeq = -1L
        started.set(true)
        applyEffectiveGainLocked()
        true
    }

    fun stop() = synchronized(lock) {
        started.set(false)
        lastOpusSeq = -1L
        sink?.stop()
        runCatching { opusDecoder?.reset() }
    }

    fun setMuted(isMuted: Boolean) = synchronized(lock) {
        muted.set(isMuted)
        if (isMuted) {
            sink?.flush()
        }
        applyEffectiveGainLocked()
    }

    fun isMuted(): Boolean = muted.get()

    fun setVolume(volume: Float) = synchronized(lock) {
        userVolume = volume.coerceIn(0f, 1f)
        applyEffectiveGainLocked()
    }

    fun onFocusStateChanged(newState: AudioFocusState) = synchronized(lock) {
        focusState = newState
        if (newState == AudioFocusState.LOST) {
            sink?.flush()
        }
        applyEffectiveGainLocked()
    }

    fun onBecomingNoisy() {
        setMuted(true)
    }

    fun enqueuePacket(packet: IncomingAudioPacket) = synchronized(lock) {
        if (!started.get() || muted.get() || focusState == AudioFocusState.LOST) return
        val activeSink = sink ?: return

        // Trim jitter buffer if queued playback exceeds 140 ms (6,720 frames @ 48 kHz).
        if (activeSink.queuedFrames() > MAX_QUEUED_FRAMES_48K) {
            activeSink.flush()
            jitterTrimsPerformed.incrementAndGet()
        }

        when (packet) {
            is IncomingAudioPacket.Opus -> {
                val decoder = opusDecoder ?: runCatching { coreBridge.createOpusDecoder() }
                    .getOrNull()
                    ?.also { opusDecoder = it }
                    ?: return

                if (lastOpusSeq >= 0 && packet.seq > lastOpusSeq + 1) {
                    val missing = (packet.seq - lastOpusSeq - 1)
                        .coerceAtMost(MAX_CONSECUTIVE_PLC_FRAMES.toLong())
                        .toInt()
                    repeat(missing) {
                        val plc = runCatching { decoder.decodePlc() }.getOrNull()
                        if (plc != null && plc.isNotEmpty()) {
                            activeSink.writePcm(plc, plc.size)
                            plcFramesGenerated.incrementAndGet()
                        }
                    }
                }
                lastOpusSeq = packet.seq
                val decoded = runCatching { decoder.decodeFrame(packet.payload) }.getOrNull()
                if (decoded != null && decoded.isNotEmpty()) {
                    activeSink.writePcm(decoded, decoded.size)
                }
            }
            is IncomingAudioPacket.PcmStereo48k -> {
                if (packet.samples.isNotEmpty()) {
                    activeSink.writePcm(packet.samples, packet.samples.size)
                }
            }
        }
    }

    fun effectiveGain(): Float {
        if (muted.get()) return 0f
        return when (focusState) {
            AudioFocusState.GAINED -> userVolume
            AudioFocusState.DUCKED -> userVolume * DUCK_MULTIPLIER
            AudioFocusState.LOST -> 0f
        }
    }

    private fun applyEffectiveGainLocked() {
        sink?.setGain(effectiveGain())
    }

    override fun close() = synchronized(lock) {
        started.set(false)
        lastOpusSeq = -1L
        runCatching { sink?.close() }
        runCatching { opusDecoder?.close() }
        sink = null
        opusDecoder = null
    }

    companion object {
        const val MAX_CONSECUTIVE_PLC_FRAMES = 3
        const val MAX_QUEUED_FRAMES_48K = 6_720 // 140 ms @ 48 kHz
        const val DUCK_MULTIPLIER = 0.25f
    }
}
