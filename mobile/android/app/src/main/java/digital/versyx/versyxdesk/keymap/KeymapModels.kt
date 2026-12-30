package digital.versyx.versyxdesk.keymap

import digital.versyx.versyxdesk.core.GamepadReportInfo
import digital.versyx.versyxdesk.core.RemoteGamepadBits
import digital.versyx.versyxdesk.input.RemoteInputController
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlin.math.abs
import kotlin.math.hypot
import kotlin.math.roundToInt

@Serializable
enum class KeymapStickSide {
    LEFT,
    RIGHT,
}

@Serializable
enum class KeymapButtonShape {
    CIRCLE,
    PILL,
}

@Serializable
sealed class KeymapAction {
    @Serializable
    @SerialName("key_chord")
    data class KeyChord(val keys: List<String>) : KeymapAction()

    @Serializable
    @SerialName("mouse_button")
    data class MouseButton(val buttonMask: Int) : KeymapAction()

    @Serializable
    @SerialName("mouse_wheel")
    data class MouseWheel(val deltaY: Short, val deltaX: Short = 0) : KeymapAction()

    @Serializable
    @SerialName("gamepad_button")
    data class GamepadButton(val buttonMask: Int) : KeymapAction()

    @Serializable
    @SerialName("gamepad_trigger")
    data class GamepadTrigger(val isRight: Boolean) : KeymapAction()

    fun shortLabel(): String = when (this) {
        is KeyChord -> keys.joinToString("+") { it.uppercase() }
        is MouseButton -> when (buttonMask) {
            RemoteInputController.BUTTON_LEFT -> "LMB"
            RemoteInputController.BUTTON_RIGHT -> "RMB"
            RemoteInputController.BUTTON_MIDDLE -> "MMB"
            0x08 -> "X1"
            0x10 -> "X2"
            else -> "M0x${buttonMask.toString(16)}"
        }
        is MouseWheel -> if (deltaY >= 0) "WHL+" else "WHL-"
        is GamepadButton -> RemoteGamepadBits.labelForMask(buttonMask)
        is GamepadTrigger -> if (isRight) "RT" else "LT"
    }
}

@Serializable
data class KeymapRadialSlice(
    val label: String,
    val action: KeymapAction,
)

@Serializable
sealed class KeymapControlKind {
    @Serializable
    @SerialName("wasd_pad")
    data class WasdPad(
        val upKey: String = "w",
        val downKey: String = "s",
        val leftKey: String = "a",
        val rightKey: String = "d",
        val sprintKey: String? = "shift",
        val deadzone: Float = 0.18f,
    ) : KeymapControlKind()

    @Serializable
    @SerialName("analog_stick")
    data class AnalogStick(
        val side: KeymapStickSide = KeymapStickSide.LEFT,
        val deadzone: Float = 0.12f,
        val clickButton: Boolean = true,
    ) : KeymapControlKind()

    @Serializable
    @SerialName("d_pad")
    data class DPad(
        val up: KeymapAction,
        val down: KeymapAction,
        val left: KeymapAction,
        val right: KeymapAction,
    ) : KeymapControlKind()

    @Serializable
    @SerialName("key_button")
    data class KeyButton(
        val label: String,
        val shape: KeymapButtonShape = KeymapButtonShape.CIRCLE,
        val action: KeymapAction,
        val toggleHold: Boolean = false,
    ) : KeymapControlKind()

    @Serializable
    @SerialName("radial_menu")
    data class RadialMenu(
        val label: String,
        val slices: List<KeymapRadialSlice>,
    ) : KeymapControlKind()

    @Serializable
    @SerialName("touch_look_pad")
    data class TouchLookPad(
        val width: Float = 0.44f,
        val height: Float = 0.65f,
        val sensitivity: Float = 1.0f,
        val invertY: Boolean = false,
    ) : KeymapControlKind()
}

@Serializable
data class KeymapControl(
    val id: String,
    val x: Float,
    val y: Float,
    val size: Float = 0.12f,
    val opacity: Float = 0.65f,
    val kind: KeymapControlKind,
)

