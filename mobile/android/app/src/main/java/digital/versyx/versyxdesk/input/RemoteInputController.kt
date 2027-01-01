package digital.versyx.versyxdesk.input

import digital.versyx.versyxdesk.core.DesktopSessionHandle
import digital.versyx.versyxdesk.core.RemoteTouchContact

/**
 * Authoritative input dispatcher for a live remote desktop session.
 * Enforces `inputAllowed` (Watch / View-Only scoped tokens), tracks virtual cursor coordinates for
 * keyboard-safe viewport panning and cursor rendering, manages mouse button & drag-lock state, and
 * guarantees clean modifier/button release on disconnect or backgrounding.
 */
class RemoteInputController(
    private val sessionProvider: () -> DesktopSessionHandle?,
    private val onCursorMoved: (desktopX: Int, desktopY: Int) -> Unit = { _, _ -> },
    private val onDragLockChanged: (locked: Boolean) -> Unit = {},
) {
    @Volatile
    var inputAllowed: Boolean = true
    @Volatile
    var relativeMouseSupported: Boolean = false
    @Volatile
    var trackpadUseAbsoluteCoordinates: Boolean = false
    @Volatile
    var touchInputSupported: Boolean = false
    @Volatile
    var activeMonitor: Int = 0

    @Volatile
    var desktopWidth: Int = 1920
        private set
    @Volatile
    var desktopHeight: Int = 1080
        private set

    @Volatile
    var cursorX: Int = 960
        private set
    @Volatile
    var cursorY: Int = 540
        private set

    @Volatile
    var heldButtonMask: Int = 0
        private set

    @Volatile
    var dragLocked: Boolean = false
        private set

    fun updateDesktopGeometry(width: Int, height: Int) {
        if (width <= 0 || height <= 0) return
        val wasUnset = desktopWidth == 0 || desktopHeight == 0
        desktopWidth = width
        desktopHeight = height
        if (wasUnset) {
            cursorX = width / 2
            cursorY = height / 2
        } else {
            cursorX = cursorX.coerceIn(0, width - 1)
            cursorY = cursorY.coerceIn(0, height - 1)
        }
        onCursorMoved(cursorX, cursorY)
    }

    /**
     * Moves the virtual Trackpad cursor by `(dx, dy)`. When [trackpadUseAbsoluteCoordinates] is
     * enabled (live mobile Trackpad mode), emits exact 1:1 absolute `sendMouse` coordinates so
     * the Windows pointer tracks the overlay cursor without Windows acceleration drift while
     * keeping [moveRelative] on `0x36 RelativeMouse` for pointer capture and gaming touch-look.
     */
    fun moveTrackpadDelta(dx: Int, dy: Int) {
        if (trackpadUseAbsoluteCoordinates) {
            if (!inputAllowed || (dx == 0 && dy == 0)) return
            val session = sessionProvider() ?: return
            cursorX = (cursorX + dx).coerceIn(0, (desktopWidth - 1).coerceAtLeast(0))
            cursorY = (cursorY + dy).coerceIn(0, (desktopHeight - 1).coerceAtLeast(0))
            onCursorMoved(cursorX, cursorY)
            session.sendMouse(cursorX, cursorY, effectiveButtonMask())
        } else {
            moveRelative(dx, dy)
        }
    }

    fun setTrackpadMouseButton(buttonBit: Int, pressed: Boolean) {
        if (trackpadUseAbsoluteCoordinates) {
            setMouseButton(buttonBit, pressed, atX = cursorX, atY = cursorY)
        } else {
            setMouseButton(buttonBit, pressed)
        }
    }

    fun clickTrackpadButton(buttonBit: Int) {
        if (trackpadUseAbsoluteCoordinates) {
            clickButton(buttonBit, atX = cursorX, atY = cursorY)
        } else {
            clickButton(buttonBit)
        }
    }

    fun moveRelative(dx: Int, dy: Int) {
        if (!inputAllowed || (dx == 0 && dy == 0)) return
        val session = sessionProvider() ?: return
        cursorX = (cursorX + dx).coerceIn(0, (desktopWidth - 1).coerceAtLeast(0))
        cursorY = (cursorY + dy).coerceIn(0, (desktopHeight - 1).coerceAtLeast(0))
        onCursorMoved(cursorX, cursorY)

        val mask = effectiveButtonMask()
        val sentRelative = if (relativeMouseSupported) {
            session.sendRelativeMouse(dx, dy, mask, 0, 0)
        } else {
            false
        }
        if (!sentRelative) {
            session.sendMouse(cursorX, cursorY, mask)
        }
    }

    fun moveAbsolute(x: Int, y: Int, buttonMaskOverride: Int? = null) {
        if (!inputAllowed) return
        val session = sessionProvider() ?: return
        cursorX = x.coerceIn(0, (desktopWidth - 1).coerceAtLeast(0))
        cursorY = y.coerceIn(0, (desktopHeight - 1).coerceAtLeast(0))
        onCursorMoved(cursorX, cursorY)
        val mask = buttonMaskOverride ?: effectiveButtonMask()
        session.sendMouse(cursorX, cursorY, mask)
    }

    fun setMouseButton(buttonBit: Int, pressed: Boolean, atX: Int? = null, atY: Int? = null) {
        if (!inputAllowed) return
        val session = sessionProvider() ?: return
        if (atX != null && atY != null) {
            cursorX = atX.coerceIn(0, (desktopWidth - 1).coerceAtLeast(0))
            cursorY = atY.coerceIn(0, (desktopHeight - 1).coerceAtLeast(0))
            onCursorMoved(cursorX, cursorY)
        }
        heldButtonMask = if (pressed) {
            heldButtonMask or buttonBit
        } else {
            heldButtonMask and buttonBit.inv()
        }
        val mask = effectiveButtonMask()
        if (atX == null && atY == null && relativeMouseSupported) {
            if (!session.sendRelativeMouse(0, 0, mask, 0, 0)) {
                session.sendMouse(cursorX, cursorY, mask)
            }
        } else {
            session.sendMouse(cursorX, cursorY, mask)
        }
    }

    fun clickButton(buttonBit: Int, atX: Int? = null, atY: Int? = null) {
        if (!inputAllowed) return
        setMouseButton(buttonBit, true, atX, atY)
        setMouseButton(buttonBit, false, atX, atY)
    }

    fun setDragLock(enabled: Boolean) {
        if (!inputAllowed && enabled) return
        if (dragLocked == enabled) return
        dragLocked = enabled
        onDragLockChanged(enabled)
        val session = sessionProvider() ?: return
        val mask = effectiveButtonMask()
        if (!trackpadUseAbsoluteCoordinates && relativeMouseSupported) {
            if (!session.sendRelativeMouse(0, 0, mask, 0, 0)) {
                session.sendMouse(cursorX, cursorY, mask)
            }
        } else {
            session.sendMouse(cursorX, cursorY, mask)
        }
    }

    fun toggleDragLock(): Boolean {
        val next = !dragLocked
        setDragLock(next)
        return dragLocked
    }

    fun sendScroll(deltaY: Int, deltaX: Int = 0) {
        if (!inputAllowed || (deltaY == 0 && deltaX == 0)) return
        val session = sessionProvider() ?: return
        val clampedY = deltaY.coerceIn(Short.MIN_VALUE.toInt(), Short.MAX_VALUE.toInt()).toShort()
        val clampedX = deltaX.coerceIn(Short.MIN_VALUE.toInt(), Short.MAX_VALUE.toInt()).toShort()
        val mask = effectiveButtonMask()
        val sentRelative = if (!trackpadUseAbsoluteCoordinates && relativeMouseSupported) {
            session.sendRelativeMouse(0, 0, mask, clampedY, clampedX)
        } else {
            false
        }
        if (!sentRelative) {
            session.sendWheel(cursorX, cursorY, mask, clampedY, clampedX)
        }
    }

    fun sendTouchContacts(contacts: List<RemoteTouchContact>) {
        if (!inputAllowed || contacts.isEmpty()) return
        val session = sessionProvider() ?: return
        val primary = contacts.firstOrNull { (it.flags and TOUCH_FLAG_PRIMARY) != 0 } ?: contacts.first()
        cursorX = primary.x.coerceIn(0, (desktopWidth - 1).coerceAtLeast(0))
        cursorY = primary.y.coerceIn(0, (desktopHeight - 1).coerceAtLeast(0))
        onCursorMoved(cursorX, cursorY)
        runCatching { session.sendTouchEvent(activeMonitor, contacts) }
    }

    /**
     * Transmits committed UTF-8 Unicode text (ASCII, European diacritics, Polish, Cyrillic,
     * Japanese/Chinese/Korean CJK, emoji) via `versyxdesk-mobile-core`'s Unicode keysym encoder.
     */
    fun typeUnicodeText(text: String) {
        if (!inputAllowed || text.isEmpty()) return
        sessionProvider()?.sendText(text)
    }

    fun sendKeyName(keyName: String, pressed: Boolean) {
        if (!inputAllowed || keyName.isBlank()) return
        runCatching { sessionProvider()?.sendKeyName(keyName, pressed) }
    }

    fun tapKeyName(keyName: String) {
        if (!inputAllowed || keyName.isBlank()) return
        sendKeyName(keyName, true)
        sendKeyName(keyName, false)
    }

    fun sendHotkey(keys: List<String>) {
        if (!inputAllowed || keys.isEmpty()) return
        runCatching { sessionProvider()?.sendHotkey(keys) }
    }

    fun releaseAllHeldMouseButtons() {
        val hadAny = heldButtonMask != 0 || dragLocked
        heldButtonMask = 0
        if (dragLocked) {
            dragLocked = false
            onDragLockChanged(false)
        }
        if (hadAny) {
            val session = sessionProvider() ?: return
            if (!trackpadUseAbsoluteCoordinates && relativeMouseSupported) {
                if (!session.sendRelativeMouse(0, 0, 0, 0, 0)) {
                    session.sendMouse(cursorX, cursorY, 0)
                }
            } else {
                session.sendMouse(cursorX, cursorY, 0)
            }
        }
    }

    private fun effectiveButtonMask(): Int =
        if (dragLocked) (heldButtonMask or BUTTON_LEFT) else heldButtonMask

    companion object {
        const val BUTTON_LEFT = 0x01
        const val BUTTON_MIDDLE = 0x02
        const val BUTTON_RIGHT = 0x04

        const val TOUCH_FLAG_PRIMARY = 0x01
        const val TOUCH_FLAG_CONFIDENCE = 0x02
        const val WHEEL_DELTA = 120
    }
}
