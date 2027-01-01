package digital.versyx.versyxdesk.input

import kotlin.math.abs
import kotlin.math.hypot
import kotlin.math.roundToInt

/**
 * Pure-Kotlin Trackpad gesture recognizer translating touch pointers into ergonomic remote mouse
 * gestures:
 * - Single-finger drag: velocity-accelerated relative movement (`sendRelativeMouse` / fallback).
 * - Single tap (`< 220 ms`): left-click (`LMB = 0x01`).
 * - Two-finger tap (`< 260 ms`): right-click (`RMB = 0x04`).
 * - Double-tap-and-hold (2nd tap within `280 ms`): LMB drag-lock held until finger lift.
 * - Two-finger parallel drag: smooth vertical & horizontal scroll (`WHEEL_DELTA`).
 * - Two-finger pinch (`> 8%` spread ratio change): local viewport pinch-zoom + pan.
 */
class TrackpadGestureEngine(
    private val inputController: RemoteInputController,
    private val onPinchZoomPan: (scaleFactor: Float, focusX: Float, focusY: Float, panDx: Float, panDy: Float) -> Unit,
    private val sensitivity: Float = 1.25f,
    private val clockMs: () -> Long = { System.currentTimeMillis() },
) {
    private data class TrackedFinger(
        val id: Long,
        var startX: Float,
        var startY: Float,
        var lastX: Float,
        var lastY: Float,
        var totalTravel: Float = 0f,
    )

    private enum class TwoFingerMode {
        UNDECIDED,
        SCROLL,
        PINCH_ZOOM,
    }

    private val fingers = linkedMapOf<Long, TrackedFinger>()
    private var gestureStartMs: Long = 0L
    private var maxFingerCountInGesture: Int = 0
    private var lastSingleTapUpMs: Long = 0L
    private var lastSingleTapX: Float = 0f
    private var lastSingleTapY: Float = 0f
    private var doubleTapDragActive: Boolean = false

    private var twoFingerMode: TwoFingerMode = TwoFingerMode.UNDECIDED
    private var initialPinchSpan: Float = 0f
    private var lastPinchSpan: Float = 0f
    private var lastCentroidX: Float = 0f
    private var lastCentroidY: Float = 0f

    private var residualMoveX: Float = 0f
    private var residualMoveY: Float = 0f
    private var residualScrollY: Float = 0f
    private var residualScrollX: Float = 0f

    fun onPointerDown(pointerId: Long, x: Float, y: Float) {
        val now = clockMs()
        if (fingers.isEmpty()) {
            gestureStartMs = now
            maxFingerCountInGesture = 0
            twoFingerMode = TwoFingerMode.UNDECIDED
            residualMoveX = 0f
            residualMoveY = 0f
            residualScrollY = 0f
            residualScrollX = 0f

            // Detect double-tap-and-hold drag gesture.
            val dt = now - lastSingleTapUpMs
            val dist = hypot(x - lastSingleTapX, y - lastSingleTapY)
            if (lastSingleTapUpMs > 0L && dt <= DOUBLE_TAP_WINDOW_MS && dist <= DOUBLE_TAP_SLOP_PX) {
                doubleTapDragActive = true
                inputController.setTrackpadMouseButton(RemoteInputController.BUTTON_LEFT, true)
            }
        }

        fingers[pointerId] = TrackedFinger(
            id = pointerId,
            startX = x,
            startY = y,
            lastX = x,
            lastY = y,
        )
        maxFingerCountInGesture = maxOf(maxFingerCountInGesture, fingers.size)

        if (fingers.size == 2) {
            if (doubleTapDragActive) {
                doubleTapDragActive = false
                inputController.setTrackpadMouseButton(RemoteInputController.BUTTON_LEFT, false)
            }
            val list = fingers.values.toList()
            val span = hypot(list[1].lastX - list[0].lastX, list[1].lastY - list[0].lastY)
            initialPinchSpan = span.coerceAtLeast(1f)
            lastPinchSpan = initialPinchSpan
            lastCentroidX = (list[0].lastX + list[1].lastX) * 0.5f
            lastCentroidY = (list[0].lastY + list[1].lastY) * 0.5f
            twoFingerMode = TwoFingerMode.UNDECIDED
        }
    }

    fun onPointerMove(pointerId: Long, x: Float, y: Float) {
        val finger = fingers[pointerId] ?: return
        val dx = x - finger.lastX
        val dy = y - finger.lastY
        finger.lastX = x
        finger.lastY = y
        finger.totalTravel += hypot(dx, dy)

        when (fingers.size) {
            1 -> {
                if (maxFingerCountInGesture == 1) {
                    val speed = hypot(dx, dy)
                    val accel = (1.0f + (speed / 35f).coerceAtMost(0.8f)) * sensitivity
                    residualMoveX += dx * accel
                    residualMoveY += dy * accel
                    val sendDx = residualMoveX.roundToInt()
                    val sendDy = residualMoveY.roundToInt()
                    if (sendDx != 0 || sendDy != 0) {
                        residualMoveX -= sendDx
                        residualMoveY -= sendDy
                        inputController.moveTrackpadDelta(sendDx, sendDy)
                    }
                }
            }
            2 -> handleTwoFingerMove()
        }
    }

    fun onPointerUp(pointerId: Long) {
        val finger = fingers.remove(pointerId) ?: return
        val now = clockMs()
        val elapsed = now - gestureStartMs

        if (fingers.isEmpty()) {
            if (doubleTapDragActive) {
                doubleTapDragActive = false
                inputController.setTrackpadMouseButton(RemoteInputController.BUTTON_LEFT, false)
                lastSingleTapUpMs = 0L
                return
            }

            if (maxFingerCountInGesture == 1 &&
                elapsed <= TAP_TIMEOUT_MS &&
                finger.totalTravel <= TAP_SLOP_PX
            ) {
                inputController.clickTrackpadButton(RemoteInputController.BUTTON_LEFT)
                lastSingleTapUpMs = now
                lastSingleTapX = finger.lastX
                lastSingleTapY = finger.lastY
            } else if (maxFingerCountInGesture == 2 &&
                twoFingerMode == TwoFingerMode.UNDECIDED &&
                elapsed <= TWO_FINGER_TAP_TIMEOUT_MS &&
                finger.totalTravel <= TWO_FINGER_TAP_SLOP_PX
            ) {
                inputController.clickTrackpadButton(RemoteInputController.BUTTON_RIGHT)
                lastSingleTapUpMs = 0L
            }

            twoFingerMode = TwoFingerMode.UNDECIDED
            maxFingerCountInGesture = 0
        }
    }

    fun onCancel() {
        fingers.clear()
        if (doubleTapDragActive) {
            doubleTapDragActive = false
            inputController.setTrackpadMouseButton(RemoteInputController.BUTTON_LEFT, false)
        }
        twoFingerMode = TwoFingerMode.UNDECIDED
        maxFingerCountInGesture = 0
    }

    private fun handleTwoFingerMove() {
        val list = fingers.values.toList()
        if (list.size < 2) return
        val span = hypot(list[1].lastX - list[0].lastX, list[1].lastY - list[0].lastY).coerceAtLeast(1f)
        val cx = (list[0].lastX + list[1].lastX) * 0.5f
        val cy = (list[0].lastY + list[1].lastY) * 0.5f
        val panDx = cx - lastCentroidX
        val panDy = cy - lastCentroidY
        val spanRatioFromStart = abs(span / initialPinchSpan - 1f)

        if (twoFingerMode == TwoFingerMode.UNDECIDED) {
            val centroidTravel = hypot(panDx, panDy)
            when {
                spanRatioFromStart >= PINCH_THRESHOLD_RATIO -> {
                    twoFingerMode = TwoFingerMode.PINCH_ZOOM
                }
                centroidTravel >= SCROLL_ACTIVATION_PX -> {
                    twoFingerMode = TwoFingerMode.SCROLL
                }
            }
        }

        when (twoFingerMode) {
            TwoFingerMode.PINCH_ZOOM -> {
                val stepScale = (span / lastPinchSpan).coerceIn(0.5f, 2.0f)
                onPinchZoomPan(stepScale, cx, cy, panDx, panDy)
            }
            TwoFingerMode.SCROLL -> {
                // Natural two-finger scrolling mapped into Win32 WHEEL_DELTA units.
                residualScrollY += panDy * SCROLL_WHEEL_GAIN
                residualScrollX += -panDx * SCROLL_WHEEL_GAIN
                val wy = residualScrollY.roundToInt()
                val wx = residualScrollX.roundToInt()
                if (wy != 0 || wx != 0) {
                    residualScrollY -= wy
                    residualScrollX -= wx
                    inputController.sendScroll(deltaY = wy, deltaX = wx)
                }
            }
            TwoFingerMode.UNDECIDED -> Unit
        }

        lastPinchSpan = span
        lastCentroidX = cx
        lastCentroidY = cy
    }

    companion object {
        const val TAP_TIMEOUT_MS = 220L
        const val TWO_FINGER_TAP_TIMEOUT_MS = 260L
        const val DOUBLE_TAP_WINDOW_MS = 280L
        const val TAP_SLOP_PX = 14f
        const val TWO_FINGER_TAP_SLOP_PX = 24f
        const val DOUBLE_TAP_SLOP_PX = 42f
        const val PINCH_THRESHOLD_RATIO = 0.08f
        const val SCROLL_ACTIVATION_PX = 10f
        const val SCROLL_WHEEL_GAIN = 3.2f
    }
}
