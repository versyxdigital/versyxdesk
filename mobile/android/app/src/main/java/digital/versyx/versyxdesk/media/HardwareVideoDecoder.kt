package digital.versyx.versyxdesk.media

import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaCodecList
import android.media.MediaFormat
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.SystemClock
import android.view.Surface
import digital.versyx.versyxdesk.core.ActiveVideoCodec
import digital.versyx.versyxdesk.core.EncodedVideoFrame
import digital.versyx.versyxdesk.core.MobileCoreBridge
import digital.versyx.versyxdesk.core.ParsedVideoAccessUnit
import digital.versyx.versyxdesk.core.VideoCodecPreference
import java.io.Closeable
import java.nio.ByteBuffer
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean

data class DeviceVideoDecodeCapabilities(
    val hardwareH264: Boolean,
    val hardwareHevc: Boolean,
    val h264DecoderName: String? = null,
    val hevcDecoderName: String? = null,
)

/**
 * Pure-Kotlin state machine governing Annex-B CSD initialization, waiting-for-IDR gating,
 * reconfiguration detection, and `reportVideoDecodeError` escalation so decode lifecycle rules
 * are 100% unit-testable on JVM CI without Android hardware codecs.
 */
class VideoDecodeStateMachine {
    var configuredCodec: ActiveVideoCodec? = null
        private set
    var configuredWidth: Int = 0
        private set
    var configuredHeight: Int = 0
        private set
    var awaitingIdr: Boolean = true
        private set
    var surfaceGeneration: Int = 0
        private set
    private var configuredSurfaceGen: Int = -1
    private var lastCsd0: ByteArray = ByteArray(0)
    private var lastCsd1: ByteArray = ByteArray(0)

    sealed class Action {
        data object DropUntilIdr : Action()
        data class ConfigureAndDecode(
            val codec: ActiveVideoCodec,
            val width: Int,
            val height: Int,
            val csd0: ByteArray,
            val csd1: ByteArray,
            val annexB: ByteArray,
            val isKeyframe: Boolean,
        ) : Action()
        data class Decode(
            val annexB: ByteArray,
            val isKeyframe: Boolean,
        ) : Action()
    }

    fun onSurfaceChanged(hasValidSurface: Boolean) {
        surfaceGeneration += 1
        awaitingIdr = true
        if (!hasValidSurface) {
            configuredCodec = null
            configuredSurfaceGen = -1
        }
    }

    fun onFrameDroppedRequireIdr() {
        awaitingIdr = true
    }

    fun onCodecFault() {
        configuredCodec = null
        configuredSurfaceGen = -1
        awaitingIdr = true
    }

    fun processFrame(
        frame: EncodedVideoFrame,
        parsed: ParsedVideoAccessUnit,
        hasValidSurface: Boolean,
    ): Action {
        if (!hasValidSurface || frame.codec == ActiveVideoCodec.TILES) {
            return Action.DropUntilIdr
        }
        val csdChanged = parsed.hasParameterSets &&
            (!parsed.csd0.contentEquals(lastCsd0) || !parsed.csd1.contentEquals(lastCsd1))
        val needsConfigure = configuredCodec != frame.codec ||
            configuredWidth != frame.width ||
            configuredHeight != frame.height ||
            configuredSurfaceGen != surfaceGeneration ||
            csdChanged

        if (needsConfigure) {
            if (!parsed.hasParameterSets || (!parsed.isIdr && !frame.isKeyframe)) {
                awaitingIdr = true
                return Action.DropUntilIdr
            }
            configuredCodec = frame.codec
            configuredWidth = frame.width
            configuredHeight = frame.height
            configuredSurfaceGen = surfaceGeneration
            lastCsd0 = parsed.csd0.copyOf()
            lastCsd1 = parsed.csd1.copyOf()
            awaitingIdr = false
            return Action.ConfigureAndDecode(
                codec = frame.codec,
                width = frame.width,
                height = frame.height,
                csd0 = parsed.csd0,
                csd1 = parsed.csd1,
                annexB = frame.annexB,
                isKeyframe = true,
            )
        }

        if (awaitingIdr) {
            if (!parsed.isIdr && !frame.isKeyframe) {
                return Action.DropUntilIdr
            }
            awaitingIdr = false
        }

        return Action.Decode(
            annexB = frame.annexB,
            isKeyframe = parsed.isIdr || frame.isKeyframe,
        )
    }
}

