package digital.versyx.versyxdesk.input

import digital.versyx.versyxdesk.core.DesktopCoordinate
import digital.versyx.versyxdesk.core.MobileCoreBridge
import digital.versyx.versyxdesk.core.RemoteTouchContact
import digital.versyx.versyxdesk.core.TouchContactPhase
import digital.versyx.versyxdesk.core.ViewportLayoutRect
import kotlin.math.floor
import kotlin.math.hypot
import kotlin.math.roundToInt

data class TouchPointerSample(
    val pointerId: Long,
    val viewX: Float,
    val viewY: Float,
    val pressure: Float = 0.5f,
    val touchMajorPx: Float = 18f,
    val touchMinorPx: Float = 18f,
)

/**
 * Handles Direct Touch mode for phones and tablets:
 * - On Versyx Native v2 hosts (`touchInputSupported == true`), translates up to 10 simultaneous
 *   touch contacts directly into Native v2 `0x3F TouchEvent` batches (`TOUCH_FLAG_PRIMARY` /
 *   `TOUCH_FLAG_CONFIDENCE`, pressure `0..1024`, desktop-scaled contact geometry) with guaranteed
 *   `CANCEL`/`UP` cleanup so contacts never stick.
 * - On Direct RDP / Direct VNC / legacy hosts (`touchInputSupported == false`), maps single-finger
 *   touches to absolute mouse clicks/drags with long-press right-click (`>= 450 ms`) and 2-finger
 *   scroll/pinch.
 */
