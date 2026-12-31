package digital.versyx.versyxdesk.input

import digital.versyx.versyxdesk.FakeDesktopSessionHandle
import digital.versyx.versyxdesk.FakeMobileCoreBridge
import digital.versyx.versyxdesk.core.TouchContactPhase
import digital.versyx.versyxdesk.core.ViewportScaleMode
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class DirectTouchHandlerTest {

    @Test
    fun nativeMultiTouchMapsUpToTenContactsWithPrimaryConfidenceAndCancelCleanup() {
        val bridge = FakeMobileCoreBridge()
        val session = FakeDesktopSessionHandle()
        val controller = RemoteInputController({ session }).apply {
            touchInputSupported = true
            updateDesktopGeometry(1920, 1080)
        }
        val layout = bridge.computeViewportLayout(1920f, 1080f, 1920, 1080, ViewportScaleMode.FIT, 1f, 0f, 0f, 0f)
        val handler = DirectTouchHandler(bridge, controller)

        // Add 12 pointers; protocol caps simultaneous contacts strictly at 10.
        val active = mutableListOf<TouchPointerSample>()
        for (i in 1..12) {
            val s = TouchPointerSample(pointerId = i.toLong(), viewX = i * 40f, viewY = 100f, pressure = 1.5f)
            active += s
            handler.onPointerDown(s, active, layout)
        }

        val lastBatch = session.touchBatches.last().second
        assertEquals(10, lastBatch.size)
        val primaryCount = lastBatch.count { (it.flags and RemoteInputController.TOUCH_FLAG_PRIMARY) != 0 }
        assertEquals(1, primaryCount)
        assertTrue(lastBatch.all { (it.flags and RemoteInputController.TOUCH_FLAG_CONFIDENCE) != 0 })
        assertTrue(lastBatch.all { it.pressure in 0..1024 })

        // Cancel emits CANCEL phase for every active contact so zero touches stick on Windows.
        handler.cancelAll()
        val cancelBatch = session.touchBatches.last().second
        assertEquals(10, cancelBatch.size)
        assertTrue(cancelBatch.all { it.phase == TouchContactPhase.CANCEL && it.pressure == 0 })
    }

    @Test
    fun nonTouchHostFallsBackToAbsoluteMouseAndLongPressRightClick() {
        var now = 1_000L
        val bridge = FakeMobileCoreBridge()
        val session = FakeDesktopSessionHandle()
        val controller = RemoteInputController({ session }).apply {
            touchInputSupported = false
            updateDesktopGeometry(1920, 1080)
        }
        val layout = bridge.computeViewportLayout(1920f, 1080f, 1920, 1080, ViewportScaleMode.FIT, 1f, 0f, 0f, 0f)
        val handler = DirectTouchHandler(bridge, controller, clockMs = { now })

        val down = TouchPointerSample(1L, 500f, 400f)
        handler.onPointerDown(down, listOf(down), layout)
        assertEquals(RemoteInputController.BUTTON_LEFT, session.mouseCalls.last().buttonMask)

        // Hold still >= 450 ms -> triggers right-click pulse.
        now += 500L
        handler.onPointerMove(listOf(down.copy(viewX = 502f, viewY = 401f)), layout)
        assertTrue(session.mouseCalls.any { it.buttonMask == RemoteInputController.BUTTON_RIGHT })
        handler.onPointerUp(down, emptyList(), layout)
        assertEquals(0, session.mouseCalls.last().buttonMask)
    }

    @Test
    fun pureKotlinDirectTouchMappingMatchesBridgeUnderZoomAndPan() {
        val bridge = FakeMobileCoreBridge()
        val session = FakeDesktopSessionHandle()
        val controller = RemoteInputController({ session }).apply {
            touchInputSupported = true
            updateDesktopGeometry(1920, 1080)
        }
        val layout = bridge.computeViewportLayout(1080f, 1920f, 1920, 1080, ViewportScaleMode.FIT, 2.5f, -120f, 80f, 0f)
        val handler = DirectTouchHandler(bridge, controller)

        val sample = TouchPointerSample(pointerId = 1L, viewX = 540f, viewY = 960f)
        handler.onPointerDown(sample, listOf(sample), layout)
        val expected = bridge.viewportPointToDesktop(sample.viewX, sample.viewY, layout)
        val emitted = session.touchBatches.last().second.single()
        assertEquals(expected.x, emitted.x)
        assertEquals(expected.y, emitted.y)
    }
}
