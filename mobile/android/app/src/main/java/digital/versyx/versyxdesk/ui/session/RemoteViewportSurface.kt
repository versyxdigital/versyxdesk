package digital.versyx.versyxdesk.ui.session

import android.view.Gravity
import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.View
import android.widget.FrameLayout
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.pointerInteropFilter
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.viewinterop.AndroidView
import digital.versyx.versyxdesk.core.MobileCoreBridge
import digital.versyx.versyxdesk.core.MobileInputMode
import digital.versyx.versyxdesk.input.DirectTouchHandler
import digital.versyx.versyxdesk.input.RemoteInputController
import digital.versyx.versyxdesk.input.TouchPointerSample
import digital.versyx.versyxdesk.input.TrackpadGestureEngine
import digital.versyx.versyxdesk.input.peripherals.HardwarePointerCaptureHost
import digital.versyx.versyxdesk.input.peripherals.StylusInputHandler
import digital.versyx.versyxdesk.ui.theme.VersyxColors
import kotlin.math.roundToInt

/**
 * Layered remote desktop viewport combining:
 * 1. Focusable container hosting the zero-copy hardware `SurfaceView` (`MediaCodec` H.264/HEVC)
 *    with synchronous surface detachment in `surfaceDestroyed` and API 26+ `HardwarePointerCaptureHost`
 *    (`View.requestPointerCapture()` works across both HW video and Tile/RDP/VNC sessions).
 * 2. Transparent hardware-accelerated Compose `Canvas` compositing RGBA Tile/RDP/VNC bitmaps,
 *    lossless LZ4 dirty-tile text-refinement overlays (`MobileTileOverlay`), and the `0x1C` remote
 *    cursor bitmap at exact pixel parity with [ViewportLayoutRect].
 * 3. Unified stylus (`0x37 PT_PEN` via [StylusInputHandler]) and multi-pointer touch gesture
 *    dispatcher switching cleanly between Trackpad and Direct Touch (`0x3F` up to 10 contacts).
 */
