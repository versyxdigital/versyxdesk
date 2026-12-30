package digital.versyx.versyxdesk.input.peripherals

import android.view.InputDevice
import android.view.MotionEvent
import android.view.View
import digital.versyx.versyxdesk.input.RemoteInputController
import kotlin.math.roundToInt

/**
 * Pure-logic hardware mouse event interpreter backing Android API 26+ `View.requestPointerCapture()`
 * (`View.OnCapturedPointerListener`) and non-captured USB/Bluetooth mouse hover/scroll/button events.
 * Routes captured relative movement directly to `0x36 RelativeMouseEvent` with full 5-button
 * support (`LMB`, `MMB`, `RMB`, `X1/Back`, `X2/Forward`) and vertical/horizontal scroll wheels.
 */
class HardwarePointerCaptureHost(
    private val inputController: RemoteInputController,
    private val onCaptureStateChanged: (Boolean) -> Unit = {},
) {
    @Volatile
    var isCaptured: Boolean = false
        private set

    private var lastButtonMask: Int = 0
    private var attachedView: View? = null

    fun attachToView(view: View) {
        attachedView = view
        view.isFocusable = true
        view.isFocusableInTouchMode = true
        view.setOnCapturedPointerListener { _, event ->
            handleCapturedPointerEvent(event)
        }
    }

    fun detach() {
        releaseCapture()
        attachedView?.setOnCapturedPointerListener(null)
        attachedView = null
    }

    fun requestCapture(): Boolean {
        val view = attachedView ?: return false
        if (!inputController.inputAllowed) return false
        view.requestFocus()
        view.requestPointerCapture()
        setCapturedState(view.hasPointerCapture())
        return isCaptured
    }

    fun releaseCapture() {
        val view = attachedView
        if (view != null && view.hasPointerCapture()) {
            view.releasePointerCapture()
        }
        if (lastButtonMask != 0) {
            releaseAllCapturedButtons()
        }
        setCapturedState(false)
    }

    fun onSystemPointerCaptureChanged(hasCapture: Boolean) {
        if (!hasCapture && lastButtonMask != 0) {
            releaseAllCapturedButtons()
        }
        setCapturedState(hasCapture)
    }

    /** Processes an Android `OnCapturedPointerListener` [MotionEvent] from a captured mouse. */
    fun handleCapturedPointerEvent(event: MotionEvent): Boolean {
        if (!inputController.inputAllowed) return false
        val isMouseLike =
            (event.source and InputDevice.SOURCE_MOUSE_RELATIVE) == InputDevice.SOURCE_MOUSE_RELATIVE ||
                (event.source and InputDevice.SOURCE_MOUSE) == InputDevice.SOURCE_MOUSE ||
                (event.source and InputDevice.SOURCE_TOUCHPAD) == InputDevice.SOURCE_TOUCHPAD
        if (!isMouseLike) return false

        val buttonMask = extractButtonMask(event.buttonState)
        val dx = event.x.roundToInt()
        val dy = event.y.roundToInt()
        val vScroll = (event.getAxisValue(MotionEvent.AXIS_VSCROLL) * RemoteInputController.WHEEL_DELTA).roundToInt()
        val hScroll = (event.getAxisValue(MotionEvent.AXIS_HSCROLL) * RemoteInputController.WHEEL_DELTA).roundToInt()

        return dispatchCapturedSample(
            dx = dx,
            dy = dy,
            buttonMask = buttonMask,
            scrollY = vScroll,
            scrollX = hScroll,
        )
    }

    /** Testable pure entrypoint for relative mouse samples (captured mouse or unit tests). */
    fun dispatchCapturedSample(
        dx: Int,
        dy: Int,
        buttonMask: Int,
        scrollY: Int = 0,
        scrollX: Int = 0,
    ): Boolean {
        if (!inputController.inputAllowed) return false
        syncButtonMask(buttonMask)
        if (dx != 0 || dy != 0) {
            inputController.moveRelative(dx, dy)
        }
        if (scrollY != 0 || scrollX != 0) {
            inputController.sendScroll(deltaY = scrollY, deltaX = scrollX)
        }
        return true
    }

    private fun syncButtonMask(nextMask: Int) {
        val diff = lastButtonMask xor nextMask
        if (diff == 0) return
        ALL_BUTTON_BITS.forEach { bit ->
            if ((diff and bit) != 0) {
                inputController.setMouseButton(bit, (nextMask and bit) != 0)
            }
        }
        lastButtonMask = nextMask
    }

    private fun releaseAllCapturedButtons() {
        ALL_BUTTON_BITS.forEach { bit ->
            if ((lastButtonMask and bit) != 0) {
                inputController.setMouseButton(bit, false)
            }
        }
        lastButtonMask = 0
    }

    private fun setCapturedState(captured: Boolean) {
        if (isCaptured != captured) {
            isCaptured = captured
            onCaptureStateChanged(captured)
        }
    }

    companion object {
        const val BUTTON_X1 = 0x08
        const val BUTTON_X2 = 0x10

        private val ALL_BUTTON_BITS = intArrayOf(
            RemoteInputController.BUTTON_LEFT,
            RemoteInputController.BUTTON_MIDDLE,
            RemoteInputController.BUTTON_RIGHT,
            BUTTON_X1,
            BUTTON_X2,
        )

        fun extractButtonMask(androidButtonState: Int): Int {
            var mask = 0
            if ((androidButtonState and MotionEvent.BUTTON_PRIMARY) != 0) {
                mask = mask or RemoteInputController.BUTTON_LEFT
            }
            if ((androidButtonState and MotionEvent.BUTTON_TERTIARY) != 0) {
                mask = mask or RemoteInputController.BUTTON_MIDDLE
            }
            if ((androidButtonState and MotionEvent.BUTTON_SECONDARY) != 0) {
                mask = mask or RemoteInputController.BUTTON_RIGHT
            }
            if ((androidButtonState and MotionEvent.BUTTON_BACK) != 0) {
                mask = mask or BUTTON_X1
            }
            if ((androidButtonState and MotionEvent.BUTTON_FORWARD) != 0) {
                mask = mask or BUTTON_X2
            }
            return mask
        }
    }
}
