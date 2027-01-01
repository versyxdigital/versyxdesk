package digital.versyx.versyxdesk.keymap

import digital.versyx.versyxdesk.FakeDesktopSessionHandle
import digital.versyx.versyxdesk.FakeMobileCoreBridge
import digital.versyx.versyxdesk.core.GamepadReportInfo
import digital.versyx.versyxdesk.input.RemoteInputController
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class KeymapProfileAndRuntimeTest {

    @get:Rule
    val tempFolder = TemporaryFolder()

    @Test
    fun profileStoreSeedsThreeBuiltInPresetsAndResolvesPerHost() {
        val bridge = FakeMobileCoreBridge()
        val store = KeymapProfileStore(tempFolder.newFolder("km"), bridge)

        assertEquals(3, store.profiles.value.size)
        val custom = KeymapProfile(
            id = "custom-host-1",
            name = "Apex Custom",
            hostId = "host-42",
            controls = listOf(
                KeymapControl("jump", 0.8f, 0.8f, 0.12f, 0.7f, KeymapControlKind.KeyButton("JUMP", KeymapButtonShape.CIRCLE, KeymapAction.KeyChord(listOf("space")))),
            ),
        )
        assertTrue(store.saveProfile(custom).isSuccess)
        assertEquals("custom-host-1", store.profileForHost("host-42", null).id)

        val exported = store.exportProfileJson(custom).getOrThrow()
        val reimported = store.importProfileJson(exported).getOrThrow()
        assertEquals("Apex Custom", reimported.name)
        assertEquals(1, reimported.controls.size)

        // Bounded SAF stream reader rejects files > 256 KiB before full heap load
        val oversized = ByteArray(KeymapProfileStore.MAX_KEYMAP_JSON_BYTES + 16) { 'a'.code.toByte() }
        var threw = false
        try {
            KeymapProfileStore.readBoundedUtf8(oversized.inputStream())
        } catch (_: IllegalArgumentException) {
            threw = true
        }
        assertTrue("Expected > 256 KiB keymap stream to be rejected", threw)
    }

    @Test
    fun wasdDeadzoneAutoSprintAndReleaseAllGuaranteesZeroStuckKeys() {
        val handle = FakeDesktopSessionHandle()
        val input = RemoteInputController(sessionProvider = { handle })
        val reports = mutableListOf<GamepadReportInfo>()
        val runtime = KeymapRuntimeController(input, sendGamepadReport = { reports += it })

        val pad = KeymapControlKind.WasdPad(sprintKey = "shift", deadzone = 0.2f)
        // Inside deadzone -> no keys pressed
        runtime.onWasdVector("wasd", pad, 0.05f, -0.05f, active = true)
        assertTrue(handle.keyCalls.isEmpty())

        // Push full forward (ny = -0.95) -> presses W and auto-sprint Shift
        runtime.onWasdVector("wasd", pad, 0f, -0.95f, active = true)
        assertTrue(handle.keyCalls.any { it.keyName == "w" && it.pressed })
        assertTrue(handle.keyCalls.any { it.keyName == "shift" && it.pressed })

        // releaseAllControls must emit key-up for every held key
        handle.keyCalls.clear()
        runtime.releaseAllControls()
        assertTrue(handle.keyCalls.any { it.keyName == "w" && !it.pressed })
        assertTrue(handle.keyCalls.any { it.keyName == "shift" && !it.pressed })
    }

    @Test
    fun analogStickInvertsYToXInputUpPositiveAndTouchLookAppliesInvertY() {
        val handle = FakeDesktopSessionHandle(allowRelativeMouse = true)
        val input = RemoteInputController(sessionProvider = { handle }).apply {
            relativeMouseSupported = true
        }
        val reports = mutableListOf<GamepadReportInfo>()
        val runtime = KeymapRuntimeController(input, sendGamepadReport = { reports += it })

        // Dragging virtual stick UP on Android gives ny = -1.0 -> XInput thumbLy must be +32767
        runtime.onAnalogStickVector("ls", KeymapControlKind.AnalogStick(KeymapStickSide.LEFT), nx = 0.5f, ny = -1.0f, active = true)
        assertEquals(1, reports.size)
        assertEquals(32767.toShort(), reports.last().thumbLy)
        assertTrue(reports.last().thumbLx > 15000)

        // TouchLookPad with invertY=true flips positive Android dy into negative remote dy
        runtime.onTouchLookDelta(KeymapControlKind.TouchLookPad(sensitivity = 2.0f, invertY = true), dxPx = 5f, dyPx = 10f)
        assertEquals(10, handle.relativeMouseCalls.last().dx)
        assertEquals(-20, handle.relativeMouseCalls.last().dy)

        // Toggle hold button flips cleanly and releases on releaseAllControls()
        val action = KeymapAction.KeyChord(listOf("ctrl"))
        runtime.onActionInput("crouch", action, pressed = true, toggleHold = true)
        assertTrue(runtime.isControlToggled("crouch"))
        runtime.releaseAllControls()
        assertFalse(runtime.isControlToggled("crouch"))
    }
}
