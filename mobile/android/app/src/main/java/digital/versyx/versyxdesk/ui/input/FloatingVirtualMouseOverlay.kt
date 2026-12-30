package digital.versyx.versyxdesk.ui.input

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import digital.versyx.versyxdesk.input.RemoteInputController
import digital.versyx.versyxdesk.ui.theme.VersyxColors
import digital.versyx.versyxdesk.ui.theme.VersyxMonoStyles
import digital.versyx.versyxdesk.ui.theme.VersyxRadius
import kotlin.math.roundToInt

/**
 * Repositionable translucent Floating Virtual Mouse Overlay:
 * - Draggable LMB / MMB-or-DragLock / RMB button pod (press-and-hold supports two-handed drag;
 *   long-pressing MMB toggles persistent emerald LMB Drag-Lock).
 * - Right-edge translucent vertical scroll strip emitting continuous `WHEEL_DELTA` wheel ticks.
 */
@Composable
fun FloatingVirtualMouseOverlay(
    dragLocked: Boolean,
    containerWidthPx: Float,
    containerHeightPx: Float,
    onButtonStateChanged: (buttonBit: Int, pressed: Boolean) -> Unit,
    onToggleDragLock: () -> Unit,
    onVerticalScroll: (deltaY: Int) -> Unit,
    initialXFraction: Float = 0.06f,
    initialYFraction: Float = 0.68f,
    onPositionChanged: (xFraction: Float, yFraction: Float) -> Unit = { _, _ -> },
    modifier: Modifier = Modifier,
) {
    var podXFraction by remember(initialXFraction) { mutableFloatStateOf(initialXFraction) }
    var podYFraction by remember(initialYFraction) { mutableFloatStateOf(initialYFraction) }
    var scrollAccum by remember { mutableFloatStateOf(0f) }

    val safeW = containerWidthPx.coerceAtLeast(360f)
    val safeH = containerHeightPx.coerceAtLeast(480f)
    val maxX = (safeW - 220f).roundToInt().coerceAtLeast(8)
    val maxY = (safeH - 180f).roundToInt().coerceAtLeast(72)
    val clampedX = (podXFraction * safeW).roundToInt().coerceIn(8, maxX)
    val clampedY = (podYFraction * safeH).roundToInt().coerceIn(72, maxY)

    Box(modifier = modifier.fillMaxSize()) {
        // Draggable LMB / MMB-Drag / RMB Pod
        Surface(
            shape = RoundedCornerShape(VersyxRadius.Overlay),
            color = VersyxColors.FloatingSurface,
            border = BorderStroke(1.dp, VersyxColors.HairlineStrong),
            modifier = Modifier
                .offset { IntOffset(clampedX, clampedY) }
                .testTag("floating_mouse_pod"),
        ) {
            Column(
                modifier = Modifier.padding(6.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                // Drag handle grip
                Box(
                    modifier = Modifier
                        .width(64.dp)
                        .height(14.dp)
                        .pointerInput(safeW, safeH) {
                            detectDragGestures(
                                onDragEnd = { onPositionChanged(podXFraction, podYFraction) },
                                onDrag = { change, drag ->
                                    change.consume()
                                    val nextX = (podXFraction * safeW + drag.x) / safeW
                                    val nextY = (podYFraction * safeH + drag.y) / safeH
                                    podXFraction = nextX.coerceIn(0.02f, 0.85f)
                                    podYFraction = nextY.coerceIn(0.10f, 0.84f)
                                },
                            )
                        },
                    contentAlignment = Alignment.Center,
                ) {
                    Box(
                        modifier = Modifier
                            .width(34.dp)
                            .height(3.dp)
                            .background(VersyxColors.HairlineStrong, RoundedCornerShape(2.dp)),
                    )
                }

                Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    VirtualMouseButton(
                        label = "LMB",
                        highlighted = dragLocked,
                        testTag = "v_mouse_lmb",
                        onPress = { onButtonStateChanged(RemoteInputController.BUTTON_LEFT, true) },
                        onRelease = { onButtonStateChanged(RemoteInputController.BUTTON_LEFT, false) },
                    )
                    VirtualMouseButton(
                        label = if (dragLocked) "DRAG" else "MMB",
                        highlighted = dragLocked,
                        testTag = "v_mouse_mmb",
                        onPress = { onButtonStateChanged(RemoteInputController.BUTTON_MIDDLE, true) },
                        onRelease = { onButtonStateChanged(RemoteInputController.BUTTON_MIDDLE, false) },
                        onLongPress = onToggleDragLock,
                    )
                    VirtualMouseButton(
                        label = "RMB",
                        highlighted = false,
                        testTag = "v_mouse_rmb",
                        onPress = { onButtonStateChanged(RemoteInputController.BUTTON_RIGHT, true) },
                        onRelease = { onButtonStateChanged(RemoteInputController.BUTTON_RIGHT, false) },
                    )
                }
            }
        }

        // Right-edge translucent vertical scroll strip
        Surface(
            shape = RoundedCornerShape(VersyxRadius.Overlay),
            color = VersyxColors.FloatingSurface,
            border = BorderStroke(1.dp, VersyxColors.HairlineStrong),
            modifier = Modifier
                .align(Alignment.CenterEnd)
                .padding(end = 8.dp)
                .width(34.dp)
                .height(180.dp)
                .pointerInput(Unit) {
                    detectVerticalDragGestures(
                        onDragEnd = { scrollAccum = 0f },
                        onDragCancel = { scrollAccum = 0f },
                        onVerticalDrag = { change, dragAmount ->
                            change.consume()
                            scrollAccum += -dragAmount * 4.0f
                            val step = scrollAccum.roundToInt()
                            if (step != 0) {
                                scrollAccum -= step
                                onVerticalScroll(step)
                            }
                        },
                    )
                }
                .testTag("v_mouse_scroll_strip"),
        ) {
            Column(
                modifier = Modifier.padding(vertical = 12.dp),
                verticalArrangement = Arrangement.SpaceEvenly,
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Text("▲", style = VersyxMonoStyles.MicroBadge, color = VersyxColors.TextMuted)
                repeat(5) {
                    Box(
                        modifier = Modifier
                            .width(14.dp)
                            .height(1.dp)
                            .background(VersyxColors.HairlineStrong),
                    )
                }
                Text("▼", style = VersyxMonoStyles.MicroBadge, color = VersyxColors.TextMuted)
            }
        }
    }
}

@Composable
private fun VirtualMouseButton(
    label: String,
    highlighted: Boolean,
    testTag: String,
    onPress: () -> Unit,
    onRelease: () -> Unit,
    onLongPress: (() -> Unit)? = null,
) {
    Surface(
        shape = RoundedCornerShape(VersyxRadius.Control),
        color = if (highlighted) VersyxColors.Active else VersyxColors.Card,
        border = BorderStroke(1.dp, if (highlighted) VersyxColors.AccentLive else VersyxColors.Hairline),
        modifier = Modifier
            .width(56.dp)
            .height(42.dp)
            .pointerInput(onLongPress) {
                if (onLongPress != null) {
                    detectTapGestures(
                        onTap = {
                            onPress()
                            onRelease()
                        },
                        onLongPress = { onLongPress() },
                    )
                } else {
                    detectTapGestures(
                        onPress = {
                            onPress()
                            tryAwaitRelease()
                            onRelease()
                        },
                    )
                }
            }
            .testTag(testTag),
    ) {
        Box(contentAlignment = Alignment.Center) {
            Text(
                text = label,
                style = VersyxMonoStyles.MicroBadge,
                color = if (highlighted) VersyxColors.AccentLive else VersyxColors.TextPrimary,
            )
        }
    }
}
