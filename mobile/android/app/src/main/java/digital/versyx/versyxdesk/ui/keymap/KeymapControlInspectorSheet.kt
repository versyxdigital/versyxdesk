package digital.versyx.versyxdesk.ui.keymap

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import digital.versyx.versyxdesk.core.L10n
import digital.versyx.versyxdesk.keymap.KeymapAction
import digital.versyx.versyxdesk.keymap.KeymapControl
import digital.versyx.versyxdesk.keymap.KeymapControlKind
import digital.versyx.versyxdesk.ui.theme.VersyxColors
import digital.versyx.versyxdesk.ui.theme.VersyxRadius
import java.util.Locale

/**
 * Monochrome inspector bottom sheet for tuning a selected Virtual Keymap control's size, opacity,
 * label, key-chord binding, toggle-hold, or touch-look sensitivity & Invert-Y settings.
 */
@Composable
fun KeymapControlInspectorSheet(
    control: KeymapControl,
    onDismiss: () -> Unit,
    onApply: (KeymapControl) -> Unit,
    onDelete: (String) -> Unit,
) {
    var size by remember(control.id) { mutableFloatStateOf(control.size) }
    var opacity by remember(control.id) { mutableFloatStateOf(control.opacity) }
    var label by remember(control.id) {
        mutableStateOf(
            when (val k = control.kind) {
                is KeymapControlKind.KeyButton -> k.label
                is KeymapControlKind.RadialMenu -> k.label
                else -> control.id
            },
        )
    }
    var chordText by remember(control.id) {
        mutableStateOf(
            when (val k = control.kind) {
                is KeymapControlKind.KeyButton -> (k.action as? KeymapAction.KeyChord)?.keys?.joinToString("+").orEmpty()
                else -> ""
            },
        )
    }
    var toggleHold by remember(control.id) {
        mutableStateOf((control.kind as? KeymapControlKind.KeyButton)?.toggleHold ?: false)
    }
    var sensitivity by remember(control.id) {
        mutableFloatStateOf((control.kind as? KeymapControlKind.TouchLookPad)?.sensitivity ?: 1.0f)
    }
    var invertY by remember(control.id) {
        mutableStateOf((control.kind as? KeymapControlKind.TouchLookPad)?.invertY ?: false)
    }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        containerColor = VersyxColors.Surface,
        contentColor = VersyxColors.TextPrimary,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .padding(horizontal = 20.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = control.id,
                style = MaterialTheme.typography.titleMedium,
                color = VersyxColors.TextPrimary,
            )

            Text(
                text = "${L10n.string("mobile.keymap.prop_size", "Size")}: ${(size * 100).toInt()}%",
                style = MaterialTheme.typography.bodySmall,
                color = VersyxColors.TextSecondary,
            )
            Slider(
                value = size.coerceIn(0.05f, 0.45f),
                onValueChange = { size = it },
                valueRange = 0.05f..0.45f,
            )

            Text(
                text = "${L10n.string("mobile.keymap.prop_opacity", "Opacity")}: ${(opacity * 100).toInt()}%",
                style = MaterialTheme.typography.bodySmall,
                color = VersyxColors.TextSecondary,
            )
            Slider(
                value = opacity.coerceIn(0.15f, 1.0f),
                onValueChange = { opacity = it },
                valueRange = 0.15f..1.0f,
            )

            when (val kind = control.kind) {
                is KeymapControlKind.KeyButton -> {
                    OutlinedTextField(
                        value = label,
                        onValueChange = { label = it.take(16) },
                        label = { Text(L10n.string("mobile.keymap.prop_label", "Label")) },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    if (kind.action is KeymapAction.KeyChord) {
                        OutlinedTextField(
                            value = chordText,
                            onValueChange = { chordText = it },
                            label = { Text("Keys (e.g. ctrl+z or space)") },
                            singleLine = true,
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(
                            text = "Toggle Hold",
                            style = MaterialTheme.typography.bodySmall,
                            color = VersyxColors.TextSecondary,
                            modifier = Modifier.weight(1f),
                        )
                        Switch(
                            checked = toggleHold,
                            onCheckedChange = { toggleHold = it },
                            colors = SwitchDefaults.colors(checkedTrackColor = VersyxColors.AccentLive),
                        )
                    }
                }

                is KeymapControlKind.RadialMenu -> {
                    OutlinedTextField(
                        value = label,
                        onValueChange = { label = it.take(16) },
                        label = { Text(L10n.string("mobile.keymap.prop_label", "Label")) },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                }

                is KeymapControlKind.TouchLookPad -> {
                    Text(
                        text = "${L10n.string("mobile.keymap.prop_sensitivity", "Sensitivity")}: ${String.format(Locale.US, "%.1f", sensitivity)}x",
                        style = MaterialTheme.typography.bodySmall,
                        color = VersyxColors.TextSecondary,
                    )
                    Slider(
                        value = sensitivity.coerceIn(0.1f, 5.0f),
                        onValueChange = { sensitivity = it },
                        valueRange = 0.1f..5.0f,
                    )
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(
                            text = L10n.string("mobile.keymap.prop_invert_y", "Invert Y"),
                            style = MaterialTheme.typography.bodySmall,
                            color = VersyxColors.TextSecondary,
                            modifier = Modifier.weight(1f),
                        )
                        Switch(
                            checked = invertY,
                            onCheckedChange = { invertY = it },
                            colors = SwitchDefaults.colors(checkedTrackColor = VersyxColors.AccentLive),
                        )
                    }
                }

                else -> Unit
            }

            Spacer(modifier = Modifier.height(4.dp))
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                OutlinedButton(
                    onClick = { onDelete(control.id) },
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    border = BorderStroke(1.dp, VersyxColors.AccentError.copy(alpha = 0.7f)),
                    modifier = Modifier.weight(1f),
                ) {
                    Text(
                        text = L10n.string("mobile.keymap.delete_control", "Delete Control"),
                        color = VersyxColors.AccentError,
                    )
                }
                OutlinedButton(
                    onClick = {
                        val updatedKind = when (val k = control.kind) {
                            is KeymapControlKind.KeyButton -> {
                                val nextAction = if (k.action is KeymapAction.KeyChord && chordText.isNotBlank()) {
                                    KeymapAction.KeyChord(
                                        chordText.split("+").map { it.trim().lowercase() }.filter { it.isNotEmpty() },
                                    )
                                } else {
                                    k.action
                                }
                                k.copy(
                                    label = label.ifBlank { k.label },
                                    action = nextAction,
                                    toggleHold = toggleHold,
                                )
                            }
                            is KeymapControlKind.RadialMenu -> k.copy(
                                label = label.ifBlank { k.label },
                            )
                            is KeymapControlKind.TouchLookPad -> k.copy(
                                sensitivity = sensitivity,
                                invertY = invertY,
                            )
                            else -> k
                        }
                        onApply(control.copy(size = size, opacity = opacity, kind = updatedKind))
                    },
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    border = BorderStroke(1.dp, VersyxColors.HairlineStrong),
                    colors = ButtonDefaults.outlinedButtonColors(
                        containerColor = VersyxColors.Active,
                        contentColor = VersyxColors.TextPrimary,
                    ),
                    modifier = Modifier.weight(1f),
                ) {
                    Text(L10n.string("common.save", "Save"))
                }
            }
        }
    }
}
