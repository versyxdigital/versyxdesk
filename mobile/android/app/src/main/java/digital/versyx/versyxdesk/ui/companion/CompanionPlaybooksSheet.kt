package digital.versyx.versyxdesk.ui.companion

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.ModalBottomSheetProperties
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.SecureFlagPolicy
import digital.versyx.versyxdesk.companion.CompanionPlaybookDto
import digital.versyx.versyxdesk.ui.theme.VersyxColors
import digital.versyx.versyxdesk.ui.theme.VersyxMonoStyles
import digital.versyx.versyxdesk.ui.theme.VersyxRadius

/**
 * Secure Playbooks picker & parameterized runner sheet (`SecureFlagPolicy.SecureOn`).
 * Masks `secret: true` Playbook parameters with [PasswordVisualTransformation] and immediately
 * scrubs all parameter values from memory upon dispatch or dismissal.
 */
@Composable
fun CompanionPlaybooksSheet(
    playbooks: List<CompanionPlaybookDto>,
    onRunPlaybook: (CompanionPlaybookDto, Map<String, String>) -> Unit,
    onDismiss: () -> Unit,
) {
    var selectedPlaybook by remember { mutableStateOf<CompanionPlaybookDto?>(null) }
    val paramValues = remember { mutableStateMapOf<String, String>() }

    DisposableEffect(Unit) {
        onDispose { paramValues.clear() }
    }

    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    ModalBottomSheet(
        onDismissRequest = {
            paramValues.clear()
            onDismiss()
        },
        sheetState = sheetState,
        properties = ModalBottomSheetProperties(securePolicy = SecureFlagPolicy.SecureOn),
        containerColor = VersyxColors.Surface,
        contentColor = VersyxColors.TextPrimary,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .imePadding()
                .navigationBarsPadding()
                .padding(horizontal = 20.dp, vertical = 12.dp)
                .testTag("companion_playbooks_sheet"),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Text(
                text = selectedPlaybook?.name ?: "Playbooks",
                style = MaterialTheme.typography.titleMedium,
                color = VersyxColors.TextPrimary,
            )

            val active = selectedPlaybook
            if (active == null) {
                if (playbooks.isEmpty()) {
                    Text(
                        text = "No Playbooks available on the paired desktop.",
                        style = MaterialTheme.typography.bodySmall,
                        color = VersyxColors.TextMuted,
                    )
                } else {
                    playbooks.forEach { pb ->
                        Surface(
                            shape = RoundedCornerShape(VersyxRadius.Control),
                            color = VersyxColors.Card,
                            border = BorderStroke(1.dp, VersyxColors.Hairline),
                            modifier = Modifier
                                .fillMaxWidth()
                                .clickable {
                                    paramValues.clear()
                                    pb.params.forEach { p ->
                                        if (!p.secret && !p.defaultValue.isNullOrEmpty()) {
                                            paramValues[p.name] = p.defaultValue
                                        }
                                    }
                                    selectedPlaybook = pb
                                }
                                .testTag("playbook_item_${pb.id}"),
                        ) {
                            Column(modifier = Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                Text(pb.name, style = MaterialTheme.typography.titleSmall, color = VersyxColors.TextPrimary)
                                pb.description?.let { desc ->
                                    Text(desc, style = MaterialTheme.typography.bodySmall, color = VersyxColors.TextMuted)
                                }
                                if (pb.params.isNotEmpty()) {
                                    Text(
                                        text = "${pb.params.size} parameter(s)${if (pb.params.any { it.secret }) " · includes secret" else ""}",
                                        style = VersyxMonoStyles.MicroBadge,
                                        color = VersyxColors.TextSecondary,
                                    )
                                }
                            }
                        }
                    }
                }
            } else {
                active.description?.let { desc ->
                    Text(desc, style = MaterialTheme.typography.bodySmall, color = VersyxColors.TextMuted)
                }
                active.params.forEach { param ->
                    OutlinedTextField(
                        value = paramValues[param.name].orEmpty(),
                        onValueChange = { paramValues[param.name] = it },
                        label = {
                            Text(
                                text = (param.label ?: param.name) +
                                    (if (param.required) " *" else "") +
                                    (if (param.secret) " (secret)" else ""),
                            )
                        },
                        supportingText = param.description?.let { d -> { Text(d) } },
                        visualTransformation = if (param.secret) PasswordVisualTransformation() else VisualTransformation.None,
                        keyboardOptions = if (param.secret) {
                            KeyboardOptions(
                                keyboardType = KeyboardType.Password,
                                autoCorrectEnabled = false,
                            )
                        } else {
                            KeyboardOptions.Default
                        },
                        singleLine = true,
                        modifier = Modifier
                            .fillMaxWidth()
                            .testTag("playbook_param_${param.name}"),
                    )
                }

                val missingRequired = active.params.any { it.required && paramValues[it.name].isNullOrBlank() }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    OutlinedButton(
                        onClick = {
                            paramValues.clear()
                            selectedPlaybook = null
                        },
                        modifier = Modifier.weight(1f),
                        border = BorderStroke(1.dp, VersyxColors.Hairline),
                    ) {
                        Text("Back", color = VersyxColors.TextSecondary)
                    }
                    OutlinedButton(
                        onClick = {
                            val snapshotMap = paramValues.toMap()
                            paramValues.clear()
                            onRunPlaybook(active, snapshotMap)
                        },
                        enabled = !missingRequired,
                        modifier = Modifier
                            .weight(1f)
                            .testTag("playbook_run_confirm_btn"),
                        border = BorderStroke(1.dp, VersyxColors.AccentLive),
                        colors = ButtonDefaults.outlinedButtonColors(
                            containerColor = VersyxColors.Active,
                            contentColor = VersyxColors.TextPrimary,
                        ),
                    ) {
                        Text("Run Playbook")
                    }
                }
            }
            Spacer(modifier = Modifier.height(8.dp))
        }
    }
}
