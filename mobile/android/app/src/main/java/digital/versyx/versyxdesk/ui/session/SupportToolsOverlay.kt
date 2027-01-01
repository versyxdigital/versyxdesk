package digital.versyx.versyxdesk.ui.session

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.DeleteOutline
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import digital.versyx.versyxdesk.core.AnnotationPointInfo
import digital.versyx.versyxdesk.core.MobileCoreBridge
import digital.versyx.versyxdesk.core.ViewportLayoutRect
import digital.versyx.versyxdesk.ui.theme.VersyxColors
import digital.versyx.versyxdesk.ui.theme.VersyxMonoStyles
import digital.versyx.versyxdesk.ui.theme.VersyxRadius

enum class AnnotationToolMode {
    LASER,
    DRAW,
}

private data class LocalStroke(
    val colorRgb: Int,
    val thicknessPx: Float,
    val points: List<Offset>,
)

/**
 * Interactive Laser Pointer & Freehand Annotation overlay (`0x39` `sendLaserMove`, `sendLaserOff`,
 * `sendAnnotationStroke`, `sendAnnotationClear`) for attended remote support sessions.
 */
@Composable
fun SupportToolsOverlay(
    layout: ViewportLayoutRect?,
    coreBridge: MobileCoreBridge,
    onLaserMove: (desktopX: Int, desktopY: Int, colorRgb: Int) -> Unit,
    onLaserOff: () -> Unit,
    onSendStroke: (strokeId: Long, colorRgb: Int, thicknessPx: Int, points: List<AnnotationPointInfo>, finished: Boolean) -> Unit,
    onClearAll: () -> Unit,
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
) {
    var toolMode by remember { mutableStateOf(AnnotationToolMode.LASER) }
    var selectedColorRgb by remember { mutableIntStateOf(0xEF4444) }
    var nextStrokeId by remember { mutableLongStateOf(1L) }
    var laserPos by remember { mutableStateOf<Offset?>(null) }
    val strokes = remember { mutableStateListOf<LocalStroke>() }
    val currentPoints = remember { mutableStateListOf<Offset>() }

    Box(modifier = modifier.fillMaxSize().testTag("support_tools_overlay")) {
        Canvas(
            modifier = Modifier
                .fillMaxSize()
                .pointerInput(layout, toolMode, selectedColorRgb) {
                    val activeLayout = layout ?: return@pointerInput
                    awaitEachGesture {
                        val down = awaitFirstDown(requireUnconsumed = false)
                        val startDesktop = coreBridge.viewportPointToDesktop(down.position.x, down.position.y, activeLayout)
                        if (toolMode == AnnotationToolMode.LASER) {
                            laserPos = down.position
                            onLaserMove(startDesktop.x, startDesktop.y, selectedColorRgb)
                            down.consume()
                            while (true) {
                                val ev = awaitPointerEvent()
                                val ch = ev.changes.firstOrNull { it.id == down.id } ?: break
                                if (!ch.pressed) {
                                    ch.consume()
                                    break
                                }
                                laserPos = ch.position
                                val pt = coreBridge.viewportPointToDesktop(ch.position.x, ch.position.y, activeLayout)
                                onLaserMove(pt.x, pt.y, selectedColorRgb)
                                ch.consume()
                            }
                            laserPos = null
                            onLaserOff()
                        } else {
                            val strokeId = nextStrokeId++
                            currentPoints.clear()
                            currentPoints += down.position
                            val batch = mutableListOf(AnnotationPointInfo(startDesktop.x, startDesktop.y))
                            down.consume()
                            while (true) {
                                val ev = awaitPointerEvent()
                                val ch = ev.changes.firstOrNull { it.id == down.id } ?: break
                                if (!ch.pressed) {
                                    ch.consume()
                                    break
                                }
                                currentPoints += ch.position
                                val pt = coreBridge.viewportPointToDesktop(ch.position.x, ch.position.y, activeLayout)
                                batch += AnnotationPointInfo(pt.x, pt.y)
                                if (batch.size >= 8) {
                                    onSendStroke(strokeId, selectedColorRgb, 4, batch.toList(), false)
                                    batch.clear()
                                }
                                ch.consume()
                            }
                            if (currentPoints.isNotEmpty()) {
                                strokes += LocalStroke(selectedColorRgb, 5f, currentPoints.toList())
                                currentPoints.clear()
                            }
                            onSendStroke(strokeId, selectedColorRgb, 4, batch.toList(), true)
                        }
                    }
                },
        ) {
            strokes.forEach { st ->
                if (st.points.size >= 2) {
                    val path = Path().apply {
                        moveTo(st.points.first().x, st.points.first().y)
                        st.points.drop(1).forEach { lineTo(it.x, it.y) }
                    }
                    drawPath(
                        path = path,
                        color = Color(0xFF000000L or st.colorRgb.toLong()),
                        style = Stroke(width = st.thicknessPx, cap = StrokeCap.Round),
                    )
                }
            }
            if (currentPoints.size >= 2) {
                val path = Path().apply {
                    moveTo(currentPoints.first().x, currentPoints.first().y)
                    currentPoints.drop(1).forEach { lineTo(it.x, it.y) }
                }
                drawPath(
                    path = path,
                    color = Color(0xFF000000L or selectedColorRgb.toLong()),
                    style = Stroke(width = 5f, cap = StrokeCap.Round),
                )
            }
            laserPos?.let { pos ->
                val c = Color(0xFF000000L or selectedColorRgb.toLong())
                drawCircle(color = c.copy(alpha = 0.28f), radius = 22f, center = pos)
                drawCircle(color = c, radius = 7f, center = pos)
            }
        }

        // Floating monochrome support toolbar
        Surface(
            shape = RoundedCornerShape(VersyxRadius.Overlay),
            color = VersyxColors.Surface,
            border = BorderStroke(1.dp, VersyxColors.HairlineStrong),
            modifier = Modifier
                .align(Alignment.TopCenter)
                .statusBarsPadding()
                .padding(top = 12.dp),
        ) {
            Row(
                modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                ToolPill("LASER", toolMode == AnnotationToolMode.LASER) { toolMode = AnnotationToolMode.LASER }
                ToolPill("DRAW", toolMode == AnnotationToolMode.DRAW) { toolMode = AnnotationToolMode.DRAW }

                ANNOTATION_COLORS.forEach { rgb ->
                    Box(
                        modifier = Modifier
                            .size(18.dp)
                            .clip(CircleShape)
                            .background(Color(0xFF000000L or rgb.toLong()))
                            .clickable { selectedColorRgb = rgb }
                            .padding(2.dp),
                    )
                }

                IconButton(
                    onClick = {
                        strokes.clear()
                        currentPoints.clear()
                        onClearAll()
                    },
                    modifier = Modifier.size(26.dp),
                ) {
                    Icon(Icons.Outlined.DeleteOutline, contentDescription = "Clear annotations", tint = VersyxColors.TextSecondary, modifier = Modifier.size(16.dp))
                }
                IconButton(
                    onClick = {
                        onLaserOff()
                        onClose()
                    },
                    modifier = Modifier.size(26.dp),
                ) {
                    Icon(Icons.Outlined.Close, contentDescription = "Close annotations", tint = VersyxColors.TextPrimary, modifier = Modifier.size(16.dp))
                }
            }
        }
    }
}

@Composable
private fun ToolPill(label: String, selected: Boolean, onClick: () -> Unit) {
    Surface(
        shape = RoundedCornerShape(VersyxRadius.Control),
        color = if (selected) VersyxColors.Active else VersyxColors.Card,
        border = BorderStroke(1.dp, if (selected) VersyxColors.AccentLive else VersyxColors.Hairline),
        modifier = Modifier.clickable(onClick = onClick),
    ) {
        Text(
            text = label,
            style = VersyxMonoStyles.MicroBadge,
            color = if (selected) VersyxColors.TextPrimary else VersyxColors.TextMuted,
            modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
        )
    }
}

private val ANNOTATION_COLORS = listOf(0xEF4444, 0x22C55E, 0xF59E0B, 0xEDEDED)
