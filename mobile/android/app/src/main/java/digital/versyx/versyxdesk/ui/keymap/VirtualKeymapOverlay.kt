package digital.versyx.versyxdesk.ui.keymap

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import digital.versyx.versyxdesk.keymap.KeymapButtonShape
import digital.versyx.versyxdesk.keymap.KeymapControl
import digital.versyx.versyxdesk.keymap.KeymapControlKind
import digital.versyx.versyxdesk.keymap.KeymapProfile
import digital.versyx.versyxdesk.keymap.KeymapRuntimeController
import digital.versyx.versyxdesk.keymap.KeymapStickSide
import digital.versyx.versyxdesk.ui.theme.VersyxColors
import digital.versyx.versyxdesk.ui.theme.VersyxMonoStyles
import digital.versyx.versyxdesk.ui.theme.VersyxRadius
import java.util.Locale
import kotlin.math.PI
import kotlin.math.atan2
import kotlin.math.cos
import kotlin.math.hypot
import kotlin.math.min
import kotlin.math.roundToInt
import kotlin.math.sin

/**
 * Full-viewport Virtual Gaming Keymap Overlay rendering all 6 customizable control types
 * (`WasdPad`, `AnalogStick`, `DPad`, `KeyButton`, `RadialMenu`, `TouchLookPad`) in monochrome
 * translucent styling. Supports simultaneous multi-touch play mode and drag-to-position edit mode.
 */
