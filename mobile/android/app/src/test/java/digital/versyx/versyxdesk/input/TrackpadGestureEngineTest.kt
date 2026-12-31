package digital.versyx.versyxdesk.input

import digital.versyx.versyxdesk.FakeDesktopSessionHandle
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class TrackpadGestureEngineTest {

    @Test
    fun singleTapEmitsLeftClickAndTwoFingerTapEmitsRightClick() {
        var now = 1_000L
        val session = FakeDesktopSessionHandle(allowRelativeMouse = true)
        val controller = RemoteInputController({ session }).apply {
            relativeMouseSupported = true
            updateDesktopGeometry(1920, 1080)
        }
        val engine = TrackpadGestureEngine(
            inputController = controller,
            onPinchZoomPan = { _, _, _, _, _ -> },
            clockMs = { now },
        )

        // Single tap -> LMB down (0x01) then LMB up (0x00).
        engine.onPointerDown(1L, 200f, 300f)
        now += 60L
        engine.onPointerUp(1L)
        assertTrue(session.relativeMouseCalls.any { it.buttonMask == RemoteInputController.BUTTON_LEFT })
        assertEquals(0, session.relativeMouseCalls.last().buttonMask)

        // Two-finger tap -> RMB down (0x04) then RMB up (0x00).
        session.relativeMouseCalls.clear()
        now += 500L
        engine.onPointerDown(1L, 200f, 300f)
        engine.onPointerDown(2L, 260f, 300f)
        now += 80L
        engine.onPointerUp(1L)
        engine.onPointerUp(2L)
        assertTrue(session.relativeMouseCalls.any { it.buttonMask == RemoteInputController.BUTTON_RIGHT })
        assertEquals(0, session.relativeMouseCalls.last().buttonMask)
    }

    @Test
    fun doubleTapAndDragHoldsLeftButtonUntilLift() {
        var now = 1_000L
        val session = FakeDesktopSessionHandle(allowRelativeMouse = true)
        val controller = RemoteInputController({ session }).apply {
            relativeMouseSupported = true
            updateDesktopGeometry(1920, 1080)
        }
        val engine = TrackpadGestureEngine(controller, { _, _, _, _, _ -> }, clockMs = { now })

        // First tap
        engine.onPointerDown(1L, 100f, 100f)
        now += 50L
        engine.onPointerUp(1L)
        session.relativeMouseCalls.clear()

        // Second tap within 280 ms + drag
        now += 100L
        engine.onPointerDown(2L, 102f, 101f)
        engine.onPointerMove(2L, 140f, 120f)
        assertTrue(session.relativeMouseCalls.any { it.dx > 0 && it.buttonMask == RemoteInputController.BUTTON_LEFT })

        engine.onPointerUp(2L)
        assertEquals(0, session.relativeMouseCalls.last().buttonMask)
    }

    @Test
    fun disambiguatesTwoFingerScrollFromPinchZoomAndRespectsViewOnlyAndRdpFallback() {
        var now = 1_000L
        val session = FakeDesktopSessionHandle(allowRelativeMouse = false)
        val controller = RemoteInputController({ session }).apply {
            relativeMouseSupported = false
            updateDesktopGeometry(1920, 1080)
        }
        var pinchCount = 0
        val engine = TrackpadGestureEngine(
            inputController = controller,
            onPinchZoomPan = { _, _, _, _, _ -> pinchCount += 1 },
            clockMs = { now },
        )

        // Parallel 2-finger vertical drag -> sends scroll wheel (fallback sendWheel on RDP/VNC).
        engine.onPointerDown(1L, 100f, 200f)
        engine.onPointerDown(2L, 200f, 200f)
        engine.onPointerMove(1L, 100f, 230f)
        engine.onPointerMove(2L, 200f, 230f)
        engine.onPointerUp(1L)
        engine.onPointerUp(2L)
        assertTrue("Parallel 2-finger drag should emit wheel events", session.wheelCalls.isNotEmpty())
        assertEquals(0, pinchCount)

        // Spreading 2 fingers (>8% ratio change) -> invokes local pinch zoom, not scroll.
        session.wheelCalls.clear()
        engine.onPointerDown(3L, 200f, 200f)
        engine.onPointerDown(4L, 300f, 200f)
        engine.onPointerMove(3L, 170f, 200f)
        engine.onPointerMove(4L, 330f, 200f)
        engine.onPointerUp(3L)
        engine.onPointerUp(4L)
        assertTrue("Spreading fingers should activate pinch zoom", pinchCount > 0)
        assertTrue(session.wheelCalls.isEmpty())

        // View-Only mode blocks all pointer mutations.
        session.mouseCalls.clear()
        controller.inputAllowed = false
        engine.onPointerDown(5L, 50f, 50f)
        now += 40L
        engine.onPointerUp(5L)
        assertTrue(session.mouseCalls.isEmpty())
    }

    @Test
    fun absoluteTrackpadModeAvoidsRelativeMouseDriftWhilePreservingGamingRelativeMouse() {
        var now = 1_000L
        val session = FakeDesktopSessionHandle(allowRelativeMouse = true)
        val controller = RemoteInputController({ session }).apply {
            relativeMouseSupported = true
            trackpadUseAbsoluteCoordinates = true
            updateDesktopGeometry(1920, 1080)
        }
        val engine = TrackpadGestureEngine(controller, { _, _, _, _, _ -> }, clockMs = { now })

        // Trackpad drag, click, drag-lock, scroll, and button release all emit absolute/wheel events.
        engine.onPointerDown(1L, 100f, 100f)
        engine.onPointerMove(1L, 120f, 110f)
        engine.onPointerUp(1L)
        assertTrue("Trackpad drag should use absolute mouse calls", session.mouseCalls.isNotEmpty())
        assertTrue("Trackpad drag must not emit relative mouse calls", session.relativeMouseCalls.isEmpty())

        controller.setDragLock(true)
        assertTrue(session.relativeMouseCalls.isEmpty())
        assertEquals(RemoteInputController.BUTTON_LEFT, session.mouseCalls.last().buttonMask)

        controller.sendScroll(deltaY = 120, deltaX = 0)
        assertTrue(session.wheelCalls.isNotEmpty())
        assertTrue(session.relativeMouseCalls.isEmpty())

        controller.releaseAllHeldMouseButtons()
        assertEquals(0, session.mouseCalls.last().buttonMask)
        assertTrue(session.relativeMouseCalls.isEmpty())

        // Direct pointer-capture / touch-look `moveRelative` still uses true 0x36 RelativeMouse.
        controller.moveRelative(15, -10)
        assertEquals(1, session.relativeMouseCalls.size)
        assertEquals(15, session.relativeMouseCalls.first().dx)
    }
}
