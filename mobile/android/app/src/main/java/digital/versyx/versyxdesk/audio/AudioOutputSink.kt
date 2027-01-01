package digital.versyx.versyxdesk.audio

import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import java.io.Closeable

interface AudioOutputSink : Closeable {
    val backendName: String
    fun start(): Boolean
    fun stop()
    fun writePcm(samples: FloatArray, count: Int = samples.size): Int
    fun setGain(gain: Float)
    fun flush()
    fun queuedFrames(): Int
}

class OboeAudioSink : AudioOutputSink {
    override val backendName: String = "Oboe"
    private val lock = Any()
    private var handle: Long = if (OboeNativeBridge.isAvailable()) {
        OboeNativeBridge.nativeCreate()
    } else {
        0L
    }

    override fun start(): Boolean = synchronized(lock) {
        val h = handle
        if (h == 0L) return false
        OboeNativeBridge.nativeStart(h)
    }

    override fun stop() = synchronized(lock) {
        val h = handle
        if (h != 0L) {
            OboeNativeBridge.nativeStop(h)
        }
    }

    override fun writePcm(samples: FloatArray, count: Int): Int = synchronized(lock) {
        val h = handle
        if (h == 0L || count <= 0) return 0
        OboeNativeBridge.nativeWritePcm(h, samples, minOf(count, samples.size))
    }

    override fun setGain(gain: Float) = synchronized(lock) {
        val h = handle
        if (h != 0L) {
            OboeNativeBridge.nativeSetGain(h, gain.coerceIn(0f, 1f))
        }
    }

    override fun flush() = synchronized(lock) {
        val h = handle
        if (h != 0L) {
            OboeNativeBridge.nativeFlush(h)
        }
    }

    override fun queuedFrames(): Int = synchronized(lock) {
        val h = handle
        if (h != 0L) OboeNativeBridge.nativeGetQueuedFrames(h) else 0
    }

    override fun close() = synchronized(lock) {
        val h = handle
        handle = 0L
        if (h != 0L) {
            OboeNativeBridge.nativeDestroy(h)
        }
    }
}

/**
 * Pure-Kotlin low-latency `AudioTrack` (`PERFORMANCE_MODE_LOW_LATENCY`, 48 kHz stereo float PCM)
 * fallback automatically used when the native Oboe library is unavailable or declines to open.
 */
class AudioTrackAudioSink : AudioOutputSink {
    override val backendName: String = "AudioTrack"
    private var track: AudioTrack? = null
    @Volatile
    private var currentGain: Float = 1f

    override fun start(): Boolean {
        if (track != null) {
            runCatching { track?.play() }
            return true
        }
        return runCatching {
            val minBuf = AudioTrack.getMinBufferSize(
                SAMPLE_RATE,
                AudioFormat.CHANNEL_OUT_STEREO,
                AudioFormat.ENCODING_PCM_FLOAT,
            ).coerceAtLeast(FRAME_BYTES * 2)

            val built = AudioTrack.Builder()
                .setAudioAttributes(
                    AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_MEDIA)
                        .setContentType(AudioAttributes.CONTENT_TYPE_UNKNOWN)
                        .build(),
                )
                .setAudioFormat(
                    AudioFormat.Builder()
                        .setSampleRate(SAMPLE_RATE)
                        .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
                        .setEncoding(AudioFormat.ENCODING_PCM_FLOAT)
                        .build(),
                )
                .setTransferMode(AudioTrack.MODE_STREAM)
                .setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY)
                .setBufferSizeInBytes(minBuf * 2)
                .build()
            built.setVolume(currentGain)
            built.play()
            track = built
            true
        }.getOrDefault(false)
    }

    override fun stop() {
        runCatching {
            track?.pause()
            track?.flush()
        }
    }

    override fun writePcm(samples: FloatArray, count: Int): Int {
        val active = track ?: return 0
        val len = minOf(count, samples.size)
        if (len <= 0) return 0
        return runCatching {
            active.write(samples, 0, len, AudioTrack.WRITE_NON_BLOCKING).coerceAtLeast(0)
        }.getOrDefault(0)
    }

    override fun setGain(gain: Float) {
        val clamped = gain.coerceIn(0f, 1f)
        currentGain = clamped
        runCatching { track?.setVolume(clamped) }
    }

    override fun flush() {
        runCatching { track?.flush() }
    }

    override fun queuedFrames(): Int = 0

    override fun close() {
        val active = track ?: return
        track = null
        runCatching { active.stop() }
        runCatching { active.release() }
    }

    companion object {
        const val SAMPLE_RATE = 48_000
        private const val FRAME_BYTES = 960 * 2 * 4 // 20 ms stereo float
    }
}

fun createBestAudioOutputSink(preferOboe: Boolean = OboeNativeBridge.isAvailable()): AudioOutputSink {
    if (preferOboe && OboeNativeBridge.isAvailable()) {
        val oboe = OboeAudioSink()
        if (oboe.start()) {
            return oboe
        }
        oboe.close()
    }
    return AudioTrackAudioSink()
}
