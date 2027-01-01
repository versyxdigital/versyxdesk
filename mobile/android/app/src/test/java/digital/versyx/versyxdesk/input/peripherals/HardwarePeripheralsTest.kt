package digital.versyx.versyxdesk.input.peripherals

import android.view.KeyEvent
import android.view.MotionEvent
import digital.versyx.versyxdesk.FakeDesktopSessionHandle
import digital.versyx.versyxdesk.FakeMobileCoreBridge
import digital.versyx.versyxdesk.core.GamepadReportInfo
import digital.versyx.versyxdesk.core.RemoteGamepadBits
import digital.versyx.versyxdesk.core.RemotePenEvent
import digital.versyx.versyxdesk.core.RemotePenPhase
import digital.versyx.versyxdesk.core.ViewportScaleMode
import digital.versyx.versyxdesk.input.RemoteInputController
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.PI

class HardwarePeripheralsTest {

    @Test
    fun hardwareKeyboardMapsCanonicalTokensAndDetectsReleaseChord() {
        assertEquals("a", HardwareKeyboardMapper.mapKeyCode(KeyEvent.KEYCODE_A))
        assertEquals("f12", HardwareKeyboardMapper.mapKeyCode(KeyEvent.KEYCODE_F12))
        assertEquals("ctrl", HardwareKeyboardMapper.mapKeyCode(KeyEvent.KEYCODE_CTRL_LEFT))
        assertEquals("win", HardwareKeyboardMapper.mapKeyCode(KeyEvent.KEYCODE_META_LEFT))
        assertEquals("escape", HardwareKeyboardMapper.mapKeyCode(KeyEvent.KEYCODE_ESCAPE))
        assertEquals("[", HardwareKeyboardMapper.mapKeyCode(KeyEvent.KEYCODE_LEFT_BRACKET))
        assertEquals("]", HardwareKeyboardMapper.mapKeyCode(KeyEvent.KEYCODE_RIGHT_BRACKET))
        assertEquals("quote", HardwareKeyboardMapper.mapKeyCode(KeyEvent.KEYCODE_APOSTROPHE))
        assertEquals("backtick", HardwareKeyboardMapper.mapKeyCode(KeyEvent.KEYCODE_GRAVE))

        val mask = HardwarePointerCaptureHost.extractButtonMask(
            MotionEvent.BUTTON_PRIMARY or MotionEvent.BUTTON_SECONDARY or MotionEvent.BUTTON_BACK,
        )
        assertEquals(
            RemoteInputController.BUTTON_LEFT or RemoteInputController.BUTTON_RIGHT or HardwarePointerCaptureHost.BUTTON_X1,
            mask,
        )
    }

    @Test
    fun pointerCaptureDispatchesRelativeDeltasAndReleasesButtonsOnLoss() {
        val handle = FakeDesktopSessionHandle(allowRelativeMouse = true)
        val input = RemoteInputController(sessionProvider = { handle }).apply {
            relativeMouseSupported = true
        }
        val capture = HardwarePointerCaptureHost(input)

        assertTrue(capture.dispatchCapturedSample(dx = 12, dy = -6, buttonMask = RemoteInputController.BUTTON_LEFT, scrollY = 120))
        assertTrue(handle.relativeMouseCalls.any { it.dx == 12 && it.dy == -6 })
        assertTrue(handle.relativeMouseCalls.any { it.deltaY == 120.toShort() })
        assertEquals(RemoteInputController.BUTTON_LEFT, input.heldButtonMask)

        capture.onSystemPointerCaptureChanged(false)
        assertEquals(0, input.heldButtonMask)
        assertFalse(capture.isCaptured)
    }

    @Test
    fun physicalGamepadInvertsYAxisMapsButtonsAndFallsBackToKeymapWhenHostUnavailable() {
        val handle = FakeDesktopSessionHandle(allowRelativeMouse = true)
        val input = RemoteInputController(sessionProvider = { handle }).apply {
            relativeMouseSupported = true
        }
        val reports = mutableListOf<GamepadReportInfo>()
        var nativeAvailable = true
        val manager = PhysicalGamepadManager(
            context = null,
            inputController = input,
            onSendGamepadReport = { reports += it },
            isNativeGamepadAvailable = { nativeAvailable },
        )

        val slot = manager.registerVirtualControllerForTest(deviceId = 7, name = "Xbox Wireless")
        assertNotNull(slot)
        assertEquals(0, slot)

        // Native 0x3E path: Android ly = -1.0 (up) -> +32767 XInput Y
        manager.dispatchButtonChange(7, RemoteGamepadBits.A, pressed = true)
        manager.dispatchAxesUpdate(7, lx = 0f, ly = -1.0f, rx = 0f, ry = 0f, lt = 0.5f, rt = 1.0f)
        val last = reports.last()
        assertEquals(32767.toShort(), last.thumbLy)
        assertEquals(255, last.rightTrigger)
        assertTrue((last.buttons and RemoteGamepadBits.A) != 0)

        // Switch to Controller-to-Keymap fallback when host lacks ViGEmBus
        nativeAvailable = false
        handle.keyCalls.clear()
        manager.dispatchAxesUpdate(7, lx = 0f, ly = -0.9f, rx = 0.5f, ry = 0f, lt = 0f, rt = 0.8f)
        assertTrue(handle.keyCalls.any { it.keyName == "w" && it.pressed })
        assertTrue(handle.relativeMouseCalls.isNotEmpty())
        assertEquals(RemoteInputController.BUTTON_LEFT, input.heldButtonMask)

        manager.unregisterDevice(7)
        assertEquals(0, input.heldButtonMask)
    }

    @Test
    fun stylusComputesPolarTiltAndFallsBackWhenPenUnsupported() {
        val bridge = FakeMobileCoreBridge()
        val handle = FakeDesktopSessionHandle(allowPenEvents = true)
        val input = RemoteInputController(sessionProvider = { handle })
        val layout = bridge.computeViewportLayout(1920f, 1080f, 1920, 1080, ViewportScaleMode.FIT, 1f, 0f, 0f, 0f)

        val (tx, ty) = StylusInputHandler.computeTiltDegrees((PI / 4.0).toFloat(), (PI / 2.0).toFloat())
        assertTrue(tx in 40..50)
        assertTrue(ty in -5..5)

        var penSupported = true
        val stylus = StylusInputHandler(
            coreBridge = bridge,
            inputController = input,
            sendPenEvent = { handle.sendPenEvent(it) },
            isPenSupported = { penSupported },
        )
        assertTrue(
            stylus.dispatchSample(
                viewX = 400f,
                viewY = 300f,
                phase = RemotePenPhase.DOWN,
                pressureNormalized = 0.5f,
                tiltRadians = 0.2f,
                orientationRadians = 0f,
                barrelPressed = true,
                eraserActive = false,
                layout = layout,
            ),
        )
        assertEquals(1, handle.penEvents.size)
        assertEquals(RemotePenEvent.FLAG_BARREL, handle.penEvents.first().penFlags)
        assertEquals(512, handle.penEvents.first().pressure)

        // Fallback to right-click when pen unsupported and barrel held
        penSupported = false
        handle.mouseCalls.clear()
        stylus.dispatchSample(500f, 250f, RemotePenPhase.DOWN, 0.5f, 0f, 0f, barrelPressed = true, eraserActive = false, layout = layout)
        assertEquals(RemoteInputController.BUTTON_RIGHT, input.heldButtonMask)
    }
}