@Serializable
data class KeymapProfile(
    val schemaVersion: Int = 1,
    val id: String,
    val name: String,
    val description: String? = null,
    val hostId: String? = null,
    val controls: List<KeymapControl> = emptyList(),
    val updatedAt: String = "",
)

/**
 * Pure-Kotlin live virtual keymap execution engine. Tracks every active key, mouse button,
 * toggle-hold state, virtual stick axis, and gamepad trigger pressed by on-screen controls,
 * emitting key-down/up, `0x36` relative mouse look deltas, or `0x3E` XUSB slot-0 reports, and
 * guaranteeing zero stuck inputs via [releaseAllControls] on editor toggle, disconnect, or lock.
 */
class KeymapRuntimeController(
    private val inputController: RemoteInputController,
    private val sendGamepadReport: (GamepadReportInfo) -> Unit,
    private val isGamepadAllowed: () -> Boolean = { true },
) {
    private val heldKeysByControl = mutableMapOf<String, MutableSet<String>>()
    private val keyRefCount = mutableMapOf<String, Int>()
    private val heldMouseByControl = mutableMapOf<String, MutableSet<Int>>()
    private val mouseRefCount = mutableMapOf<Int, Int>()
    private val toggledControls = mutableSetOf<String>()

    private val gamepadButtonsByControl = mutableMapOf<String, Int>()
    private var leftTriggerActiveControls = mutableSetOf<String>()
    private var rightTriggerActiveControls = mutableSetOf<String>()
    private var leftStickX: Short = 0
    private var leftStickY: Short = 0
    private var rightStickX: Short = 0
    private var rightStickY: Short = 0
    private var gamepadSeq: Int = 0
    private var gamepadConnected: Boolean = false

    fun isControlToggled(controlId: String): Boolean = toggledControls.contains(controlId)

    /**
     * Handles press/release of a [KeymapControlKind.KeyButton] or D-pad directional action.
     * When [toggleHold] is true, tapping toggles held state cleanly.
     */
    fun onActionInput(
        controlId: String,
        action: KeymapAction,
        pressed: Boolean,
        toggleHold: Boolean = false,
    ) {
        if (!inputController.inputAllowed) return
        if (toggleHold) {
            if (!pressed) return
            val nextHeld = if (toggledControls.contains(controlId)) {
                toggledControls.remove(controlId)
                false
            } else {
                toggledControls.add(controlId)
                true
            }
            applyActionState(controlId, action, nextHeld)
        } else {
            applyActionState(controlId, action, pressed)
        }
    }

    /** Fires a one-shot radial wheel slice action on finger lift. */
    fun fireOneShotAction(action: KeymapAction) {
        if (!inputController.inputAllowed) return
        when (action) {
            is KeymapAction.KeyChord -> inputController.sendHotkey(action.keys)
            is KeymapAction.MouseButton -> inputController.clickButton(action.buttonMask)
            is KeymapAction.MouseWheel -> inputController.sendScroll(action.deltaY.toInt(), action.deltaX.toInt())
            is KeymapAction.GamepadButton -> {
                if (isGamepadAllowed()) {
                    emitGamepad(extraButtons = action.buttonMask and RemoteGamepadBits.VALID_MASK)
                    emitGamepad(extraButtons = 0)
                }
            }
            is KeymapAction.GamepadTrigger -> {
                if (isGamepadAllowed()) {
                    emitGamepad(
                        forceLt = if (!action.isRight) 255 else null,
                        forceRt = if (action.isRight) 255 else null,
                    )
                    emitGamepad()
                }
            }
        }
    }

    /**
     * Updates a virtual WASD movement pad from normalized `(-1f..1f)` deflection with deadzone and
     * optional outer-ring auto-sprint (> 0.85 deflection).
     */
    fun onWasdVector(
        controlId: String,
        pad: KeymapControlKind.WasdPad,
        nx: Float,
        ny: Float,
        active: Boolean,
    ) {
        if (!inputController.inputAllowed) return
        val desired = linkedSetOf<String>()
        if (active) {
            val mag = hypot(nx.toDouble(), ny.toDouble()).toFloat()
            val dz = pad.deadzone.coerceIn(0.05f, 0.6f)
            if (mag >= dz) {
                if (ny <= -dz) desired += pad.upKey
                if (ny >= dz) desired += pad.downKey
                if (nx <= -dz) desired += pad.leftKey
                if (nx >= dz) desired += pad.rightKey
                if (mag >= 0.85f && !pad.sprintKey.isNullOrBlank()) {
                    desired += pad.sprintKey
                }
            }
        }
        syncControlKeys(controlId, desired)
    }

    /**
     * Updates a virtual analog thumbstick routed to `0x3E GamepadEvent` (`-32768..32767`, up-positive
     * XInput Y convention: Android drag up has negative `ny`, inverted to positive `thumbY`).
     */
    fun onAnalogStickVector(
        controlId: String,
        stick: KeymapControlKind.AnalogStick,
        nx: Float,
        ny: Float,
        active: Boolean,
    ) {
        if (!inputController.inputAllowed || !isGamepadAllowed()) return
        val dz = stick.deadzone.coerceIn(0f, 0.5f)
        val clampedX = if (!active || abs(nx) < dz) 0f else nx.coerceIn(-1f, 1f)
        val clampedY = if (!active || abs(ny) < dz) 0f else (-ny).coerceIn(-1f, 1f)
        val ix = (clampedX * 32767f).roundToInt().coerceIn(-32768, 32767).toShort()
        val iy = (clampedY * 32767f).roundToInt().coerceIn(-32768, 32767).toShort()
        when (stick.side) {
            KeymapStickSide.LEFT -> {
                leftStickX = ix
                leftStickY = iy
            }
            KeymapStickSide.RIGHT -> {
                rightStickX = ix
                rightStickY = iy
            }
        }
        gamepadConnected = true
        emitGamepad()
    }

    /** Routes touch-look camera drags directly to `0x36 RelativeMouseEvent` with sensitivity & invertY. */
    fun onTouchLookDelta(pad: KeymapControlKind.TouchLookPad, dxPx: Float, dyPx: Float) {
        if (!inputController.inputAllowed) return
        val sens = pad.sensitivity.coerceIn(0.1f, 5.0f)
        val rx = (dxPx * sens).roundToInt()
        val rawY = (dyPx * sens).roundToInt()
        val ry = if (pad.invertY) -rawY else rawY
        if (rx != 0 || ry != 0) {
            inputController.moveRelative(rx, ry)
        }
    }

    /** Immediately releases every active key, mouse button, toggle-hold, and virtual gamepad stick/button. */
    fun releaseAllControls() {
        toggledControls.clear()
        val allControlIds = heldKeysByControl.keys.toList()
        allControlIds.forEach { cid -> syncControlKeys(cid, emptySet()) }
        heldKeysByControl.clear()
        keyRefCount.clear()

        val mouseIds = heldMouseByControl.keys.toList()
        mouseIds.forEach { cid ->
            heldMouseByControl.remove(cid)?.forEach { bit ->
                decrementMouseBit(bit)
            }
        }
        mouseRefCount.clear()

        val hadGamepad = gamepadConnected ||
            gamepadButtonsByControl.isNotEmpty() ||
            leftTriggerActiveControls.isNotEmpty() ||
            rightTriggerActiveControls.isNotEmpty() ||
            leftStickX != 0.toShort() || leftStickY != 0.toShort() ||
            rightStickX != 0.toShort() || rightStickY != 0.toShort()
        gamepadButtonsByControl.clear()
        leftTriggerActiveControls.clear()
        rightTriggerActiveControls.clear()
        leftStickX = 0
        leftStickY = 0
        rightStickX = 0
        rightStickY = 0
        if (hadGamepad) {
            emitGamepad(connected = gamepadConnected)
        }
    }

    private fun applyActionState(controlId: String, action: KeymapAction, pressed: Boolean) {
        when (action) {
            is KeymapAction.KeyChord -> {
                syncControlKeys(controlId, if (pressed) action.keys.toSet() else emptySet())
            }
            is KeymapAction.MouseButton -> {
                val bits = heldMouseByControl.getOrPut(controlId) { mutableSetOf() }
                if (pressed) {
                    if (bits.add(action.buttonMask)) {
                        incrementMouseBit(action.buttonMask)
                    }
                } else {
                    if (bits.remove(action.buttonMask)) {
                        decrementMouseBit(action.buttonMask)
                    }
                    if (bits.isEmpty()) heldMouseByControl.remove(controlId)
                }
            }
            is KeymapAction.MouseWheel -> {
                if (pressed) {
                    inputController.sendScroll(action.deltaY.toInt(), action.deltaX.toInt())
                }
            }
            is KeymapAction.GamepadButton -> {
                if (!isGamepadAllowed()) return
                val mask = action.buttonMask and RemoteGamepadBits.VALID_MASK
                if (pressed) {
                    gamepadButtonsByControl[controlId] = mask
                    gamepadConnected = true
                } else {
                    gamepadButtonsByControl.remove(controlId)
                }
                emitGamepad()
            }
            is KeymapAction.GamepadTrigger -> {
                if (!isGamepadAllowed()) return
                val set = if (action.isRight) rightTriggerActiveControls else leftTriggerActiveControls
                if (pressed) {
                    set.add(controlId)
                    gamepadConnected = true
                } else {
                    set.remove(controlId)
                }
                emitGamepad()
            }
        }
    }

    private fun syncControlKeys(controlId: String, desired: Set<String>) {
        val current = heldKeysByControl.getOrPut(controlId) { mutableSetOf() }
        val toRelease = current.filter { it !in desired }
        val toPress = desired.filter { it !in current }
        toRelease.forEach { key ->
            current.remove(key)
            val nextCount = (keyRefCount[key] ?: 1) - 1
            if (nextCount <= 0) {
                keyRefCount.remove(key)
                inputController.sendKeyName(key, false)
            } else {
                keyRefCount[key] = nextCount
            }
        }
        toPress.forEach { key ->
            current.add(key)
            val prevCount = keyRefCount[key] ?: 0
            keyRefCount[key] = prevCount + 1
            if (prevCount == 0) {
                inputController.sendKeyName(key, true)
            }
        }
        if (current.isEmpty()) {
            heldKeysByControl.remove(controlId)
        }
    }

    private fun incrementMouseBit(bit: Int) {
        val prev = mouseRefCount[bit] ?: 0
        mouseRefCount[bit] = prev + 1
        if (prev == 0) {
            inputController.setMouseButton(bit, true)
        }
    }

    private fun decrementMouseBit(bit: Int) {
        val next = (mouseRefCount[bit] ?: 1) - 1
        if (next <= 0) {
            mouseRefCount.remove(bit)
            inputController.setMouseButton(bit, false)
        } else {
            mouseRefCount[bit] = next
        }
    }

    private fun emitGamepad(
        connected: Boolean = gamepadConnected,
        extraButtons: Int = 0,
        forceLt: Int? = null,
        forceRt: Int? = null,
    ) {
        var mask = extraButtons and RemoteGamepadBits.VALID_MASK
        gamepadButtonsByControl.values.forEach { mask = mask or it }
        val lt = forceLt ?: if (leftTriggerActiveControls.isNotEmpty()) 255 else 0
        val rt = forceRt ?: if (rightTriggerActiveControls.isNotEmpty()) 255 else 0
        gamepadSeq = (gamepadSeq + 1) and 0xFFFF
        sendGamepadReport(
            GamepadReportInfo(
                slot = 0,
                connected = connected,
                buttons = mask and RemoteGamepadBits.VALID_MASK,
                leftTrigger = lt.coerceIn(0, 255),
                rightTrigger = rt.coerceIn(0, 255),
                thumbLx = leftStickX,
                thumbLy = leftStickY,
                thumbRx = rightStickX,
                thumbRy = rightStickY,
                seq = gamepadSeq,
            ),
        )
    }
}