class DirectTouchHandler(
    @Suppress("unused") private val coreBridge: MobileCoreBridge,
    private val inputController: RemoteInputController,
    private val onPinchZoomPan: (scaleFactor: Float, focusX: Float, focusY: Float, panDx: Float, panDy: Float) -> Unit = { _, _, _, _, _ -> },
    private val clockMs: () -> Long = { System.currentTimeMillis() },
) {
    private data class ActiveNativeContact(
        val contactId: Int,
        var desktopX: Int,
        var desktopY: Int,
        var width: Int,
        var height: Int,
        var pressure: Int,
    )

    private val activeNativeContacts = linkedMapOf<Long, ActiveNativeContact>()
    private var primaryPointerId: Long? = null
    private var nextContactId: Int = 1

    // Fallback mouse state for RDP/VNC hosts without native PT_TOUCH.
    private var fallbackDownMs: Long = 0L
    private var fallbackDownViewX: Float = 0f
    private var fallbackDownViewY: Float = 0f
    private var fallbackTravel: Float = 0f
    private var fallbackLongPressFired: Boolean = false
    private var fallbackPinchLastSpan: Float = 0f
    private var fallbackPinchLastCx: Float = 0f
    private var fallbackPinchLastCy: Float = 0f

    fun onPointerDown(
        sample: TouchPointerSample,
        allActive: List<TouchPointerSample>,
        layout: ViewportLayoutRect,
    ) {
        if (inputController.touchInputSupported) {
            handleNativeTouchDown(sample, layout)
        } else {
            handleFallbackDown(sample, allActive, layout)
        }
    }

    fun onPointerMove(
        allActive: List<TouchPointerSample>,
        layout: ViewportLayoutRect,
    ) {
        if (inputController.touchInputSupported) {
            handleNativeTouchMove(allActive, layout)
        } else {
            handleFallbackMove(allActive, layout)
        }
    }

    fun onPointerUp(
        sample: TouchPointerSample,
        remaining: List<TouchPointerSample>,
        layout: ViewportLayoutRect,
    ) {
        if (inputController.touchInputSupported) {
            handleNativeTouchUp(sample, layout)
        } else {
            handleFallbackUp(sample, remaining, layout)
        }
    }

    fun cancelAll() {
        if (activeNativeContacts.isNotEmpty()) {
            val batch = activeNativeContacts.entries.map { (ptrId, c) ->
                RemoteTouchContact(
                    contactId = c.contactId,
                    phase = TouchContactPhase.CANCEL,
                    flags = flagsFor(ptrId),
                    x = c.desktopX,
                    y = c.desktopY,
                    contactWidth = c.width,
                    contactHeight = c.height,
                    pressure = 0,
                )
            }
            activeNativeContacts.clear()
            primaryPointerId = null
            inputController.sendTouchContacts(batch)
        } else {
            inputController.releaseAllHeldMouseButtons()
        }
        fallbackLongPressFired = false
        fallbackPinchLastSpan = 0f
    }

    private fun handleNativeTouchDown(sample: TouchPointerSample, layout: ViewportLayoutRect) {
        if (activeNativeContacts.size >= MAX_TOUCH_CONTACTS) return
        val pt = mapViewPointToDesktop(sample.viewX, sample.viewY, layout)
        val cid = nextContactId++
        if (nextContactId > 60_000) nextContactId = 1
        if (primaryPointerId == null) {
            primaryPointerId = sample.pointerId
        }
        val (cw, ch) = contactSizeDesktopPx(sample, layout)
        val pressure = normalizePressure(sample.pressure)
        activeNativeContacts[sample.pointerId] = ActiveNativeContact(
            contactId = cid,
            desktopX = pt.x,
            desktopY = pt.y,
            width = cw,
            height = ch,
            pressure = pressure,
        )
        val batch = activeNativeContacts.entries.map { (ptrId, c) ->
            RemoteTouchContact(
                contactId = c.contactId,
                phase = if (ptrId == sample.pointerId) TouchContactPhase.DOWN else TouchContactPhase.MOVE,
                flags = flagsFor(ptrId),
                x = c.desktopX,
                y = c.desktopY,
                contactWidth = c.width,
                contactHeight = c.height,
                pressure = c.pressure,
            )
        }
        inputController.sendTouchContacts(batch)
    }

    private fun handleNativeTouchMove(
        allActive: List<TouchPointerSample>,
        layout: ViewportLayoutRect,
    ) {
        if (activeNativeContacts.isEmpty()) return
        val byId = allActive.associateBy { it.pointerId }
        val batch = mutableListOf<RemoteTouchContact>()
        for ((ptrId, c) in activeNativeContacts) {
            val sample = byId[ptrId] ?: continue
            val pt = mapViewPointToDesktop(sample.viewX, sample.viewY, layout)
            val (cw, ch) = contactSizeDesktopPx(sample, layout)
            c.desktopX = pt.x
            c.desktopY = pt.y
            c.width = cw
            c.height = ch
            c.pressure = normalizePressure(sample.pressure)
            batch += RemoteTouchContact(
                contactId = c.contactId,
                phase = TouchContactPhase.MOVE,
                flags = flagsFor(ptrId),
                x = c.desktopX,
                y = c.desktopY,
                contactWidth = c.width,
                contactHeight = c.height,
                pressure = c.pressure,
            )
        }
        if (batch.isNotEmpty()) {
            inputController.sendTouchContacts(batch)
        }
    }

    private fun handleNativeTouchUp(sample: TouchPointerSample, layout: ViewportLayoutRect) {
        val lifted = activeNativeContacts[sample.pointerId] ?: return
        val pt = mapViewPointToDesktop(sample.viewX, sample.viewY, layout)
        lifted.desktopX = pt.x
        lifted.desktopY = pt.y
        val batch = activeNativeContacts.entries.map { (ptrId, c) ->
            val isLifted = ptrId == sample.pointerId
            RemoteTouchContact(
                contactId = c.contactId,
                phase = if (isLifted) TouchContactPhase.UP else TouchContactPhase.MOVE,
                flags = flagsFor(ptrId),
                x = c.desktopX,
                y = c.desktopY,
                contactWidth = c.width,
                contactHeight = c.height,
                pressure = if (isLifted) 0 else c.pressure,
            )
        }
        activeNativeContacts.remove(sample.pointerId)
        if (primaryPointerId == sample.pointerId) {
            primaryPointerId = activeNativeContacts.keys.firstOrNull()
        }
        inputController.sendTouchContacts(batch)
    }

    private fun handleFallbackDown(
        sample: TouchPointerSample,
        allActive: List<TouchPointerSample>,
        layout: ViewportLayoutRect,
    ) {
        if (allActive.size == 1) {
            val pt = mapViewPointToDesktop(sample.viewX, sample.viewY, layout)
            fallbackDownMs = clockMs()
            fallbackDownViewX = sample.viewX
            fallbackDownViewY = sample.viewY
            fallbackTravel = 0f
            fallbackLongPressFired = false
            inputController.setMouseButton(RemoteInputController.BUTTON_LEFT, true, pt.x, pt.y)
        } else if (allActive.size == 2) {
            // Release left click when second finger joins for pinch/zoom.
            inputController.setMouseButton(RemoteInputController.BUTTON_LEFT, false)
            val a = allActive[0]
            val b = allActive[1]
            fallbackPinchLastSpan = hypot(b.viewX - a.viewX, b.viewY - a.viewY).coerceAtLeast(1f)
            fallbackPinchLastCx = (a.viewX + b.viewX) * 0.5f
            fallbackPinchLastCy = (a.viewY + b.viewY) * 0.5f
        }
    }

    private fun handleFallbackMove(
        allActive: List<TouchPointerSample>,
        layout: ViewportLayoutRect,
    ) {
        if (allActive.size == 1) {
            val s = allActive[0]
            fallbackTravel = maxOf(
                fallbackTravel,
                hypot(s.viewX - fallbackDownViewX, s.viewY - fallbackDownViewY),
            )
            val pt = mapViewPointToDesktop(s.viewX, s.viewY, layout)
            val elapsed = clockMs() - fallbackDownMs
            if (!fallbackLongPressFired && elapsed >= LONG_PRESS_RMB_MS && fallbackTravel <= LONG_PRESS_SLOP_PX) {
                fallbackLongPressFired = true
                inputController.setMouseButton(RemoteInputController.BUTTON_LEFT, false, pt.x, pt.y)
                inputController.clickButton(RemoteInputController.BUTTON_RIGHT, pt.x, pt.y)
                return
            }
            if (!fallbackLongPressFired) {
                inputController.moveAbsolute(pt.x, pt.y)
            }
        } else if (allActive.size >= 2) {
            val a = allActive[0]
            val b = allActive[1]
            val span = hypot(b.viewX - a.viewX, b.viewY - a.viewY).coerceAtLeast(1f)
            val cx = (a.viewX + b.viewX) * 0.5f
            val cy = (a.viewY + b.viewY) * 0.5f
            if (fallbackPinchLastSpan > 0f) {
                val scale = (span / fallbackPinchLastSpan).coerceIn(0.5f, 2.0f)
                onPinchZoomPan(scale, cx, cy, cx - fallbackPinchLastCx, cy - fallbackPinchLastCy)
            }
            fallbackPinchLastSpan = span
            fallbackPinchLastCx = cx
            fallbackPinchLastCy = cy
        }
    }

    private fun handleFallbackUp(
        sample: TouchPointerSample,
        remaining: List<TouchPointerSample>,
        layout: ViewportLayoutRect,
    ) {
        if (remaining.isEmpty()) {
            val pt = mapViewPointToDesktop(sample.viewX, sample.viewY, layout)
            val elapsed = clockMs() - fallbackDownMs
            if (!fallbackLongPressFired && elapsed >= LONG_PRESS_RMB_MS && fallbackTravel <= LONG_PRESS_SLOP_PX) {
                inputController.setMouseButton(RemoteInputController.BUTTON_LEFT, false, pt.x, pt.y)
                inputController.clickButton(RemoteInputController.BUTTON_RIGHT, pt.x, pt.y)
            } else {
                inputController.setMouseButton(RemoteInputController.BUTTON_LEFT, false, pt.x, pt.y)
            }
            fallbackLongPressFired = false
            fallbackPinchLastSpan = 0f
        }
    }

    private fun flagsFor(pointerId: Long): Int {
        var flags = RemoteInputController.TOUCH_FLAG_CONFIDENCE
        if (pointerId == primaryPointerId) {
            flags = flags or RemoteInputController.TOUCH_FLAG_PRIMARY
        }
        return flags
    }

    private fun contactSizeDesktopPx(
        sample: TouchPointerSample,
        layout: ViewportLayoutRect,
    ): Pair<Int, Int> {
        val invScale = if (layout.effectiveScale > 0.01f) 1f / layout.effectiveScale else 1f
        val w = (sample.touchMajorPx * invScale).roundToInt().coerceIn(4, 256)
        val h = (sample.touchMinorPx * invScale).roundToInt().coerceIn(4, 256)
        return w to h
    }

    private fun normalizePressure(raw: Float): Int =
        if (raw.isFinite()) (raw.coerceIn(0f, 1f) * 1024f).roundToInt().coerceIn(0, 1024) else 512

    /**
     * Pure-Kotlin zero-JNA viewport-to-desktop mapping matching `versyxdesk-mobile-core/src/viewport.rs`
     * so 10-finger 120 Hz Direct Touch never incurs per-finger FFI crossings on the UI thread.
     */
    private fun mapViewPointToDesktop(
        viewX: Float,
        viewY: Float,
        layout: ViewportLayoutRect,
    ): DesktopCoordinate {
        val dw = layout.desktopW.coerceAtLeast(1)
        val dh = layout.desktopH.coerceAtLeast(1)
        val scale = if (layout.effectiveScale.isFinite() && layout.effectiveScale > 0.0001f) {
            layout.effectiveScale
        } else {
            1f
        }
        val vx = if (viewX.isFinite()) viewX else 0f
        val vy = if (viewY.isFinite()) viewY else 0f
        val rawX = (vx - layout.offsetX) / scale
        val rawY = (vy - layout.offsetY) / scale
        val inBounds = rawX >= 0f && rawX < dw.toFloat() && rawY >= 0f && rawY < dh.toFloat()
        val x = floor(rawX).toInt().coerceIn(0, dw - 1)
        val y = floor(rawY).toInt().coerceIn(0, dh - 1)
        return DesktopCoordinate(x = x, y = y, inBounds = inBounds)
    }

    companion object {
        const val MAX_TOUCH_CONTACTS = 10
        const val LONG_PRESS_RMB_MS = 450L
        const val LONG_PRESS_SLOP_PX = 16f
    }
}
