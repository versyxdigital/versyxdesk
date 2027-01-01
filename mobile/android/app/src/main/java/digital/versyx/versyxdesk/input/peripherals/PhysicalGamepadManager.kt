package digital.versyx.versyxdesk.input.peripherals

import android.content.Context
import android.hardware.input.InputManager
import android.os.Build
import android.os.CombinedVibration
import android.os.Handler
import android.os.Looper
import android.os.VibrationEffect
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import digital.versyx.versyxdesk.core.GamepadReportInfo
import digital.versyx.versyxdesk.core.GamepadStatusInfo
import digital.versyx.versyxdesk.core.GamepadStatusKind
import digital.versyx.versyxdesk.core.RemoteGamepadBits
import digital.versyx.versyxdesk.input.RemoteInputController
import java.io.Closeable
import kotlin.math.abs
import kotlin.math.roundToInt

data class ConnectedControllerInfo(
    val deviceId: Int,
    val slot: Int,
    val name: String,
)

/**
 * Pure-Kotlin state machine & Android `InputDevice` manager for physical Bluetooth/USB gamepads
 * (Xbox Wireless, DualSense, Nintendo Pro, Backbone, Razer Kishi).
 * - Assigns up to 4 concurrent slots (`0..=3`) for `0x3E GamepadEvent` XUSB forwarding.
 * - Inverts Android Y-axis (`-1f` up -> `+32767` XInput up-positive) with deadzone clamping.
 * - Routes `0x4C GamepadStatus` rumble motors (`largeMotor` / `smallMotor`) to API 31+
 *   `InputDevice.vibratorManager` (`CombinedVibration`) with API 26–30 `InputDevice.vibrator` fallback.
 * - Automatically falls back to Controller-to-Keymap translation (Left Stick -> WASD, Right Stick ->
 *   Relative Mouse Look, Triggers/Face Buttons -> Mouse/Keys) when host virtual gamepad is
 *   unavailable (`gamepadAllowed == false` or ViGEmBus not installed).
 */