@Composable
fun VirtualKeymapOverlay(
    profile: KeymapProfile,
    editMode: Boolean,
    selectedControlId: String?,
    inputAllowed: Boolean,
    runtimeController: KeymapRuntimeController,
    onSelectControl: (KeymapControl) -> Unit,
    onMoveControl: (controlId: String, newX: Float, newY: Float) -> Unit,
    modifier: Modifier = Modifier,
) {
    val density = LocalDensity.current
    BoxWithConstraints(
        modifier = modifier
            .fillMaxSize()
            .testTag("virtual_keymap_overlay"),
    ) {
        val vw = with(density) { maxWidth.toPx().coerceAtLeast(1f) }
        val vh = with(density) { maxHeight.toPx().coerceAtLeast(1f) }
        val shortAxis = min(vw, vh)

        // Render TouchLookPads underneath smaller buttons/pads so buttons remain tappable on top.
        val orderedControls = remember(profile.controls) {
            profile.controls.sortedBy { if (it.kind is KeymapControlKind.TouchLookPad) 0 else 1 }
        }

        orderedControls.forEach { control ->
            val isSelected = editMode && control.id == selectedControlId
            when (val kind = control.kind) {
                is KeymapControlKind.TouchLookPad -> {
                    val wPx = (vw * kind.width.coerceIn(0.15f, 0.9f)).coerceAtLeast(96f)
                    val hPx = (vh * kind.height.coerceIn(0.15f, 0.9f)).coerceAtLeast(96f)
                    val leftPx = (control.x * vw - wPx / 2f).roundToInt()
                    val topPx = (control.y * vh - hPx / 2f).roundToInt()

                    ControlContainer(
                        control = control,
                        editMode = editMode,
                        selected = isSelected,
                        leftPx = leftPx,
                        topPx = topPx,
                        widthPx = wPx,
                        heightPx = hPx,
                        viewportW = vw,
                        viewportH = vh,
                        onSelect = { onSelectControl(control) },
                        onMove = { nx, ny -> onMoveControl(control.id, nx, ny) },
                    ) {
                        TouchLookPadWidget(
                            pad = kind,
                            opacity = control.opacity,
                            editMode = editMode,
                            enabled = inputAllowed,
                            onDelta = { dx, dy -> runtimeController.onTouchLookDelta(kind, dx, dy) },
                        )
                    }
                }

                is KeymapControlKind.WasdPad -> {
                    val diaPx = (shortAxis * control.size.coerceIn(0.08f, 0.45f)).coerceAtLeast(92f)
                    val leftPx = (control.x * vw - diaPx / 2f).roundToInt()
                    val topPx = (control.y * vh - diaPx / 2f).roundToInt()

                    ControlContainer(
                        control = control,
                        editMode = editMode,
                        selected = isSelected,
                        leftPx = leftPx,
                        topPx = topPx,
                        widthPx = diaPx,
                        heightPx = diaPx,
                        viewportW = vw,
                        viewportH = vh,
                        onSelect = { onSelectControl(control) },
                        onMove = { nx, ny -> onMoveControl(control.id, nx, ny) },
                    ) {
                        StickOrWasdPadWidget(
                            label = "${kind.upKey.uppercase()}${kind.leftKey.uppercase()}${kind.downKey.uppercase()}${kind.rightKey.uppercase()}",
                            opacity = control.opacity,
                            editMode = editMode,
                            enabled = inputAllowed,
                            onVector = { nx, ny, active ->
                                runtimeController.onWasdVector(control.id, kind, nx, ny, active)
                            },
                        )
                    }
                }

                is KeymapControlKind.AnalogStick -> {
                    val diaPx = (shortAxis * control.size.coerceIn(0.08f, 0.45f)).coerceAtLeast(92f)
                    val leftPx = (control.x * vw - diaPx / 2f).roundToInt()
                    val topPx = (control.y * vh - diaPx / 2f).roundToInt()

                    ControlContainer(
                        control = control,
                        editMode = editMode,
                        selected = isSelected,
                        leftPx = leftPx,
                        topPx = topPx,
                        widthPx = diaPx,
                        heightPx = diaPx,
                        viewportW = vw,
                        viewportH = vh,
                        onSelect = { onSelectControl(control) },
                        onMove = { nx, ny -> onMoveControl(control.id, nx, ny) },
                    ) {
                        StickOrWasdPadWidget(
                            label = if (kind.side == KeymapStickSide.LEFT) "LS" else "RS",
                            opacity = control.opacity,
                            editMode = editMode,
                            enabled = inputAllowed,
                            onVector = { nx, ny, active ->
                                runtimeController.onAnalogStickVector(control.id, kind, nx, ny, active)
                            },
                        )
                    }
                }

                is KeymapControlKind.DPad -> {
                    val diaPx = (shortAxis * control.size.coerceIn(0.08f, 0.45f)).coerceAtLeast(92f)
                    val leftPx = (control.x * vw - diaPx / 2f).roundToInt()
                    val topPx = (control.y * vh - diaPx / 2f).roundToInt()

                    ControlContainer(
                        control = control,
                        editMode = editMode,
                        selected = isSelected,
                        leftPx = leftPx,
                        topPx = topPx,
                        widthPx = diaPx,
                        heightPx = diaPx,
                        viewportW = vw,
                        viewportH = vh,
                        onSelect = { onSelectControl(control) },
                        onMove = { nx, ny -> onMoveControl(control.id, nx, ny) },
                    ) {
                        DPadWidget(
                            controlId = control.id,
                            dpad = kind,
                            opacity = control.opacity,
                            editMode = editMode,
                            enabled = inputAllowed,
                            runtimeController = runtimeController,
                        )
                    }
                }

                is KeymapControlKind.KeyButton -> {
                    val basePx = (shortAxis * control.size.coerceIn(0.05f, 0.35f)).coerceAtLeast(48f)
                    val wPx = if (kind.shape == KeymapButtonShape.PILL) basePx * 1.6f else basePx
                    val hPx = if (kind.shape == KeymapButtonShape.PILL) basePx * 0.78f else basePx
                    val leftPx = (control.x * vw - wPx / 2f).roundToInt()
                    val topPx = (control.y * vh - hPx / 2f).roundToInt()

                    ControlContainer(
                        control = control,
                        editMode = editMode,
                        selected = isSelected,
                        leftPx = leftPx,
                        topPx = topPx,
                        widthPx = wPx,
                        heightPx = hPx,
                        viewportW = vw,
                        viewportH = vh,
                        onSelect = { onSelectControl(control) },
                        onMove = { nx, ny -> onMoveControl(control.id, nx, ny) },
                    ) {
                        KeyButtonWidget(
                            controlId = control.id,
                            button = kind,
                            opacity = control.opacity,
                            editMode = editMode,
                            enabled = inputAllowed,
                            runtimeController = runtimeController,
                        )
                    }
                }

                is KeymapControlKind.RadialMenu -> {
                    val diaPx = (shortAxis * control.size.coerceIn(0.06f, 0.35f)).coerceAtLeast(56f)
                    val leftPx = (control.x * vw - diaPx / 2f).roundToInt()
                    val topPx = (control.y * vh - diaPx / 2f).roundToInt()

                    ControlContainer(
                        control = control,
                        editMode = editMode,
                        selected = isSelected,
                        leftPx = leftPx,
                        topPx = topPx,
                        widthPx = diaPx,
                        heightPx = diaPx,
                        viewportW = vw,
                        viewportH = vh,
                        onSelect = { onSelectControl(control) },
                        onMove = { nx, ny -> onMoveControl(control.id, nx, ny) },
                    ) {
                        RadialMenuWidget(
                            radial = kind,
                            opacity = control.opacity,
                            editMode = editMode,
                            enabled = inputAllowed,
                            onSelectSlice = { idx ->
                                kind.slices.getOrNull(idx)?.let { slice ->
                                    runtimeController.fireOneShotAction(slice.action)
                                }
                            },
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun ControlContainer(
    control: KeymapControl,
    editMode: Boolean,
    selected: Boolean,
    leftPx: Int,
    topPx: Int,
    widthPx: Float,
    heightPx: Float,
    viewportW: Float,
    viewportH: Float,
    onSelect: () -> Unit,
    onMove: (Float, Float) -> Unit,
    content: @Composable () -> Unit,
) {
    val density = LocalDensity.current
    var dragAccumX by remember(control.id, control.x) { mutableFloatStateOf(control.x * viewportW) }
    var dragAccumY by remember(control.id, control.y) { mutableFloatStateOf(control.y * viewportH) }

    val editModifier = if (editMode) {
        Modifier
            .clickable(onClick = onSelect)
            .pointerInput(control.id, viewportW, viewportH) {
                detectDragGestures(
                    onDragStart = { onSelect() },
                    onDrag = { change, dragAmount ->
                        change.consume()
                        dragAccumX = (dragAccumX + dragAmount.x).coerceIn(16f, viewportW - 16f)
                        dragAccumY = (dragAccumY + dragAmount.y).coerceIn(16f, viewportH - 16f)
                        onMove((dragAccumX / viewportW).coerceIn(0f, 1f), (dragAccumY / viewportH).coerceIn(0f, 1f))
                    },
                )
            }
    } else {
        Modifier
    }

    Box(
        modifier = Modifier
            .offset { IntOffset(leftPx, topPx) }
            .size(
                width = with(density) { widthPx.toDp() },
                height = with(density) { heightPx.toDp() },
            )
            .then(editModifier)
            .then(
                if (selected) {
                    Modifier.background(
                        VersyxColors.AccentLive.copy(alpha = 0.14f),
                        RoundedCornerShape(VersyxRadius.Control),
                    )
                } else {
                    Modifier
                },
            )
            .testTag("keymap_ctrl_${control.id}"),
        contentAlignment = Alignment.Center,
    ) {
        content()
    }
}

@Composable
private fun TouchLookPadWidget(
    pad: KeymapControlKind.TouchLookPad,
    opacity: Float,
    editMode: Boolean,
    enabled: Boolean,
    onDelta: (Float, Float) -> Unit,
) {
    Surface(
        shape = RoundedCornerShape(VersyxRadius.Card),
        color = if (editMode) VersyxColors.Elevated.copy(alpha = 0.35f) else Color.Transparent,
        border = if (editMode) BorderStroke(1.dp, VersyxColors.HairlineStrong) else null,
        modifier = Modifier
            .fillMaxSize()
            .then(
                if (!editMode && enabled) {
                    Modifier.pointerInput(pad) {
                        awaitEachGesture {
                            val down = awaitFirstDown(requireUnconsumed = false)
                            var prev = down.position
                            while (true) {
                                val event = awaitPointerEvent()
                                val ch = event.changes.firstOrNull { it.id == down.id } ?: break
                                if (!ch.pressed) {
                                    ch.consume()
                                    break
                                }
                                val d = ch.position - prev
                                prev = ch.position
                                if (d.x != 0f || d.y != 0f) {
                                    onDelta(d.x, d.y)
                                }
                                ch.consume()
                            }
                        }
                    }
                } else {
                    Modifier
                },
            ),
    ) {
        if (editMode) {
            Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                Text(
                    text = "LOOK (${String.format(Locale.US, "%.1f", pad.sensitivity)}x)",
                    style = VersyxMonoStyles.MicroBadge,
                    color = VersyxColors.TextSecondary.copy(alpha = opacity.coerceIn(0.4f, 1f)),
                )
            }
        }
    }
}

@Composable
private fun StickOrWasdPadWidget(
    label: String,
    opacity: Float,
    editMode: Boolean,
    enabled: Boolean,
    onVector: (nx: Float, ny: Float, active: Boolean) -> Unit,
) {
    var knobNx by remember { mutableFloatStateOf(0f) }
    var knobNy by remember { mutableFloatStateOf(0f) }
    var active by remember { mutableStateOf(false) }

    Box(
        modifier = Modifier
            .fillMaxSize()
            .then(
                if (!editMode && enabled) {
                    Modifier.pointerInput(label) {
                        awaitEachGesture {
                            val down = awaitFirstDown(requireUnconsumed = false)
                            val cx = size.width / 2f
                            val cy = size.height / 2f
                            val radius = (min(size.width, size.height) / 2f).coerceAtLeast(1f)
                            fun update(pos: Offset) {
                                val dx = pos.x - cx
                                val dy = pos.y - cy
                                val dist = hypot(dx.toDouble(), dy.toDouble()).toFloat()
                                val scale = if (dist > radius) radius / dist else 1f
                                knobNx = ((dx * scale) / radius).coerceIn(-1f, 1f)
                                knobNy = ((dy * scale) / radius).coerceIn(-1f, 1f)
                                active = true
                                onVector(knobNx, knobNy, true)
                            }
                            update(down.position)
                            down.consume()
                            while (true) {
                                val ev = awaitPointerEvent()
                                val ch = ev.changes.firstOrNull { it.id == down.id } ?: break
                                if (!ch.pressed) {
                                    ch.consume()
                                    break
                                }
                                update(ch.position)
                                ch.consume()
                            }
                            knobNx = 0f
                            knobNy = 0f
                            active = false
                            onVector(0f, 0f, false)
                        }
                    }
                } else {
                    Modifier
                },
            ),
        contentAlignment = Alignment.Center,
    ) {
        val alpha = opacity.coerceIn(0.15f, 1f)
        Canvas(modifier = Modifier.fillMaxSize()) {
            val r = min(size.width, size.height) / 2f
            val center = Offset(size.width / 2f, size.height / 2f)
            drawCircle(
                color = VersyxColors.Card.copy(alpha = alpha * 0.72f),
                radius = r,
                center = center,
            )
            drawCircle(
                color = if (active) VersyxColors.AccentLive else VersyxColors.HairlineStrong.copy(alpha = alpha),
                radius = r - 1.5f,
                center = center,
                style = Stroke(width = 2.5f),
            )
            val knobCenter = Offset(
                x = center.x + knobNx * r * 0.55f,
                y = center.y + knobNy * r * 0.55f,
            )
            drawCircle(
                color = if (active) VersyxColors.TextPrimary.copy(alpha = 0.85f) else VersyxColors.TextSecondary.copy(alpha = alpha * 0.65f),
                radius = r * 0.34f,
                center = knobCenter,
            )
        }
        Text(
            text = label,
            style = VersyxMonoStyles.MicroBadge,
            color = VersyxColors.Stage.copy(alpha = 0.9f),
        )
    }
}

@Composable
private fun DPadWidget(
    controlId: String,
    dpad: KeymapControlKind.DPad,
    opacity: Float,
    editMode: Boolean,
    enabled: Boolean,
    runtimeController: KeymapRuntimeController,
) {
    var activeDir by remember { mutableIntStateOf(-1) }
    val alpha = opacity.coerceIn(0.15f, 1f)
    val actions = remember(dpad) { listOf(dpad.up, dpad.right, dpad.down, dpad.left) }

    Box(
        modifier = Modifier
            .fillMaxSize()
            .then(
                if (!editMode && enabled) {
                    Modifier.pointerInput(controlId, dpad) {
                        awaitEachGesture {
                            val down = awaitFirstDown(requireUnconsumed = false)
                            val cx = size.width / 2f
                            val cy = size.height / 2f
                            fun dirOf(pos: Offset): Int {
                                val dx = pos.x - cx
                                val dy = pos.y - cy
                                return if (kotlin.math.abs(dx) > kotlin.math.abs(dy)) {
                                    if (dx >= 0f) 1 else 3
                                } else {
                                    if (dy <= 0f) 0 else 2
                                }
                            }
                            fun applyDir(next: Int) {
                                if (next == activeDir) return
                                if (activeDir in 0..3) {
                                    runtimeController.onActionInput("$controlId:$activeDir", actions[activeDir], false)
                                }
                                activeDir = next
                                if (next in 0..3) {
                                    runtimeController.onActionInput("$controlId:$next", actions[next], true)
                                }
                            }
                            applyDir(dirOf(down.position))
                            down.consume()
                            while (true) {
                                val ev = awaitPointerEvent()
                                val ch = ev.changes.firstOrNull { it.id == down.id } ?: break
                                if (!ch.pressed) {
                                    ch.consume()
                                    break
                                }
                                applyDir(dirOf(ch.position))
                                ch.consume()
                            }
                            applyDir(-1)
                        }
                    }
                } else {
                    Modifier
                },
            ),
        contentAlignment = Alignment.Center,
    ) {
        Canvas(modifier = Modifier.fillMaxSize()) {
            val r = min(size.width, size.height) / 2f
            val center = Offset(size.width / 2f, size.height / 2f)
            drawCircle(color = VersyxColors.Card.copy(alpha = alpha * 0.7f), radius = r, center = center)
            drawCircle(
                color = if (activeDir >= 0) VersyxColors.AccentLive else VersyxColors.HairlineStrong.copy(alpha = alpha),
                radius = r - 1.5f,
                center = center,
                style = Stroke(width = 2f),
            )
            // Crosshair dividers
            drawLine(VersyxColors.Hairline.copy(alpha = alpha), Offset(center.x, 4f), Offset(center.x, size.height - 4f), strokeWidth = 1.5f)
            drawLine(VersyxColors.Hairline.copy(alpha = alpha), Offset(4f, center.y), Offset(size.width - 4f, center.y), strokeWidth = 1.5f)
        }
        Text("D-PAD", style = VersyxMonoStyles.MicroBadge, color = VersyxColors.TextPrimary.copy(alpha = alpha))
    }
}

@Composable
private fun KeyButtonWidget(
    controlId: String,
    button: KeymapControlKind.KeyButton,
    opacity: Float,
    editMode: Boolean,
    enabled: Boolean,
    runtimeController: KeymapRuntimeController,
) {
    var pressed by remember { mutableStateOf(false) }
    val toggled = runtimeController.isControlToggled(controlId)
    val highlighted = pressed || toggled
    val alpha = opacity.coerceIn(0.15f, 1f)
    val shape = if (button.shape == KeymapButtonShape.CIRCLE) CircleShape else RoundedCornerShape(VersyxRadius.Overlay)

    Surface(
        shape = shape,
        color = if (highlighted) {
            VersyxColors.Active.copy(alpha = (alpha + 0.25f).coerceAtMost(1f))
        } else {
            VersyxColors.Card.copy(alpha = alpha * 0.8f)
        },
        border = BorderStroke(
            width = 1.5.dp,
            color = if (highlighted) VersyxColors.AccentLive else VersyxColors.HairlineStrong.copy(alpha = alpha),
        ),
        modifier = Modifier
            .fillMaxSize()
            .then(
                if (!editMode && enabled) {
                    Modifier.pointerInput(controlId, button) {
                        awaitEachGesture {
                            val down = awaitFirstDown(requireUnconsumed = false)
                            pressed = true
                            runtimeController.onActionInput(controlId, button.action, true, button.toggleHold)
                            down.consume()
                            while (true) {
                                val ev = awaitPointerEvent()
                                val ch = ev.changes.firstOrNull { it.id == down.id } ?: break
                                if (!ch.pressed) {
                                    ch.consume()
                                    break
                                }
                                ch.consume()
                            }
                            pressed = false
                            if (!button.toggleHold) {
                                runtimeController.onActionInput(controlId, button.action, false, false)
                            }
                        }
                    }
                } else {
                    Modifier
                },
            ),
    ) {
        Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            Text(
                text = button.label,
                style = MaterialTheme.typography.labelMedium,
                color = if (highlighted) VersyxColors.TextPrimary else VersyxColors.TextSecondary.copy(alpha = alpha),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
private fun RadialMenuWidget(
    radial: KeymapControlKind.RadialMenu,
    opacity: Float,
    editMode: Boolean,
    enabled: Boolean,
    onSelectSlice: (Int) -> Unit,
) {
    var open by remember { mutableStateOf(false) }
    var highlightedSlice by remember { mutableIntStateOf(-1) }
    val alpha = opacity.coerceIn(0.15f, 1f)
    val sliceCount = radial.slices.size.coerceIn(4, 8)

    Box(
        modifier = Modifier
            .fillMaxSize()
            .then(
                if (!editMode && enabled) {
                    Modifier.pointerInput(radial) {
                        awaitEachGesture {
                            val down = awaitFirstDown(requireUnconsumed = false)
                            open = true
                            highlightedSlice = -1
                            val origin = down.position
                            down.consume()
                            while (true) {
                                val ev = awaitPointerEvent()
                                val ch = ev.changes.firstOrNull { it.id == down.id } ?: break
                                val dx = ch.position.x - origin.x
                                val dy = ch.position.y - origin.y
                                val dist = hypot(dx.toDouble(), dy.toDouble())
                                highlightedSlice = if (dist >= 24.0) {
                                    var angle = atan2(dy.toDouble(), dx.toDouble()) + PI / 2.0
                                    if (angle < 0.0) angle += 2.0 * PI
                                    ((angle / (2.0 * PI)) * sliceCount).toInt().coerceIn(0, sliceCount - 1)
                                } else {
                                    -1
                                }
                                if (!ch.pressed) {
                                    ch.consume()
                                    break
                                }
                                ch.consume()
                            }
                            val chosen = highlightedSlice
                            open = false
                            highlightedSlice = -1
                            if (chosen in radial.slices.indices) {
                                onSelectSlice(chosen)
                            }
                        }
                    }
                } else {
                    Modifier
                },
            ),
        contentAlignment = Alignment.Center,
    ) {
        Surface(
            shape = CircleShape,
            color = if (open) VersyxColors.Active else VersyxColors.Card.copy(alpha = alpha * 0.8f),
            border = BorderStroke(1.5.dp, if (open) VersyxColors.AccentLive else VersyxColors.HairlineStrong.copy(alpha = alpha)),
            modifier = Modifier.fillMaxSize(),
        ) {
            Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                val activeLabel = radial.slices.getOrNull(highlightedSlice)?.label ?: radial.label
                Text(
                    text = activeLabel,
                    style = VersyxMonoStyles.MicroBadge,
                    color = VersyxColors.TextPrimary.copy(alpha = if (open) 1f else alpha),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        if (open) {
            Canvas(modifier = Modifier.size(164.dp)) {
                val cx = size.width / 2f
                val cy = size.height / 2f
                val r = size.width / 2f - 6f
                drawCircle(color = VersyxColors.FloatingSurface, radius = r, center = Offset(cx, cy))
                drawCircle(color = VersyxColors.HairlineStrong, radius = r, center = Offset(cx, cy), style = Stroke(width = 2f))
                for (i in 0 until sliceCount) {
                    val angle = (i.toDouble() / sliceCount) * 2.0 * PI - PI / 2.0
                    val end = Offset(cx + (cos(angle) * r).toFloat(), cy + (sin(angle) * r).toFloat())
                    drawLine(VersyxColors.Hairline, Offset(cx, cy), end, strokeWidth = 1.5f)
                }
            }
        }
    }
}