@OptIn(ExperimentalComposeUiApi::class)
@Composable
fun RemoteViewportSurface(
    state: SessionUiState,
    coreBridge: MobileCoreBridge,
    inputController: RemoteInputController,
    onSurfaceAvailable: (Surface?) -> Unit,
    onSurfaceDestroyedSync: () -> Unit,
    onViewportSizeChanged: (Float, Float) -> Unit,
    onPinchZoomPan: (scaleFactor: Float, focusX: Float, focusY: Float, panDx: Float, panDy: Float) -> Unit,
    pointerCaptureHost: HardwarePointerCaptureHost? = null,
    stylusHandler: StylusInputHandler? = null,
    modifier: Modifier = Modifier,
) {
    val density = LocalDensity.current
    val currentLayout by rememberUpdatedState(state.layout)
    val currentInputMode by rememberUpdatedState(state.inputMode)
    val currentOnPinch by rememberUpdatedState(onPinchZoomPan)
    val currentOnSurfaceAvailable by rememberUpdatedState(onSurfaceAvailable)
    val currentOnSurfaceDestroyedSync by rememberUpdatedState(onSurfaceDestroyedSync)
    val currentStylusHandler by rememberUpdatedState(stylusHandler)

    val trackpadEngine = remember(inputController) {
        TrackpadGestureEngine(
            inputController = inputController,
            onPinchZoomPan = { scale, fx, fy, dx, dy -> currentOnPinch(scale, fx, fy, dx, dy) },
        )
    }
    val directTouchHandler = remember(coreBridge, inputController) {
        DirectTouchHandler(
            coreBridge = coreBridge,
            inputController = inputController,
            onPinchZoomPan = { scale, fx, fy, dx, dy -> currentOnPinch(scale, fx, fy, dx, dy) },
        )
    }

    // Cancel any in-flight tracked touches cleanly when switching between Trackpad and Direct Touch.
    LaunchedEffect(state.inputMode) {
        trackpadEngine.onCancel()
        directTouchHandler.cancelAll()
    }

    DisposableEffect(pointerCaptureHost) {
        onDispose { pointerCaptureHost?.detach() }
    }

    Box(
        modifier = modifier
            .fillMaxSize()
            .background(VersyxColors.Stage)
            .clipToBounds()
            .onSizeChanged { sz ->
                if (sz.width > 0 && sz.height > 0) {
                    onViewportSizeChanged(sz.width.toFloat(), sz.height.toFloat())
                }
            },
    ) {
        val layout = state.layout

        // Layer 1: Focusable pointer-capture host wrapping the zero-copy MediaCodec hardware SurfaceView.
        val videoModifier = if (layout != null && layout.renderedW > 1f && layout.renderedH > 1f) {
            with(density) {
                Modifier
                    .offset { IntOffset(layout.offsetX.roundToInt(), layout.offsetY.roundToInt()) }
                    .size(width = layout.renderedW.toDp(), height = layout.renderedH.toDp())
            }
        } else {
            Modifier.fillMaxSize()
        }

        AndroidView(
            modifier = videoModifier,
            factory = { ctx ->
                val container = FrameLayout(ctx).apply {
                    isFocusable = true
                    isFocusableInTouchMode = true
                }
                val surfaceView = SurfaceView(ctx).apply {
                    setZOrderMediaOverlay(false)
                    holder.addCallback(
                        object : SurfaceHolder.Callback {
                            override fun surfaceCreated(holder: SurfaceHolder) {
                                currentOnSurfaceAvailable(holder.surface)
                            }

                            override fun surfaceChanged(
                                holder: SurfaceHolder,
                                format: Int,
                                width: Int,
                                height: Int,
                            ) {
                                currentOnSurfaceAvailable(holder.surface)
                            }

                            override fun surfaceDestroyed(holder: SurfaceHolder) {
                                currentOnSurfaceDestroyedSync()
                            }
                        },
                    )
                }
                container.addView(
                    surfaceView,
                    FrameLayout.LayoutParams(
                        FrameLayout.LayoutParams.MATCH_PARENT,
                        FrameLayout.LayoutParams.MATCH_PARENT,
                        Gravity.CENTER,
                    ),
                )
                container.setOnHoverListener { _, motionEvent ->
                    val lay = currentLayout ?: return@setOnHoverListener false
                    val handler = currentStylusHandler ?: return@setOnHoverListener false
                    if (handler.isStylusEvent(motionEvent, 0)) {
                        handler.handleMotionEvent(motionEvent, lay)
                    } else {
                        false
                    }
                }
                pointerCaptureHost?.attachToView(container)
                container
            },
            update = { container ->
                val sv = container.getChildAt(0) as? SurfaceView
                sv?.visibility = if (state.isHardwareVideoActive) View.VISIBLE else View.GONE
            },
        )

        // Layer 2: Transparent Compose Canvas for RGBA framebuffers, LZ4 lossless text overlays & 0x1C cursor.
        val overlayImageBitmap = remember(state.overlayBitmap, state.overlayGeneration) {
            state.overlayBitmap?.asImageBitmap()
        }
        val cursorImageBitmap = remember(state.cursorState?.shapeId, state.cursorState?.bitmap) {
            state.cursorState?.bitmap?.asImageBitmap()
        }

        Canvas(
            modifier = Modifier
                .fillMaxSize()
                .pointerInteropFilter { motionEvent ->
                    val lay = currentLayout ?: return@pointerInteropFilter false
                    val handler = currentStylusHandler ?: return@pointerInteropFilter false
                    if (handler.isStylusEvent(motionEvent, 0)) {
                        handler.handleMotionEvent(motionEvent, lay)
                    } else {
                        false
                    }
                }
                .pointerInput(trackpadEngine, directTouchHandler) {
                    awaitPointerEventScope {
                        while (true) {
                            val event = awaitPointerEvent()
                            val activeLayout = currentLayout
                            val mode = currentInputMode

                            when (mode) {
                                MobileInputMode.TRACKPAD -> {
                                    when (event.type) {
                                        PointerEventType.Press -> {
                                            event.changes.forEach { change ->
                                                if (!change.previousPressed && change.pressed) {
                                                    trackpadEngine.onPointerDown(
                                                        change.id.value,
                                                        change.position.x,
                                                        change.position.y,
                                                    )
                                                }
                                                change.consume()
                                            }
                                        }
                                        PointerEventType.Move -> {
                                            event.changes.forEach { change ->
                                                if (change.pressed) {
                                                    trackpadEngine.onPointerMove(
                                                        change.id.value,
                                                        change.position.x,
                                                        change.position.y,
                                                    )
                                                }
                                                change.consume()
                                            }
                                        }
                                        PointerEventType.Release -> {
                                            event.changes.forEach { change ->
                                                if (change.previousPressed && !change.pressed) {
                                                    trackpadEngine.onPointerUp(change.id.value)
                                                }
                                                change.consume()
                                            }
                                        }
                                        else -> {
                                            if (event.changes.all { !it.pressed }) {
                                                trackpadEngine.onCancel()
                                            }
                                        }
                                    }
                                }

                                MobileInputMode.DIRECT_TOUCH -> {
                                    if (activeLayout != null) {
                                        val pressedSamples = event.changes
                                            .filter { it.pressed }
                                            .map { ch ->
                                                TouchPointerSample(
                                                    pointerId = ch.id.value,
                                                    viewX = ch.position.x,
                                                    viewY = ch.position.y,
                                                    pressure = ch.pressure,
                                                )
                                            }
                                        when (event.type) {
                                            PointerEventType.Press -> {
                                                event.changes.forEach { ch ->
                                                    if (!ch.previousPressed && ch.pressed) {
                                                        directTouchHandler.onPointerDown(
                                                            sample = TouchPointerSample(
                                                                pointerId = ch.id.value,
                                                                viewX = ch.position.x,
                                                                viewY = ch.position.y,
                                                                pressure = ch.pressure,
                                                            ),
                                                            allActive = pressedSamples,
                                                            layout = activeLayout,
                                                        )
                                                    }
                                                    ch.consume()
                                                }
                                            }
                                            PointerEventType.Move -> {
                                                directTouchHandler.onPointerMove(pressedSamples, activeLayout)
                                                event.changes.forEach { it.consume() }
                                            }
                                            PointerEventType.Release -> {
                                                event.changes.forEach { ch ->
                                                    if (ch.previousPressed && !ch.pressed) {
                                                        directTouchHandler.onPointerUp(
                                                            sample = TouchPointerSample(
                                                                pointerId = ch.id.value,
                                                                viewX = ch.position.x,
                                                                viewY = ch.position.y,
                                                                pressure = ch.pressure,
                                                            ),
                                                            remaining = pressedSamples,
                                                            layout = activeLayout,
                                                        )
                                                    }
                                                    ch.consume()
                                                }
                                            }
                                            else -> {
                                                if (pressedSamples.isEmpty()) {
                                                    directTouchHandler.cancelAll()
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                },
        ) {
            if (layout != null && layout.renderedW > 0f && layout.renderedH > 0f) {
                val dstOffset = IntOffset(layout.offsetX.roundToInt(), layout.offsetY.roundToInt())
                val dstSize = IntSize(
                    layout.renderedW.roundToInt().coerceAtLeast(1),
                    layout.renderedH.roundToInt().coerceAtLeast(1),
                )

                if (overlayImageBitmap != null) {
                    drawImage(
                        image = overlayImageBitmap,
                        dstOffset = dstOffset,
                        dstSize = dstSize,
                        filterQuality = FilterQuality.Medium,
                    )
                }

                // Render 0x1C remote cursor shape or clean monochrome pointer indicator in Trackpad mode.
                val cursor = state.cursorState
                val showCursor = (cursor == null || cursor.visible) &&
                    state.inputMode == MobileInputMode.TRACKPAD
                if (showCursor) {
                    val scale = layout.effectiveScale.coerceAtLeast(0.1f)
                    val cx = layout.offsetX + state.cursorX * scale
                    val cy = layout.offsetY + state.cursorY * scale

                    if (cursor != null && cursorImageBitmap != null && cursor.width > 0 && cursor.height > 0) {
                        val cw = (cursor.width * scale).roundToInt().coerceAtLeast(12)
                        val ch = (cursor.height * scale).roundToInt().coerceAtLeast(12)
                        val hx = (cursor.hotspotX * scale).roundToInt()
                        val hy = (cursor.hotspotY * scale).roundToInt()
                        drawImage(
                            image = cursorImageBitmap,
                            dstOffset = IntOffset(cx.roundToInt() - hx, cy.roundToInt() - hy),
                            dstSize = IntSize(cw, ch),
                            filterQuality = FilterQuality.Low,
                        )
                    } else {
                        val path = Path().apply {
                            moveTo(cx, cy)
                            lineTo(cx, cy + 20f)
                            lineTo(cx + 6f, cy + 15f)
                            lineTo(cx + 13f, cy + 15f)
                            close()
                        }
                        drawPath(path = path, color = Color(0xFF060606), style = Stroke(width = 3f))
                        drawPath(path = path, color = VersyxColors.TextPrimary)
                    }
                }
            }
        }
    }
}