/**
 * Zero-copy hardware H.264/HEVC `MediaCodec` decoder rendering directly onto a `SurfaceView`
 * hardware `Surface`. Runs on an isolated `HandlerThread` so UniFFI video callbacks never stall.
 *
 * Enforces Android `SurfaceHolder.Callback.surfaceDestroyed` synchronous teardown via
 * [detachSurfaceSync], avoids redundant codec resets on identical-`Surface` layout/pinch updates,
 * throttles IDR keyframe requests, and refuses silent software-decoder fallback.
 */
class HardwareVideoDecoder(
    private val coreBridge: MobileCoreBridge,
    private val onRequestKeyframe: () -> Unit,
    private val onDecodeOk: () -> Unit,
    private val onDecodeError: (monitorIndex: Int) -> VideoCodecPreference?,
    private val onVideoKeyframeRendered: () -> Unit = {},
) : Closeable {

    private val stateMachine = VideoDecodeStateMachine()
    private val decodeThread = HandlerThread("vxd-video-decode").apply { start() }
    private val handler = Handler(decodeThread.looper)
    private val closed = AtomicBoolean(false)
    private val queueLock = Any()
    private val pendingQueue = ArrayBlockingQueue<EncodedVideoFrame>(MAX_QUEUE_FRAMES)
    private val dropRecoveryPending = AtomicBoolean(false)

    private var surface: Surface? = null
    private var mediaCodec: MediaCodec? = null
    private var ptsUsCounter: Long = 0L
    private var pendingIdrPtsUs: Long = -1L
    private var lastKeyframeRequestMs: Long = 0L

    fun attachSurface(newSurface: Surface?) {
        if (closed.get()) return
        if (newSurface == null) {
            detachSurfaceSync()
            return
        }
        handler.post {
            if (closed.get()) return@post
            // Do not tear down or reconfigure MediaCodec when the same valid Surface merely resizes
            // during pinch-to-zoom or keyboard-inset panning.
            if (surface === newSurface && newSurface.isValid && mediaCodec != null) {
                return@post
            }
            surface = newSurface
            val valid = newSurface.isValid
            releaseCodecLocked()
            stateMachine.onSurfaceChanged(valid)
            if (valid) {
                requestKeyframeThrottled(force = true)
            }
        }
    }

    /**
     * Synchronously releases the active `MediaCodec` before Android's `surfaceDestroyed` callback
     * returns so the hardware decoder never writes to an abandoned `BufferQueue`.
     */
    fun detachSurfaceSync() {
        if (closed.get()) return
        synchronized(queueLock) {
            pendingQueue.clear()
        }
        if (Thread.currentThread() === decodeThread) {
            releaseCodecLocked()
            surface = null
            stateMachine.onSurfaceChanged(false)
            return
        }
        val latch = CountDownLatch(1)
        val posted = handler.post {
            try {
                releaseCodecLocked()
                surface = null
                stateMachine.onSurfaceChanged(false)
            } finally {
                latch.countDown()
            }
        }
        if (posted) {
            runCatching { latch.await(SURFACE_DETACH_TIMEOUT_MS, TimeUnit.MILLISECONDS) }
        }
    }

    fun submitFrame(frame: EncodedVideoFrame) {
        if (closed.get() || frame.codec == ActiveVideoCodec.TILES) return
        val enqueued = synchronized(queueLock) {
            if (frame.isKeyframe) {
                // Fresh IDR immediately supersedes any stale queued frames and clears drop debt.
                pendingQueue.clear()
                dropRecoveryPending.set(false)
                pendingQueue.offer(frame)
            } else {
                if (pendingQueue.remainingCapacity() == 0) {
                    // Never silently discard a P-frame without resetting GOP state to await IDR.
                    pendingQueue.clear()
                    dropRecoveryPending.set(true)
                    false
                } else {
                    pendingQueue.offer(frame)
                }
            }
        }
        if (enqueued || dropRecoveryPending.get()) {
            handler.post { drainQueueLocked() }
        }
    }

    fun reset() {
        if (closed.get()) return
        synchronized(queueLock) {
            pendingQueue.clear()
        }
        handler.post {
            releaseCodecLocked()
            stateMachine.onCodecFault()
        }
    }

    private fun drainQueueLocked() {
        if (closed.get()) return
        if (dropRecoveryPending.compareAndSet(true, false)) {
            stateMachine.onFrameDroppedRequireIdr()
            requestKeyframeThrottled(force = false)
        }
        while (!closed.get()) {
            val frame = synchronized(queueLock) { pendingQueue.poll() } ?: break
            decodeFrameLocked(frame)
        }
    }

    private fun decodeFrameLocked(frame: EncodedVideoFrame) {
        val targetSurface = surface
        val hasValidSurface = targetSurface != null && targetSurface.isValid
        if (!hasValidSurface) return

        val parsed = try {
            coreBridge.parseAnnexBAccessUnit(frame.codec, frame.annexB)
        } catch (_: Exception) {
            handleCodecErrorLocked(frame.monitorIndex)
            return
        }

        when (val action = stateMachine.processFrame(frame, parsed, hasValidSurface = true)) {
            is VideoDecodeStateMachine.Action.DropUntilIdr -> {
                requestKeyframeThrottled(force = false)
            }
            is VideoDecodeStateMachine.Action.ConfigureAndDecode -> {
                if (configureCodecLocked(action, targetSurface!!)) {
                    queueAndDrainLocked(
                        annexB = action.annexB,
                        isKeyframe = action.isKeyframe,
                        monitorIndex = frame.monitorIndex,
                    )
                } else {
                    handleCodecErrorLocked(frame.monitorIndex)
                }
            }
            is VideoDecodeStateMachine.Action.Decode -> {
                queueAndDrainLocked(
                    annexB = action.annexB,
                    isKeyframe = action.isKeyframe,
                    monitorIndex = frame.monitorIndex,
                )
            }
        }
    }

    private fun configureCodecLocked(
        action: VideoDecodeStateMachine.Action.ConfigureAndDecode,
        targetSurface: Surface,
    ): Boolean {
        releaseCodecLocked()
        val mime = when (action.codec) {
            ActiveVideoCodec.H264 -> MediaFormat.MIMETYPE_VIDEO_AVC
            ActiveVideoCodec.HEVC -> MediaFormat.MIMETYPE_VIDEO_HEVC
            ActiveVideoCodec.TILES -> return false
        }
        // Fail cleanly when no verified hardware decoder exists so reportVideoDecodeError steps
        // down HEVC -> H.264 -> Lossless Tiles instead of silently falling back to a SW decoder.
        val caps = cachedCapabilities
        val preferredName = when (action.codec) {
            ActiveVideoCodec.H264 -> caps.h264DecoderName
            ActiveVideoCodec.HEVC -> caps.hevcDecoderName
            ActiveVideoCodec.TILES -> null
        } ?: return false

        return try {
            val codec = MediaCodec.createByCodecName(preferredName)
            val format = MediaFormat.createVideoFormat(mime, action.width, action.height).apply {
                if (action.csd0.isNotEmpty()) {
                    setByteBuffer("csd-0", ByteBuffer.wrap(action.csd0))
                }
                if (action.csd1.isNotEmpty()) {
                    setByteBuffer("csd-1", ByteBuffer.wrap(action.csd1))
                }
                setInteger(
                    MediaFormat.KEY_MAX_INPUT_SIZE,
                    maxOf(action.width * action.height, 2 * 1024 * 1024),
                )
                runCatching { setInteger(MediaFormat.KEY_PRIORITY, 0) }
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                    val supportsLowLatency = runCatching {
                        codec.codecInfo
                            .getCapabilitiesForType(mime)
                            .isFeatureSupported(MediaCodecInfo.CodecCapabilities.FEATURE_LowLatency)
                    }.getOrDefault(false)
                    if (supportsLowLatency) {
                        setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
                    }
                }
                runCatching { setInteger("vendor.qti-ext-dec-low-latency.enable", 1) }
                runCatching { setInteger("vendor.low-latency.enable", 1) }
            }

            codec.configure(format, targetSurface, null, 0)
            codec.start()
            mediaCodec = codec
            true
        } catch (_: Exception) {
            releaseCodecLocked()
            false
        }
    }

    private fun queueAndDrainLocked(
        annexB: ByteArray,
        isKeyframe: Boolean,
        monitorIndex: Int,
    ) {
        val codec = mediaCodec ?: return
        try {
            // Non-blocking pre-input output drain frees pipeline slots with zero artificial stall.
            drainOutputsLocked(codec, waitForFirstOutput = false)

            val inIdx = codec.dequeueInputBuffer(INPUT_DEQUEUE_TIMEOUT_US)
            if (inIdx < 0) {
                // Input stalled; never corrupt the GOP silently — clear backlog & request IDR.
                synchronized(queueLock) { pendingQueue.clear() }
                stateMachine.onFrameDroppedRequireIdr()
                requestKeyframeThrottled(force = false)
                return
            }

            val inputBuffer = codec.getInputBuffer(inIdx)
            if (inputBuffer == null || inputBuffer.capacity() < annexB.size) {
                codec.queueInputBuffer(inIdx, 0, 0, ptsUsCounter, 0)
                handleCodecErrorLocked(monitorIndex)
                return
            }

            inputBuffer.clear()
            inputBuffer.put(annexB)
            ptsUsCounter += 16_666L
            if (isKeyframe) {
                pendingIdrPtsUs = ptsUsCounter
            }
            val flags = if (isKeyframe) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0
            codec.queueInputBuffer(inIdx, 0, annexB.size, ptsUsCounter, flags)

            drainOutputsLocked(codec, waitForFirstOutput = true)
        } catch (_: Exception) {
            handleCodecErrorLocked(monitorIndex)
        }
    }

    private fun drainOutputsLocked(codec: MediaCodec, waitForFirstOutput: Boolean) {
        val info = MediaCodec.BufferInfo()
        var renderedAny = false
        var renderedPendingIdr = false
        var iterations = 0
        while (iterations < 8) {
            iterations += 1
            val timeoutUs = if (waitForFirstOutput && !renderedAny) OUTPUT_DEQUEUE_TIMEOUT_US else 0L
            val outIdx = codec.dequeueOutputBuffer(info, timeoutUs)
            when {
                outIdx >= 0 -> {
                    val outPts = info.presentationTimeUs
                    codec.releaseOutputBuffer(outIdx, true)
                    renderedAny = true
                    if (pendingIdrPtsUs >= 0L && outPts >= pendingIdrPtsUs) {
                        pendingIdrPtsUs = -1L
                        renderedPendingIdr = true
                    }
                }
                outIdx == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED -> continue
                outIdx == MediaCodec.INFO_TRY_AGAIN_LATER -> break
                else -> break
            }
        }
        if (renderedAny) {
            onDecodeOk()
        }
        if (renderedPendingIdr) {
            onVideoKeyframeRendered()
        }
    }

    private fun requestKeyframeThrottled(force: Boolean) {
        val now = runCatching { SystemClock.elapsedRealtime() }.getOrElse { System.currentTimeMillis() }
        if (force || now - lastKeyframeRequestMs >= KEYFRAME_REQUEST_MIN_INTERVAL_MS) {
            lastKeyframeRequestMs = now
            onRequestKeyframe()
        }
    }

    private fun handleCodecErrorLocked(monitorIndex: Int) {
        releaseCodecLocked()
        stateMachine.onCodecFault()
        onDecodeError(monitorIndex)
    }

    private fun releaseCodecLocked() {
        val codec = mediaCodec ?: return
        mediaCodec = null
        pendingIdrPtsUs = -1L
        runCatching { codec.stop() }
        runCatching { codec.release() }
    }

    override fun close() {
        if (!closed.compareAndSet(false, true)) return
        synchronized(queueLock) {
            pendingQueue.clear()
        }
        val latch = CountDownLatch(1)
        val posted = handler.post {
            try {
                releaseCodecLocked()
                surface = null
            } finally {
                latch.countDown()
                decodeThread.quitSafely()
            }
        }
        if (posted) {
            runCatching { latch.await(SURFACE_DETACH_TIMEOUT_MS, TimeUnit.MILLISECONDS) }
        } else {
            decodeThread.quitSafely()
        }
    }

    companion object {
        private const val MAX_QUEUE_FRAMES = 6
        private const val INPUT_DEQUEUE_TIMEOUT_US = 8_000L
        private const val OUTPUT_DEQUEUE_TIMEOUT_US = 4_000L
        private const val SURFACE_DETACH_TIMEOUT_MS = 500L
        private const val KEYFRAME_REQUEST_MIN_INTERVAL_MS = 400L

        private val cachedCapabilities: DeviceVideoDecodeCapabilities by lazy {
            probeDeviceCapabilitiesUncached()
        }

        internal fun isHardwareDecoderName(
            codecName: String,
            isHardwareAcceleratedFlag: Boolean? = null,
        ): Boolean {
            if (isHardwareAcceleratedFlag != null) return isHardwareAcceleratedFlag
            val lower = codecName.lowercase()
            return !lower.startsWith("omx.google.") &&
                !lower.startsWith("c2.android.") &&
                !lower.contains(".sw.")
        }

        fun probeDeviceCapabilities(): DeviceVideoDecodeCapabilities = cachedCapabilities

        private fun probeDeviceCapabilitiesUncached(): DeviceVideoDecodeCapabilities {
            return runCatching {
                val list = MediaCodecList(MediaCodecList.REGULAR_CODECS)
                var h264Name: String? = null
                var h264LowLatency = false
                var hevcName: String? = null
                var hevcLowLatency = false
                for (info in list.codecInfos) {
                    if (info.isEncoder) continue
                    val hw = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                        isHardwareDecoderName(info.name, info.isHardwareAccelerated)
                    } else {
                        isHardwareDecoderName(info.name, null)
                    }
                    if (!hw) continue
                    val types = info.supportedTypes
                    if (types.any { it.equals(MediaFormat.MIMETYPE_VIDEO_AVC, true) }) {
                        val lowLat = supportsLowLatencyFeature(info, MediaFormat.MIMETYPE_VIDEO_AVC)
                        if (h264Name == null || (lowLat && !h264LowLatency)) {
                            h264Name = info.name
                            h264LowLatency = lowLat
                        }
                    }
                    if (types.any { it.equals(MediaFormat.MIMETYPE_VIDEO_HEVC, true) }) {
                        val lowLat = supportsLowLatencyFeature(info, MediaFormat.MIMETYPE_VIDEO_HEVC)
                        if (hevcName == null || (lowLat && !hevcLowLatency)) {
                            hevcName = info.name
                            hevcLowLatency = lowLat
                        }
                    }
                }
                DeviceVideoDecodeCapabilities(
                    hardwareH264 = h264Name != null,
                    hardwareHevc = hevcName != null,
                    h264DecoderName = h264Name,
                    hevcDecoderName = hevcName,
                )
            }.getOrDefault(
                DeviceVideoDecodeCapabilities(hardwareH264 = false, hardwareHevc = false),
            )
        }

        private fun supportsLowLatencyFeature(info: MediaCodecInfo, mime: String): Boolean {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return false
            return runCatching {
                info.getCapabilitiesForType(mime)
                    .isFeatureSupported(MediaCodecInfo.CodecCapabilities.FEATURE_LowLatency)
            }.getOrDefault(false)
        }
    }
}
