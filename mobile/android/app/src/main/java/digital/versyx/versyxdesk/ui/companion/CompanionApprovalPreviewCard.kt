package digital.versyx.versyxdesk.ui.companion

import android.graphics.BitmapFactory
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import digital.versyx.versyxdesk.companion.CompanionApprovalDto
import digital.versyx.versyxdesk.companion.GhostPreviewGeometry
import digital.versyx.versyxdesk.core.CompanionSnapshotResult
import digital.versyx.versyxdesk.core.L10n
import digital.versyx.versyxdesk.ui.theme.VersyxColors
import digital.versyx.versyxdesk.ui.theme.VersyxMonoStyles
import digital.versyx.versyxdesk.ui.theme.VersyxRadius

/**
 * Approval review card rendering a live remote desktop JPEG snapshot with a **Ghost Action Preview**
 * overlay (click target reticle, drag vector path, or keyboard/submit badge + guardrail notice)
 * alongside one-tap Approve, Deny, and Take Over actions.
 */
@Composable
fun CompanionApprovalPreviewCard(
    approval: CompanionApprovalDto,
    snapshot: CompanionSnapshotResult?,
    onApprove: () -> Unit,
    onDeny: () -> Unit,
    onTakeOver: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val geometry = remember(approval.action, approval.actionMeta) { approval.extractGhostGeometry() }
    val imageBitmap = remember(snapshot?.frameSeq, snapshot?.bytes?.size) {
        snapshot?.bytes?.takeIf { it.isNotEmpty() }?.let { raw ->
            runCatching { BitmapFactory.decodeByteArray(raw, 0, raw.size)?.asImageBitmap() }.getOrNull()
        }
    }
    val aspect = remember(approval.desktopWidth, approval.desktopHeight) {
        (approval.desktopWidth.coerceAtLeast(1).toFloat() / approval.desktopHeight.coerceAtLeast(1).toFloat())
            .coerceIn(0.6f, 2.4f)
    }

    Surface(
        shape = RoundedCornerShape(VersyxRadius.Card),
        color = VersyxColors.Card,
        border = BorderStroke(
            1.dp,
            if (approval.guardrailViolation != null) VersyxColors.AccentError else VersyxColors.AccentWarning,
        ),
        modifier = modifier
            .fillMaxWidth()
            .testTag("approval_card_${approval.itemId}"),
    ) {
        Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Text(
                    text = L10n.string("mobile.companion.ghost_preview_badge", "Ghost Action Preview"),
                    style = VersyxMonoStyles.MicroBadge,
                    color = VersyxColors.AccentWarning,
                )
                Text(
                    text = "${approval.hostName} · ${approval.agentLabel ?: approval.label}",
                    style = VersyxMonoStyles.Telemetry,
                    color = VersyxColors.TextMuted,
                )
            }

            Text(
                text = approval.actionSummary.ifBlank { approval.label },
                style = MaterialTheme.typography.bodyMedium,
                color = VersyxColors.TextPrimary,
            )

            approval.guardrailViolation?.let { violation ->
                Surface(
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    color = VersyxColors.Elevated,
                    border = BorderStroke(1.dp, VersyxColors.AccentError),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text(
                        text = violation,
                        style = MaterialTheme.typography.bodySmall,
                        color = VersyxColors.AccentError,
                        modifier = Modifier.padding(10.dp),
                    )
                }
            }

            // Snapshot viewport with Ghost Action Preview geometric reticle / drag path
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .aspectRatio(aspect)
                    .clip(RoundedCornerShape(VersyxRadius.Control))
                    .background(VersyxColors.Stage),
            ) {
                if (imageBitmap != null) {
                    Image(
                        bitmap = imageBitmap,
                        contentDescription = "Remote desktop preview",
                        contentScale = ContentScale.FillBounds,
                        modifier = Modifier.fillMaxSize(),
                    )
                } else {
                    Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                        Text("Loading snapshot…", style = VersyxMonoStyles.Telemetry, color = VersyxColors.TextMuted)
                    }
                }

                Canvas(modifier = Modifier.fillMaxSize()) {
                    val dw = approval.desktopWidth.coerceAtLeast(1).toFloat()
                    val dh = approval.desktopHeight.coerceAtLeast(1).toFloat()
                    val accent = if (approval.guardrailViolation != null) VersyxColors.AccentError else VersyxColors.AccentWarning
                    when (geometry) {
                        is GhostPreviewGeometry.Point -> {
                            val px = (geometry.x.toFloat() / dw).coerceIn(0f, 1f) * size.width
                            val py = (geometry.y.toFloat() / dh).coerceIn(0f, 1f) * size.height
                            val c = Offset(px, py)
                            drawCircle(color = accent.copy(alpha = 0.28f), radius = 26f, center = c)
                            drawCircle(color = accent, radius = 16f, center = c, style = Stroke(width = 3f))
                            drawCircle(color = VersyxColors.TextPrimary, radius = 4f, center = c)
                        }
                        is GhostPreviewGeometry.Drag -> {
                            val s = Offset(
                                (geometry.fromX.toFloat() / dw).coerceIn(0f, 1f) * size.width,
                                (geometry.fromY.toFloat() / dh).coerceIn(0f, 1f) * size.height,
                            )
                            val e = Offset(
                                (geometry.toX.toFloat() / dw).coerceIn(0f, 1f) * size.width,
                                (geometry.toY.toFloat() / dh).coerceIn(0f, 1f) * size.height,
                            )
                            drawLine(color = accent, start = s, end = e, strokeWidth = 4f, cap = StrokeCap.Round)
                            drawCircle(color = accent, radius = 8f, center = s)
                            drawCircle(color = VersyxColors.AccentLive, radius = 10f, center = e, style = Stroke(width = 3f))
                        }
                        else -> Unit
                    }
                }

                if (geometry is GhostPreviewGeometry.BadgeOnly) {
                    Surface(
                        shape = RoundedCornerShape(VersyxRadius.Badge),
                        color = VersyxColors.FloatingSurface,
                        border = BorderStroke(1.dp, if (geometry.isSubmit) VersyxColors.AccentWarning else VersyxColors.HairlineStrong),
                        modifier = Modifier
                            .align(Alignment.BottomCenter)
                            .padding(8.dp),
                    ) {
                        Text(
                            text = geometry.badgeText,
                            style = VersyxMonoStyles.MicroBadge,
                            color = if (geometry.isSubmit) VersyxColors.AccentWarning else VersyxColors.TextPrimary,
                            modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
                        )
                    }
                }
            }

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                OutlinedButton(
                    onClick = onApprove,
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    border = BorderStroke(1.dp, VersyxColors.AccentLive),
                    colors = ButtonDefaults.outlinedButtonColors(
                        containerColor = VersyxColors.Active,
                        contentColor = VersyxColors.AccentLive,
                    ),
                    modifier = Modifier
                        .weight(1f)
                        .testTag("approve_btn_${approval.itemId}"),
                ) {
                    Text(L10n.string("mobile.companion.approve", "Approve"))
                }
                OutlinedButton(
                    onClick = onDeny,
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    border = BorderStroke(1.dp, VersyxColors.AccentError.copy(alpha = 0.7f)),
                    modifier = Modifier
                        .weight(1f)
                        .testTag("deny_btn_${approval.itemId}"),
                ) {
                    Text(L10n.string("mobile.companion.deny", "Deny"), color = VersyxColors.AccentError)
                }
            }

            if (approval.sessionId.isNotBlank()) {
                OutlinedButton(
                    onClick = onTakeOver,
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    border = BorderStroke(1.dp, VersyxColors.Hairline),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text("Take Over Session", color = VersyxColors.TextSecondary)
                }
            }
            Spacer(modifier = Modifier.height(2.dp))
        }
    }
}
