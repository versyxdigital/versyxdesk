package digital.versyx.versyxdesk.audio

/**
 * JNI bridge to `libversyx_oboe.so` (`app/src/main/cpp/oboe_audio_engine.cpp`).
 * Gracefully reports [isAvailable] = `false` if the native library cannot be loaded (e.g. JVM unit
 * tests or unsupported ABI) so [MobileAudioPlayer] falls back cleanly to low-latency `AudioTrack`.
 */
object OboeNativeBridge {
    private val loaded: Boolean = try {
        System.loadLibrary("versyx_oboe")
        true
    } catch (_: UnsatisfiedLinkError) {
        false
    } catch (_: SecurityException) {
        false
    }

    fun isAvailable(): Boolean = loaded

    external fun nativeCreate(): Long
    external fun nativeStart(handle: Long): Boolean
    external fun nativeStop(handle: Long)
    external fun nativeDestroy(handle: Long)
    external fun nativeWritePcm(handle: Long, pcm: FloatArray, sampleCount: Int): Int
    external fun nativeSetGain(handle: Long, gain: Float)
    external fun nativeFlush(handle: Long)
    external fun nativeGetQueuedFrames(handle: Long): Int
    external fun nativeGetUnderrunCount(handle: Long): Long
}