class PhysicalGamepadManager(
    private val context: Context?,
    private val inputController: RemoteInputController,
    private val onSendGamepadReport: (GamepadReportInfo) -> Unit,
    private val onControllersChanged: (List<ConnectedControllerInfo>) -> Unit = {},
    private val isNativeGamepadAvailable: () -> Boolean = { true },
    private val isRumbleEnabled: () -> Boolean = { true },
) : Closeable {

    private data class SlotState(
        val deviceId: Int,
        val slot: Int,
        val name: String,
        var buttons: Int = 0,
        var leftTrigger: Int = 0,
        var rightTrigger: Int = 0,
        var thumbLx: Short = 0,
        var thumbLy: Short = 0,
        var thumbRx: Short = 0,
        var thumbRy: Short = 0,
        var seq: Int = 0,
    )

    private val slotByDeviceId = LinkedHashMap<Int, SlotState>()
    private val fallbackHeldKeys = mutableSetOf<String>()
    private var fallbackLmbHeld = false
    private var fallbackRmbHeld = false
    private var inputManager: InputManager? = null
    private var listener: InputManager.InputDeviceListener? = null

    fun startMonitoring() {
        val ctx = context ?: return
        val mgr = ctx.getSystemService(Context.INPUT_SERVICE) as? InputManager ?: return
        inputManager = mgr
        scanConnectedDevices()
        val devListener = object : InputManager.InputDeviceListener {
            override fun onInputDeviceAdded(deviceId: Int) {
                registerDeviceIfGamepad(deviceId)
            }

            override fun onInputDeviceRemoved(deviceId: Int) {
                unregisterDevice(deviceId)
            }

            override fun onInputDeviceChanged(deviceId: Int) {
                registerDeviceIfGamepad(deviceId)
            }
        }
        listener = devListener
        mgr.registerInputDeviceListener(devListener, Handler(Looper.getMainLooper()))
    }

    fun scanConnectedDevices() {
        InputDevice.getDeviceIds().forEach { id -> registerDeviceIfGamepad(id) }
    }

    fun connectedControllers(): List<ConnectedControllerInfo> =
        slotByDeviceId.values.map { ConnectedControllerInfo(it.deviceId, it.slot, it.name) }

    fun registerVirtualControllerForTest(deviceId: Int, name: String): Int? {
        slotByDeviceId[deviceId]?.let { return it.slot }
        val freeSlot = (0..3).firstOrNull { candidate ->
            slotByDeviceId.values.none { it.slot == candidate }
        } ?: return null
        val state = SlotState(deviceId = deviceId, slot = freeSlot, name = name)
        slotByDeviceId[deviceId] = state
        publishControllers()
        if (isNativeGamepadAvailable()) {
            emitSlotReport(state, connected = true)
        }
        return freeSlot
    }

    fun unregisterDevice(deviceId: Int) {
        val removed = slotByDeviceId.remove(deviceId) ?: return
        stopDeviceRumble(deviceId)
        if (isNativeGamepadAvailable()) {
            emitNeutralDisconnect(removed.slot, (removed.seq + 1) and 0xFFFF)
        } else {
            releaseFallbackInputs()
        }
        publishControllers()
    }

    fun handleKeyEvent(event: KeyEvent): Boolean {
        if (!inputController.inputAllowed) return false
        if (!isGamepadSource(event.source)) return false
        val deviceId = event.deviceId
        val slotState = slotByDeviceId[deviceId]
            ?: registerDeviceIfGamepad(deviceId)?.let { slotByDeviceId[deviceId] }
            ?: return false

        val pressed = event.action == KeyEvent.ACTION_DOWN
        if (event.action != KeyEvent.ACTION_DOWN && event.action != KeyEvent.ACTION_UP) return false
        if (pressed && event.repeatCount > 0) return true

        val bit = mapAndroidKeyCodeToXusbBit(event.keyCode)
        val triggerSide = when (event.keyCode) {
            KeyEvent.KEYCODE_BUTTON_L2 -> 0
            KeyEvent.KEYCODE_BUTTON_R2 -> 1
            else -> -1
        }
        if (bit == 0 && triggerSide == -1) return false

        return dispatchButtonChange(
            deviceId = slotState.deviceId,
            xusbBit = bit,
            triggerSide = triggerSide,
            pressed = pressed,
        )
    }

    fun handleGenericMotionEvent(event: MotionEvent): Boolean {
        if (!inputController.inputAllowed) return false
        if ((event.source and InputDevice.SOURCE_JOYSTICK) != InputDevice.SOURCE_JOYSTICK &&
            (event.source and InputDevice.SOURCE_GAMEPAD) != InputDevice.SOURCE_GAMEPAD
        ) {
            return false
        }
        if (event.action != MotionEvent.ACTION_MOVE) return false
        val deviceId = event.deviceId
        val slotState = slotByDeviceId[deviceId]
            ?: registerDeviceIfGamepad(deviceId)?.let { slotByDeviceId[deviceId] }
            ?: return false

        val lx = event.getAxisValue(MotionEvent.AXIS_X)
        val ly = event.getAxisValue(MotionEvent.AXIS_Y)
        val rx = event.getAxisValue(MotionEvent.AXIS_Z)
        val ry = event.getAxisValue(MotionEvent.AXIS_RZ)
        val lt = maxOf(
            event.getAxisValue(MotionEvent.AXIS_LTRIGGER),
            event.getAxisValue(MotionEvent.AXIS_BRAKE),
        )
        val rt = maxOf(
            event.getAxisValue(MotionEvent.AXIS_RTRIGGER),
            event.getAxisValue(MotionEvent.AXIS_GAS),
        )
        val hatX = event.getAxisValue(MotionEvent.AXIS_HAT_X)
        val hatY = event.getAxisValue(MotionEvent.AXIS_HAT_Y)

        return dispatchAxesUpdate(
            deviceId = slotState.deviceId,
            lx = lx,
            ly = ly,
            rx = rx,
            ry = ry,
            lt = lt,
            rt = rt,
            hatX = hatX,
            hatY = hatY,
        )
    }

    fun dispatchButtonChange(
        deviceId: Int,
        xusbBit: Int,
        triggerSide: Int = -1,
        pressed: Boolean,
    ): Boolean {
        val state = slotByDeviceId[deviceId] ?: return false
        if (xusbBit != 0) {
            state.buttons = if (pressed) {
                (state.buttons or xusbBit) and RemoteGamepadBits.VALID_MASK
            } else {
                state.buttons and xusbBit.inv()
            }
        }
        if (triggerSide == 0) state.leftTrigger = if (pressed) 255 else 0
        if (triggerSide == 1) state.rightTrigger = if (pressed) 255 else 0

        if (isNativeGamepadAvailable()) {
            emitSlotReport(state, connected = true)
        } else {
            applyFallbackButton(xusbBit, triggerSide, pressed)
        }
        return true
    }

    fun dispatchAxesUpdate(
        deviceId: Int,
        lx: Float,
        ly: Float,
        rx: Float,
        ry: Float,
        lt: Float,
        rt: Float,
        hatX: Float = 0f,
        hatY: Float = 0f,
    ): Boolean {
        val state = slotByDeviceId[deviceId] ?: return false
        state.thumbLx = axisToXInputShort(lx, invert = false)
        state.thumbLy = axisToXInputShort(ly, invert = true)
        state.thumbRx = axisToXInputShort(rx, invert = false)
        state.thumbRy = axisToXInputShort(ry, invert = true)
        state.leftTrigger = triggerToByte(lt)
        state.rightTrigger = triggerToByte(rt)

        // Update D-pad bits from HAT axes without clobbering face/shoulder buttons.
        val dpadMask = RemoteGamepadBits.DPAD_UP or
            RemoteGamepadBits.DPAD_DOWN or
            RemoteGamepadBits.DPAD_LEFT or
            RemoteGamepadBits.DPAD_RIGHT
        var hatBits = 0
        if (hatX <= -0.5f) hatBits = hatBits or RemoteGamepadBits.DPAD_LEFT
        if (hatX >= 0.5f) hatBits = hatBits or RemoteGamepadBits.DPAD_RIGHT
        if (hatY <= -0.5f) hatBits = hatBits or RemoteGamepadBits.DPAD_UP
        if (hatY >= 0.5f) hatBits = hatBits or RemoteGamepadBits.DPAD_DOWN
        state.buttons = (state.buttons and dpadMask.inv()) or hatBits

        if (isNativeGamepadAvailable()) {
            emitSlotReport(state, connected = true)
        } else {
            applyFallbackAxes(lx = lx, ly = ly, rx = rx, ry = ry, lt = lt, rt = rt)
        }
        return true
    }

    /** Routes host `0x4C GamepadStatus` rumble commands to the physical controller's motors. */
    fun onGamepadStatus(status: GamepadStatusInfo) {
        if (status.kind != GamepadStatusKind.RUMBLE) return
        val targetSlot = status.slot ?: 0
        val deviceEntry = slotByDeviceId.values.firstOrNull { it.slot == targetSlot } ?: return
        if (!isRumbleEnabled()) {
            stopDeviceRumble(deviceEntry.deviceId)
            return
        }
        applyDeviceRumble(deviceEntry.deviceId, status.largeMotor, status.smallMotor)
    }

    fun releaseAllAndUnplug() {
        slotByDeviceId.values.forEach { st ->
            stopDeviceRumble(st.deviceId)
            if (isNativeGamepadAvailable()) {
                emitNeutralDisconnect(st.slot, (st.seq + 1) and 0xFFFF)
            }
        }
        releaseFallbackInputs()
    }

    override fun close() {
        releaseAllAndUnplug()
        listener?.let { l -> inputManager?.unregisterInputDeviceListener(l) }
        listener = null
        inputManager = null
        slotByDeviceId.clear()
    }

    private fun registerDeviceIfGamepad(deviceId: Int): ConnectedControllerInfo? {
        val dev = InputDevice.getDevice(deviceId) ?: return null
        if (!isGamepadSource(dev.sources) || dev.isVirtual) return null
        slotByDeviceId[deviceId]?.let {
            return ConnectedControllerInfo(it.deviceId, it.slot, it.name)
        }
        val freeSlot = (0..3).firstOrNull { candidate ->
            slotByDeviceId.values.none { it.slot == candidate }
        } ?: return null
        val entry = SlotState(
            deviceId = deviceId,
            slot = freeSlot,
            name = dev.name ?: "Controller ${freeSlot + 1}",
        )
        slotByDeviceId[deviceId] = entry
        publishControllers()
        if (isNativeGamepadAvailable()) {
            emitSlotReport(entry, connected = true)
        }
        return ConnectedControllerInfo(entry.deviceId, entry.slot, entry.name)
    }

    private fun emitSlotReport(state: SlotState, connected: Boolean) {
        state.seq = (state.seq + 1) and 0xFFFF
        onSendGamepadReport(
            GamepadReportInfo(
                slot = state.slot,
                connected = connected,
                buttons = state.buttons and RemoteGamepadBits.VALID_MASK,
                leftTrigger = state.leftTrigger.coerceIn(0, 255),
                rightTrigger = state.rightTrigger.coerceIn(0, 255),
                thumbLx = state.thumbLx,
                thumbLy = state.thumbLy,
                thumbRx = state.thumbRx,
                thumbRy = state.thumbRy,
                seq = state.seq,
            ),
        )
    }

    private fun emitNeutralDisconnect(slot: Int, seq: Int) {
        onSendGamepadReport(
            GamepadReportInfo(
                slot = slot,
                connected = false,
                buttons = 0,
                leftTrigger = 0,
                rightTrigger = 0,
                thumbLx = 0,
                thumbLy = 0,
                thumbRx = 0,
                thumbRy = 0,
                seq = seq and 0xFFFF,
            ),
        )
    }

    private fun applyFallbackButton(xusbBit: Int, triggerSide: Int, pressed: Boolean) {
        if (triggerSide == 1) {
            if (fallbackLmbHeld != pressed) {
                fallbackLmbHeld = pressed
                inputController.setMouseButton(RemoteInputController.BUTTON_LEFT, pressed)
            }
            return
        }
        if (triggerSide == 0) {
            if (fallbackRmbHeld != pressed) {
                fallbackRmbHeld = pressed
                inputController.setMouseButton(RemoteInputController.BUTTON_RIGHT, pressed)
            }
            return
        }
        val mappedKey = when (xusbBit) {
            RemoteGamepadBits.A -> "space"
            RemoteGamepadBits.B -> "c"
            RemoteGamepadBits.X -> "r"
            RemoteGamepadBits.Y -> "e"
            RemoteGamepadBits.START -> "escape"
            RemoteGamepadBits.BACK -> "tab"
            RemoteGamepadBits.LEFT_THUMB -> "shift"
            RemoteGamepadBits.LEFT_SHOULDER -> "q"
            RemoteGamepadBits.RIGHT_SHOULDER -> "f"
            else -> null
        } ?: return
        if (pressed) {
            if (fallbackHeldKeys.add(mappedKey)) inputController.sendKeyName(mappedKey, true)
        } else {
            if (fallbackHeldKeys.remove(mappedKey)) inputController.sendKeyName(mappedKey, false)
        }
    }

    private fun applyFallbackAxes(lx: Float, ly: Float, rx: Float, ry: Float, lt: Float, rt: Float) {
        val desired = linkedSetOf<String>()
        if (ly <= -STICK_DEADZONE) desired += "w"
        if (ly >= STICK_DEADZONE) desired += "s"
        if (lx <= -STICK_DEADZONE) desired += "a"
        if (lx >= STICK_DEADZONE) desired += "d"
        val toRelease = fallbackHeldKeys.filter { it in WASD_SET && it !in desired }
        toRelease.forEach { k ->
            fallbackHeldKeys.remove(k)
            inputController.sendKeyName(k, false)
        }
        desired.forEach { k ->
            if (fallbackHeldKeys.add(k)) inputController.sendKeyName(k, true)
        }

        val dx = if (abs(rx) >= STICK_DEADZONE) (rx * 18f).roundToInt() else 0
        val dy = if (abs(ry) >= STICK_DEADZONE) (ry * 18f).roundToInt() else 0
        if (dx != 0 || dy != 0) {
            inputController.moveRelative(dx, dy)
        }

        val nextRmb = lt >= 0.5f
        if (nextRmb != fallbackRmbHeld) {
            fallbackRmbHeld = nextRmb
            inputController.setMouseButton(RemoteInputController.BUTTON_RIGHT, nextRmb)
        }
        val nextLmb = rt >= 0.5f
        if (nextLmb != fallbackLmbHeld) {
            fallbackLmbHeld = nextLmb
            inputController.setMouseButton(RemoteInputController.BUTTON_LEFT, nextLmb)
        }
    }

    private fun releaseFallbackInputs() {
        fallbackHeldKeys.toList().forEach { k -> inputController.sendKeyName(k, false) }
        fallbackHeldKeys.clear()
        if (fallbackLmbHeld) {
            fallbackLmbHeld = false
            inputController.setMouseButton(RemoteInputController.BUTTON_LEFT, false)
        }
        if (fallbackRmbHeld) {
            fallbackRmbHeld = false
            inputController.setMouseButton(RemoteInputController.BUTTON_RIGHT, false)
        }
    }

    @Suppress("DEPRECATION")
    private fun applyDeviceRumble(deviceId: Int, largeMotor: Int, smallMotor: Int) {
        val dev = InputDevice.getDevice(deviceId) ?: return
        val combinedAmp = maxOf(largeMotor, smallMotor).coerceIn(0, 255)
        runCatching {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                val vm = dev.vibratorManager
                if (combinedAmp == 0) {
                    vm.cancel()
                } else {
                    val effect = VibrationEffect.createOneShot(250L, combinedAmp)
                    vm.vibrate(CombinedVibration.createParallel(effect))
                }
            } else {
                val vib = dev.vibrator
                if (vib.hasVibrator()) {
                    if (combinedAmp == 0) {
                        vib.cancel()
                    } else {
                        vib.vibrate(VibrationEffect.createOneShot(250L, combinedAmp))
                    }
                }
            }
        }
    }

    @Suppress("DEPRECATION")
    private fun stopDeviceRumble(deviceId: Int) {
        val dev = InputDevice.getDevice(deviceId) ?: return
        runCatching {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                dev.vibratorManager.cancel()
            } else {
                dev.vibrator.cancel()
            }
        }
    }

    private fun publishControllers() {
        onControllersChanged(connectedControllers())
    }

    companion object {
        const val STICK_DEADZONE = 0.12f
        private val WASD_SET = setOf("w", "a", "s", "d")

        fun isGamepadSource(source: Int): Boolean =
            (source and InputDevice.SOURCE_GAMEPAD) == InputDevice.SOURCE_GAMEPAD ||
                (source and InputDevice.SOURCE_JOYSTICK) == InputDevice.SOURCE_JOYSTICK

        /** Converts a normalized `[-1f..1f]` axis to XInput signed 16-bit (`-32768..32767`). */
        fun axisToXInputShort(rawValue: Float, invert: Boolean, deadzone: Float = STICK_DEADZONE): Short {
            if (!rawValue.isFinite() || abs(rawValue) < deadzone) return 0
            val v = (if (invert) -rawValue else rawValue).coerceIn(-1f, 1f)
            return if (v < 0f) {
                (v * 32768f).roundToInt().coerceIn(-32768, 32767).toShort()
            } else {
                (v * 32767f).roundToInt().coerceIn(-32768, 32767).toShort()
            }
        }

        fun triggerToByte(rawValue: Float): Int {
            if (!rawValue.isFinite()) return 0
            return (rawValue.coerceIn(0f, 1f) * 255f).roundToInt().coerceIn(0, 255)
        }

        fun mapAndroidKeyCodeToXusbBit(keyCode: Int): Int = when (keyCode) {
            KeyEvent.KEYCODE_BUTTON_A -> RemoteGamepadBits.A
            KeyEvent.KEYCODE_BUTTON_B -> RemoteGamepadBits.B
            KeyEvent.KEYCODE_BUTTON_X -> RemoteGamepadBits.X
            KeyEvent.KEYCODE_BUTTON_Y -> RemoteGamepadBits.Y
            KeyEvent.KEYCODE_BUTTON_L1 -> RemoteGamepadBits.LEFT_SHOULDER
            KeyEvent.KEYCODE_BUTTON_R1 -> RemoteGamepadBits.RIGHT_SHOULDER
            KeyEvent.KEYCODE_BUTTON_THUMBL -> RemoteGamepadBits.LEFT_THUMB
            KeyEvent.KEYCODE_BUTTON_THUMBR -> RemoteGamepadBits.RIGHT_THUMB
            KeyEvent.KEYCODE_BUTTON_START -> RemoteGamepadBits.START
            KeyEvent.KEYCODE_BUTTON_SELECT -> RemoteGamepadBits.BACK
            KeyEvent.KEYCODE_BUTTON_MODE -> RemoteGamepadBits.GUIDE
            KeyEvent.KEYCODE_DPAD_UP -> RemoteGamepadBits.DPAD_UP
            KeyEvent.KEYCODE_DPAD_DOWN -> RemoteGamepadBits.DPAD_DOWN
            KeyEvent.KEYCODE_DPAD_LEFT -> RemoteGamepadBits.DPAD_LEFT
            KeyEvent.KEYCODE_DPAD_RIGHT -> RemoteGamepadBits.DPAD_RIGHT
            else -> 0
        }
    }
}
