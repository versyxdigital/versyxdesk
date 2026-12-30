package digital.versyx.versyxdesk.ui.session

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import digital.versyx.versyxdesk.core.ActiveTransport
import digital.versyx.versyxdesk.core.TokenRoleKind
import digital.versyx.versyxdesk.ui.theme.VersyxColors
import digital.versyx.versyxdesk.ui.theme.VersyxMonoStyles
import digital.versyx.versyxdesk.ui.theme.VersyxRadius
import java.util.Locale

@Composable
fun SessionTelemetryHud(
    state: SessionUiState,
    modifier: Modifier = Modifier,
) {
    val transportColor = when (state.activeTransport) {
        ActiveTransport.QUIC -> VersyxColors.AccentLive
        ActiveTransport.SSH_TCP -> VersyxColors.AccentWarning
        ActiveTransport.TCP -> VersyxColors.TextSecondary
    }
    val bitrateText = formatBitrate(state.telemetry.rxBytesPerSec)
    val fpsText = "${state.telemetry.fps.toInt().coerceAtLeast(0)} fps"
    val rttText = state.telemetry.rttMs?.let { "${it}ms" } ?: "--ms"
    val codecLabel = state.videoStatus.activeCodec.badgeLabel()
    val scopedRole = state.capabilities?.tokenRole?.takeIf { it != TokenRoleKind.OWNER }

    Surface(
        shape = RoundedCornerShape(VersyxRadius.Control),
        color = VersyxColors.FloatingSurface,
        border = BorderStroke(1.dp, VersyxColors.Hairline),
        modifier = modifier.testTag("session_telemetry_hud"),
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 5.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Box(
                modifier = Modifier
                    .size(6.dp)
                    .clip(CircleShape)
                    .background(transportColor),
            )
            Text(
                text = state.activeTransport.badgeLabel(),
                style = VersyxMonoStyles.Telemetry,
                color = transportColor,
            )
            Text("·", style = VersyxMonoStyles.Telemetry, color = VersyxColors.TextDisabled)
            Text(text = codecLabel, style = VersyxMonoStyles.Telemetry, color = VersyxColors.TextPrimary)
            Text("·", style = VersyxMonoStyles.Telemetry, color = VersyxColors.TextDisabled)
            Text(text = rttText, style = VersyxMonoStyles.Telemetry, color = VersyxColors.TextSecondary)
            Text("·", style = VersyxMonoStyles.Telemetry, color = VersyxColors.TextDisabled)
            Text(text = fpsText, style = VersyxMonoStyles.Telemetry, color = VersyxColors.TextSecondary)
            Text("·", style = VersyxMonoStyles.Telemetry, color = VersyxColors.TextDisabled)
            Text(text = bitrateText, style = VersyxMonoStyles.Telemetry, color = VersyxColors.TextMuted)

            if (state.privacyCurtainActive) {
                Text("·", style = VersyxMonoStyles.Telemetry, color = VersyxColors.TextDisabled)
                Text("CURTAIN", style = VersyxMonoStyles.MicroBadge, color = VersyxColors.AccentInfo)
            }
            if (state.connectedControllers.isNotEmpty()) {
                Text("·", style = VersyxMonoStyles.Telemetry, color = VersyxColors.TextDisabled)
                Text("PAD×${state.connectedControllers.size}", style = VersyxMonoStyles.MicroBadge, color = VersyxColors.AccentLive)
            }
            if (state.stylusActive) {
                Text("·", style = VersyxMonoStyles.Telemetry, color = VersyxColors.TextDisabled)
                Text("PEN", style = VersyxMonoStyles.MicroBadge, color = VersyxColors.AccentInfo)
            }
            if (state.pointerCaptured) {
                Text("·", style = VersyxMonoStyles.Telemetry, color = VersyxColors.TextDisabled)
                Text("LOCKED (Ctrl+Alt+G)", style = VersyxMonoStyles.MicroBadge, color = VersyxColors.AccentLive)
            }
            if (!state.inputAllowed) {
                Text("·", style = VersyxMonoStyles.Telemetry, color = VersyxColors.TextDisabled)
                Text(
                    text = "VIEW-ONLY",
                    style = VersyxMonoStyles.MicroBadge,
                    color = VersyxColors.AccentWarning,
                )
            } else if (scopedRole != null) {
                Text("·", style = VersyxMonoStyles.Telemetry, color = VersyxColors.TextDisabled)
                Text(
                    text = scopedRole.displayLabel().uppercase(),
                    style = VersyxMonoStyles.MicroBadge,
                    color = VersyxColors.AccentWarning,
                )
            }
        }
    }
}

internal fun formatBitrate(bytesPerSec: Long): String {
    val safe = bytesPerSec.coerceAtLeast(0L)
    val bitsPerSec = safe * 8.0
    return when {
        bitsPerSec >= 1_000_000.0 -> String.format(Locale.US, "%.1f Mbps", bitsPerSec / 1_000_000.0)
        bitsPerSec >= 1_000.0 -> String.format(Locale.US, "%.0f Kbps", bitsPerSec / 1_000.0)
        else -> "0 Kbps"
    }
}
