package digital.versyx.versyxdesk.input.peripherals

import android.view.MotionEvent
import digital.versyx.versyxdesk.core.MobileCoreBridge
import digital.versyx.versyxdesk.core.RemotePenEvent
import digital.versyx.versyxdesk.core.RemotePenPhase
import digital.versyx.versyxdesk.core.ViewportLayoutRect
import digital.versyx.versyxdesk.input.RemoteInputController
import kotlin.math.atan
import kotlin.math.cos
import kotlin.math.roundToInt
import kotlin.math.sin
import kotlin.math.tan

/**
 * Translates Android S-Pen / USI / Wacom stylus touch and hover [MotionEvent]s into VersyxDesk
 * Native v2 `0x37 PenEvent` packets (pressure `0..=1024`, X/Y tilt `-90..=90` degrees, barrel
 * button `0x01`, inverted/eraser flags `0x02`/`0x04`), with clean fallback to absolute mouse
 * positioning when the connected host does not support `PT_PEN`.
 */
class StylusInputHandler(
    private val coreBridge: MobileCoreBridge,
    private val inputController: RemoteInputController,
    private val sendPenEvent: (RemotePenEvent) -> Boolean,
    private val isPenSupported: () -> Boolean,
    private val onStylusDetected: () -> Unit = {},
) {
    private var stylusSeen = false

    fun isStylusEvent(event: MotionEvent, pointerIndex: Int = 0): Boolean {
        if (pointerIndex !in 0 until event.pointerCount) return false
        val tool = event.getToolType(pointerIndex)
        return tool == MotionEvent.TOOL_TYPE_STYLUS || tool == MotionEvent.TOOL_TYPE_ERASER
    }

    fun handleMotionEvent(event: MotionEvent, layout: ViewportLayoutRect): Boolean {
        if (!inputController.inputAllowed || event.pointerCount <= 0) return false
        if (!isStylusEvent(event, 0)) return false

        if (!stylusSeen) {
            stylusSeen = true
            onStylusDetected()
        }

        val phase = when (event.actionMasked) {
            MotionEvent.ACTION_HOVER_ENTER -> RemotePenPhase.HOVER_ENTER
            MotionEvent.ACTION_HOVER_MOVE -> RemotePenPhase.HOVER_MOVE
            MotionEvent.ACTION_HOVER_EXIT -> RemotePenPhase.HOVER_LEAVE
            MotionEvent.ACTION_DOWN -> RemotePenPhase.DOWN
            MotionEvent.ACTION_MOVE -> RemotePenPhase.MOVE
            MotionEvent.ACTION_UP -> RemotePenPhase.UP
            MotionEvent.ACTION_CANCEL -> RemotePenPhase.CANCEL
            else -> return false
        }

        val toolType = event.getToolType(0)
        val barrelPressed = (event.buttonState and MotionEvent.BUTTON_STYLUS_PRIMARY) != 0
        val isEraser = toolType == MotionEvent.TOOL_TYPE_ERASER ||
            (event.buttonState and MotionEvent.BUTTON_STYLUS_SECONDARY) != 0

        val tiltRad = event.getAxisValue(MotionEvent.AXIS_TILT)
        val orientationRad = event.getAxisValue(MotionEvent.AXIS_ORIENTATION)

        return dispatchSample(
            viewX = event.getX(0),
            viewY = event.getY(0),
            phase = phase,
            pressureNormalized = event.getPressure(0),
            tiltRadians = tiltRad,
            orientationRadians = orientationRad,
            barrelPressed = barrelPressed,
            eraserActive = isEraser,
            layout = layout,
        )
    }

    /** Testable pure entrypoint translating a stylus sample to `0x37 PenEvent` or mouse fallback. */
    fun dispatchSample(
        viewX: Float,
        viewY: Float,
        phase: RemotePenPhase,
        pressureNormalized: Float,
        tiltRadians: Float,
        orientationRadians: Float,
        barrelPressed: Boolean,
        eraserActive: Boolean,
        layout: ViewportLayoutRect,
    ): Boolean {
        if (!inputController.inputAllowed) return false
        val coord = coreBridge.viewportPointToDesktop(viewX, viewY, layout)
        val (tiltX, tiltY) = computeTiltDegrees(tiltRadians, orientationRadians)

        if (isPenSupported()) {
            var flags = 0
            if (barrelPressed) flags = flags or RemotePenEvent.FLAG_BARREL
            if (eraserActive) flags = flags or RemotePenEvent.FLAG_INVERTED or RemotePenEvent.FLAG_ERASER
            val pressure = when (phase) {
                RemotePenPhase.HOVER_ENTER,
                RemotePenPhase.HOVER_MOVE,
                RemotePenPhase.HOVER_LEAVE,
                RemotePenPhase.UP,
                RemotePenPhase.CANCEL -> 0
                else -> (pressureNormalized.coerceIn(0f, 1f) * RemotePenEvent.PRESSURE_MAX)
                    .roundToInt()
                    .coerceIn(1, RemotePenEvent.PRESSURE_MAX)
            }
            val sent = sendPenEvent(
                RemotePenEvent(
                    monitorIndex = inputController.activeMonitor,
                    x = coord.x,
                    y = coord.y,
                    phase = phase,
                    penFlags = flags,
                    pressure = pressure,
                    tiltX = tiltX,
                    tiltY = tiltY,
                    rotation = 0,
                ),
            )
            if (sent) return true
        }

        // Graceful fallback to standard pointer when host doesn't advertise PT_PEN.
        when (phase) {
            RemotePenPhase.HOVER_ENTER, RemotePenPhase.HOVER_MOVE ->
                inputController.moveAbsolute(coord.x, coord.y, buttonMaskOverride = 0)
            RemotePenPhase.DOWN -> {
                val btn = if (barrelPressed) RemoteInputController.BUTTON_RIGHT else RemoteInputController.BUTTON_LEFT
                inputController.setMouseButton(btn, true, coord.x, coord.y)
            }
            RemotePenPhase.MOVE -> inputController.moveAbsolute(coord.x, coord.y)
            RemotePenPhase.UP, RemotePenPhase.CANCEL -> {
                inputController.setMouseButton(RemoteInputController.BUTTON_LEFT, false, coord.x, coord.y)
                inputController.setMouseButton(RemoteInputController.BUTTON_RIGHT, false, coord.x, coord.y)
            }
            RemotePenPhase.HOVER_LEAVE -> Unit
        }
        return true
    }

    companion object {
        /**
         * Converts Android polar stylus tilt (`AXIS_TILT` in `[0, pi/2]`) and orientation
         * (`AXIS_ORIENTATION` in `[-pi, pi]`, 0 = pointing top) into Windows `PT_PEN` Cartesian
         * X/Y tilt degrees (`-90..=90`).
         */
        fun computeTiltDegrees(tiltRadians: Float, orientationRadians: Float): Pair<Int, Int> {
            if (!tiltRadians.isFinite() || !orientationRadians.isFinite()) return 0 to 0
            val clampedTilt = tiltRadians.toDouble().coerceIn(0.0, Math.PI / 2.0 - 0.01)
            if (clampedTilt < 0.001) return 0 to 0
            val tanTilt = tan(clampedTilt)
            val tx = Math.toDegrees(atan(tanTilt * sin(orientationRadians.toDouble())))
                .roundToInt()
                .coerceIn(-RemotePenEvent.TILT_MAX, RemotePenEvent.TILT_MAX)
            val ty = Math.toDegrees(atan(tanTilt * -cos(orientationRadians.toDouble())))
                .roundToInt()
                .coerceIn(-RemotePenEvent.TILT_MAX, RemotePenEvent.TILT_MAX)
            return tx to ty
        }
    }
}
