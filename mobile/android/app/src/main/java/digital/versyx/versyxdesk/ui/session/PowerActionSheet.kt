package digital.versyx.versyxdesk.ui.session

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import digital.versyx.versyxdesk.core.L10n
import digital.versyx.versyxdesk.core.RemotePowerActionKind
import digital.versyx.versyxdesk.ui.theme.VersyxColors
import digital.versyx.versyxdesk.ui.theme.VersyxMonoStyles
import digital.versyx.versyxdesk.ui.theme.VersyxRadius

/**
 * Opt-in Owner-only Host Power (`0x31`/`0x40`) & Privacy Curtain (`0x33`/`0x43`) bottom sheet
 * with mandatory two-step confirmation before executing Sleep or Restart.
 */
@Composable
fun PowerActionSheet(
    hostName: String,
    powerActionsAllowed: Boolean,
    privacyCurtainSupported: Boolean,
    privacyCurtainAllowed: Boolean,
    privacyCurtainActive: Boolean,
    privacyCurtainLockLocalInput: Boolean,
    onTogglePrivacyCurtain: (enabled: Boolean, lockLocalInput: Boolean) -> Unit,
    onExecutePowerAction: (RemotePowerActionKind) -> Unit,
    onDismiss: () -> Unit,
) {
    var pendingConfirm by remember { mutableStateOf<RemotePowerActionKind?>(null) }
    var lockLocalInput by remember(privacyCurtainLockLocalInput) { mutableStateOf(privacyCurtainLockLocalInput) }

    pendingConfirm?.let { action ->
        val label = when (action) {
            RemotePowerActionKind.LOCK -> L10n.string("mobile.session.power_lock", "Lock")
            RemotePowerActionKind.SLEEP -> L10n.string("mobile.session.power_sleep", "Sleep")
            RemotePowerActionKind.RESTART -> L10n.string("common.restart", "Restart")
        }
        val confirmMessage = when (action) {
            RemotePowerActionKind.LOCK -> L10n.stringFmt(
                "mobile.session.power_confirm_lock",
                mapOf("host" to hostName),
                "This will lock $hostName.",
            )
            RemotePowerActionKind.SLEEP -> L10n.stringFmt(
                "mobile.session.power_confirm_sleep",
                mapOf("host" to hostName),
                "This will put $hostName to sleep.",
            )
            RemotePowerActionKind.RESTART -> L10n.stringFmt(
                "mobile.session.power_confirm_restart",
                mapOf("host" to hostName),
                "This will restart $hostName.",
            )
        }
        AlertDialog(
            onDismissRequest = { pendingConfirm = null },
            containerColor = VersyxColors.Surface,
            title = {
                Text(
                    L10n.stringFmt("mobile.session.power_confirm_action", mapOf("action" to label), "Confirm $label?"),
                    color = VersyxColors.TextPrimary,
                )
            },
            text = {
                Text(
                    text = confirmMessage,
                    color = VersyxColors.TextSecondary,
                )
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        pendingConfirm = null
                        onExecutePowerAction(action)
                    },
                    modifier = Modifier.testTag("power_confirm_execute_btn"),
                ) {
                    Text(label, color = VersyxColors.AccentError)
                }
            },
            dismissButton = {
                TextButton(onClick = { pendingConfirm = null }) {
                    Text(L10n.string("common.cancel", "Cancel"), color = VersyxColors.TextSecondary)
                }
            },
        )
    }

    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = VersyxColors.Surface,
        contentColor = VersyxColors.TextPrimary,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .navigationBarsPadding()
                .padding(horizontal = 20.dp, vertical = 12.dp)
                .testTag("power_action_sheet"),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = L10n.string("mobile.session.power_title", "Remote Power"),
                style = MaterialTheme.typography.titleMedium,
                color = VersyxColors.TextPrimary,
            )

            if (privacyCurtainSupported && privacyCurtainAllowed) {
                Text(
                    L10n.string("mobile.session.privacy_curtain", "Privacy curtain").uppercase(),
                    style = VersyxMonoStyles.MicroBadge,
                    color = VersyxColors.TextMuted,
                )
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        text = "Blank physical monitor on host",
                        style = MaterialTheme.typography.bodySmall,
                        color = VersyxColors.TextSecondary,
                        modifier = Modifier.weight(1f),
                    )
                    Switch(
                        checked = privacyCurtainActive,
                        onCheckedChange = { enabled -> onTogglePrivacyCurtain(enabled, lockLocalInput) },
                        colors = SwitchDefaults.colors(checkedTrackColor = VersyxColors.AccentLive),
                        modifier = Modifier.testTag("privacy_curtain_switch"),
                    )
                }
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        text = "Lock local keyboard & mouse (Ctrl+Alt+Esc escapes)",
                        style = MaterialTheme.typography.bodySmall,
                        color = VersyxColors.TextMuted,
                        modifier = Modifier.weight(1f),
                    )
                    Switch(
                        checked = lockLocalInput,
                        onCheckedChange = { next ->
                            lockLocalInput = next
                            if (privacyCurtainActive) onTogglePrivacyCurtain(true, next)
                        },
                        colors = SwitchDefaults.colors(checkedTrackColor = VersyxColors.AccentWarning),
                    )
                }
                HorizontalDivider(color = VersyxColors.Hairline, thickness = 1.dp)
            }

            Text(
                L10n.string("mobile.session.power_options", "Power options").uppercase(),
                style = VersyxMonoStyles.MicroBadge,
                color = VersyxColors.TextMuted,
            )
            if (!powerActionsAllowed) {
                Text(
                    text = "Remote power actions aren't available for this connection. Enable them in VersyxDesk Host settings using an Owner access token.",
                    style = MaterialTheme.typography.bodySmall,
                    color = VersyxColors.TextMuted,
                )
            } else {
                OutlinedButton(
                    onClick = { onExecutePowerAction(RemotePowerActionKind.LOCK) },
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    border = BorderStroke(1.dp, VersyxColors.HairlineStrong),
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("power_lock_btn"),
                ) {
                    Text(L10n.string("mobile.session.power_lock", "Lock"), color = VersyxColors.TextPrimary)
                }
                OutlinedButton(
                    onClick = { pendingConfirm = RemotePowerActionKind.SLEEP },
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    border = BorderStroke(1.dp, VersyxColors.AccentWarning.copy(alpha = 0.7f)),
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("power_sleep_btn"),
                ) {
                    Text(L10n.string("mobile.session.power_sleep", "Sleep"), color = VersyxColors.AccentWarning)
                }
                OutlinedButton(
                    onClick = { pendingConfirm = RemotePowerActionKind.RESTART },
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    border = BorderStroke(1.dp, VersyxColors.AccentError.copy(alpha = 0.7f)),
                    colors = ButtonDefaults.outlinedButtonColors(
                        containerColor = VersyxColors.Elevated,
                        contentColor = VersyxColors.AccentError,
                    ),
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("power_restart_btn"),
                ) {
                    Text(L10n.string("common.restart", "Restart"))
                }
            }
            Spacer(modifier = Modifier.height(8.dp))
        }
    }
}
