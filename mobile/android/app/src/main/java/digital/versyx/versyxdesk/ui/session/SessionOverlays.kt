package digital.versyx.versyxdesk.ui.session

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import digital.versyx.versyxdesk.core.L10n
import digital.versyx.versyxdesk.core.SessionLifecycleState
import digital.versyx.versyxdesk.ui.theme.VersyxColors
import digital.versyx.versyxdesk.ui.theme.VersyxMonoStyles
import digital.versyx.versyxdesk.ui.theme.VersyxRadius
import kotlinx.coroutines.delay
import java.util.Locale

/**
 * Full-viewport occluding status overlays for Connecting, Attended Knock-to-Connect
 * (`ApprovalPending` with live ticking countdown), Exponential-Backoff Auto-Reconnect
 * (`Reconnecting`), and Disconnected states.
 */
@Composable
fun SessionStateOverlay(
    hostName: String,
    lifecycleState: SessionLifecycleState,
    onRetryNow: () -> Unit,
    onDisconnect: () -> Unit,
    modifier: Modifier = Modifier,
) {
    if (lifecycleState is SessionLifecycleState.Connected) return

    Box(
        modifier = modifier
            .fillMaxSize()
            .background(VersyxColors.OverlayScrim)
            .pointerInput(Unit) {
                // Occlude all touches so input never bleeds through to RemoteViewportSurface.
                awaitPointerEventScope {
                    while (true) {
                        awaitPointerEvent().changes.forEach { it.consume() }
                    }
                }
            }
            .padding(24.dp)
            .testTag("session_state_overlay"),
        contentAlignment = Alignment.Center,
    ) {
        val borderColor = when (lifecycleState) {
            is SessionLifecycleState.ApprovalPending -> VersyxColors.AccentWarning
            is SessionLifecycleState.Reconnecting -> VersyxColors.AccentWarning
            is SessionLifecycleState.Disconnected -> VersyxColors.AccentError
            else -> VersyxColors.HairlineStrong
        }

        Surface(
            shape = RoundedCornerShape(VersyxRadius.Card),
            color = VersyxColors.Surface,
            border = BorderStroke(1.dp, borderColor),
            modifier = Modifier.widthIn(min = 260.dp, max = 380.dp),
        ) {
            Column(
                modifier = Modifier.padding(20.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                when (lifecycleState) {
                    SessionLifecycleState.Connecting -> {
                        CircularProgressIndicator(
                            modifier = Modifier.size(26.dp),
                            strokeWidth = 2.dp,
                            color = VersyxColors.TextPrimary,
                        )
                        Text(
                            L10n.stringFmt("common.connecting_host", mapOf("host" to hostName), "Connecting to $hostName"),
                            style = MaterialTheme.typography.titleMedium,
                            color = VersyxColors.TextPrimary,
                        )
                        Text("Establishing a secure connection…", style = MaterialTheme.typography.bodySmall, color = VersyxColors.TextMuted)
                        Spacer(modifier = Modifier.height(4.dp))
                        OutlinedButton(
                            onClick = onDisconnect,
                            shape = RoundedCornerShape(VersyxRadius.Control),
                            border = BorderStroke(1.dp, VersyxColors.Hairline),
                        ) {
                            Text(L10n.string("common.cancel", "Cancel"), color = VersyxColors.TextSecondary)
                        }
                    }

                    is SessionLifecycleState.ApprovalPending -> {
                        var remainingSecs by remember(lifecycleState) {
                            mutableIntStateOf(lifecycleState.timeoutSecs.coerceAtLeast(1))
                        }
                        LaunchedEffect(lifecycleState) {
                            while (remainingSecs > 0) {
                                delay(1_000L)
                                remainingSecs -= 1
                            }
                        }
                        Text("KNOCK TO CONNECT", style = VersyxMonoStyles.MicroBadge, color = VersyxColors.AccentWarning)
                        Text(
                            L10n.string("mobile.session.waiting_approval", "Waiting for approval on $hostName"),
                            style = MaterialTheme.typography.titleMedium,
                            color = VersyxColors.TextPrimary,
                            textAlign = TextAlign.Center,
                        )
                        Text(
                            text = L10n.stringFmt(
                                "mobile.session.waiting_approval_body",
                                mapOf("host" to hostName),
                                "Approval is required on $hostName. Approve this connection on the PC to continue.",
                            ) + " (${remainingSecs}s)",
                            style = MaterialTheme.typography.bodySmall,
                            color = VersyxColors.TextMuted,
                            textAlign = TextAlign.Center,
                        )
                        Spacer(modifier = Modifier.height(4.dp))
                        OutlinedButton(
                            onClick = onDisconnect,
                            shape = RoundedCornerShape(VersyxRadius.Control),
                            border = BorderStroke(1.dp, VersyxColors.HairlineStrong),
                        ) {
                            Text(L10n.string("common.cancel", "Cancel"), color = VersyxColors.TextPrimary)
                        }
                    }

                    is SessionLifecycleState.Reconnecting -> {
                        CircularProgressIndicator(
                            modifier = Modifier.size(24.dp),
                            strokeWidth = 2.dp,
                            color = VersyxColors.AccentWarning,
                        )
                        Text(
                            text = L10n.stringFmt(
                                "mobile.session.reconnecting_attempt",
                                mapOf(
                                    "attempt" to lifecycleState.attempt.toString(),
                                    "max" to lifecycleState.maxAttempts.toString(),
                                ),
                                "Reconnecting (${lifecycleState.attempt}/${lifecycleState.maxAttempts})",
                            ),
                            style = MaterialTheme.typography.titleMedium,
                            color = VersyxColors.TextPrimary,
                        )
                        Text(
                            text = "${lifecycleState.reason} · Retrying in ${String.format(Locale.US, "%.1fs", lifecycleState.delayMs / 1000.0)}",
                            style = MaterialTheme.typography.bodySmall,
                            color = VersyxColors.TextMuted,
                            textAlign = TextAlign.Center,
                        )
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            OutlinedButton(
                                onClick = onRetryNow,
                                modifier = Modifier.weight(1f),
                                shape = RoundedCornerShape(VersyxRadius.Control),
                                border = BorderStroke(1.dp, VersyxColors.TextPrimary),
                                colors = ButtonDefaults.outlinedButtonColors(
                                    containerColor = VersyxColors.Active,
                                    contentColor = VersyxColors.TextPrimary,
                                ),
                            ) {
                                Text(L10n.string("mobile.session.retry_now", "Retry Now"))
                            }
                            OutlinedButton(
                                onClick = onDisconnect,
                                modifier = Modifier.weight(1f),
                                shape = RoundedCornerShape(VersyxRadius.Control),
                                border = BorderStroke(1.dp, VersyxColors.Hairline),
                            ) {
                                Text(L10n.string("common.disconnect", "Disconnect"), color = VersyxColors.TextSecondary)
                            }
                        }
                    }

                    is SessionLifecycleState.Disconnected -> {
                        Text(
                            L10n.string("common.disconnected", "Disconnected"),
                            style = MaterialTheme.typography.titleMedium,
                            color = VersyxColors.AccentError,
                        )
                        Text(
                            text = lifecycleState.reason ?: "Remote session closed.",
                            style = MaterialTheme.typography.bodySmall,
                            color = VersyxColors.TextMuted,
                            textAlign = TextAlign.Center,
                        )
                        OutlinedButton(
                            onClick = onDisconnect,
                            shape = RoundedCornerShape(VersyxRadius.Control),
                            border = BorderStroke(1.dp, VersyxColors.HairlineStrong),
                            colors = ButtonDefaults.outlinedButtonColors(
                                containerColor = VersyxColors.Active,
                                contentColor = VersyxColors.TextPrimary,
                            ),
                        ) {
                            Text(L10n.string("common.mission_control", "Mission Control"))
                        }
                    }

                    SessionLifecycleState.Connected -> Unit
                }
            }
        }
    }
}
