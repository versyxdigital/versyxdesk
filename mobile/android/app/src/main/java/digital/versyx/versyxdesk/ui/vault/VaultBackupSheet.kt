package digital.versyx.versyxdesk.ui.vault

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Download
import androidx.compose.material.icons.outlined.Shield
import androidx.compose.material.icons.outlined.UploadFile
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.ModalBottomSheetProperties
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.SecureFlagPolicy
import digital.versyx.versyxdesk.core.AppUiPreferences
import digital.versyx.versyxdesk.core.BackupImportData
import digital.versyx.versyxdesk.core.BackupRestoreMode
import digital.versyx.versyxdesk.core.L10n
import digital.versyx.versyxdesk.ui.theme.VersyxColors
import digital.versyx.versyxdesk.ui.theme.VersyxMonoStyles
import digital.versyx.versyxdesk.ui.theme.VersyxRadius

@Composable
fun VaultBackupSheet(
    preferences: AppUiPreferences,
    biometricAvailable: Boolean,
    backupPreview: BackupImportData?,
    onDismiss: () -> Unit,
    onSaveLockSettings: (biometricEnabled: Boolean, lockOnBg: Boolean, disconnectOnLock: Boolean, autoLockMinutes: Int) -> Unit,
    onRequestExportBackup: (includeSecrets: Boolean, passphrase: String) -> Unit,
    onRequestPickImportBackup: (passphrase: String) -> Unit,
    onConfirmApplyBackup: (BackupRestoreMode) -> Unit,
) {
    var activeTab by remember { mutableIntStateOf(0) } // 0 = Vault Lock, 1 = Backup & Restore
    var biometricEnabled by remember(preferences) { mutableStateOf(preferences.biometricLockEnabled) }
    var lockOnBackground by remember(preferences) { mutableStateOf(preferences.lockOnBackground) }
    var disconnectOnLock by remember(preferences) { mutableStateOf(preferences.disconnectOnLock) }
    var autoLockMinutes by remember(preferences) { mutableIntStateOf(preferences.autoLockTimeoutMinutes) }

    var exportIncludeSecrets by remember { mutableStateOf(true) }
    var exportPassphrase by remember { mutableStateOf("") }
    var importPassphrase by remember { mutableStateOf("") }

    // Scrub passphrases from memory on sheet dismiss.
    DisposableEffect(Unit) {
        onDispose {
            exportPassphrase = ""
            importPassphrase = ""
        }
    }

    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        properties = ModalBottomSheetProperties(
            securePolicy = SecureFlagPolicy.SecureOn,
            shouldDismissOnBackPress = true,
        ),
        containerColor = VersyxColors.Surface,
        contentColor = VersyxColors.TextPrimary,
        shape = RoundedCornerShape(topStart = VersyxRadius.Overlay, topEnd = VersyxRadius.Overlay),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 16.dp)
                .padding(bottom = 28.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Outlined.Shield, contentDescription = null, tint = VersyxColors.TextPrimary, modifier = Modifier.size(20.dp))
                Spacer(modifier = Modifier.width(8.dp))
                Text(
                    L10n.string("mobile.hosts.security_vault", "Security Vault"),
                    style = MaterialTheme.typography.headlineSmall,
                    color = VersyxColors.TextPrimary,
                )
            }

            // Tab switcher
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                listOf(
                    L10n.string("mobile.vault.section_app_lock", "App lock"),
                    L10n.string("mobile.hosts.backup_restore", "Backup & Restore"),
                ).forEachIndexed { idx, title ->
                    val sel = activeTab == idx
                    Surface(
                        shape = RoundedCornerShape(VersyxRadius.Control),
                        color = if (sel) VersyxColors.Active else VersyxColors.Card,
                        border = BorderStroke(1.dp, if (sel) VersyxColors.TextPrimary else VersyxColors.Hairline),
                        modifier = Modifier
                            .weight(1f)
                            .clickable { activeTab = idx },
                    ) {
                        Text(
                            text = title,
                            style = MaterialTheme.typography.labelMedium,
                            color = if (sel) VersyxColors.TextPrimary else VersyxColors.TextMuted,
                            modifier = Modifier.padding(vertical = 10.dp, horizontal = 12.dp),
                        )
                    }
                }
            }

            if (activeTab == 0) {
                Text(
                    text = "Your saved access tokens, passwords, and SSH keys are stored securely on this device.",
                    style = MaterialTheme.typography.bodySmall,
                    color = VersyxColors.TextMuted,
                )

                Row(verticalAlignment = Alignment.CenterVertically) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text("Require Biometric / Device PIN Lock", style = MaterialTheme.typography.bodyMedium, color = VersyxColors.TextPrimary)
                        Text(
                            text = if (biometricAvailable) "Strong biometrics or lockscreen credential" else "Configure device biometrics/PIN in Android Settings",
                            style = MaterialTheme.typography.bodySmall,
                            color = VersyxColors.TextMuted,
                        )
                    }
                    Switch(
                        checked = biometricEnabled,
                        enabled = biometricAvailable || biometricEnabled,
                        onCheckedChange = { biometricEnabled = it },
                        colors = SwitchDefaults.colors(checkedTrackColor = VersyxColors.AccentLive),
                    )
                }

                if (biometricEnabled) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text("Lock when app enters background", style = MaterialTheme.typography.bodyMedium, color = VersyxColors.TextPrimary, modifier = Modifier.weight(1f))
                        Switch(
                            checked = lockOnBackground,
                            onCheckedChange = { lockOnBackground = it },
                            colors = SwitchDefaults.colors(checkedTrackColor = VersyxColors.AccentLive),
                        )
                    }
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(
                            L10n.string("mobile.vault.disconnect_on_lock", "Disconnect active session"),
                            style = MaterialTheme.typography.bodyMedium,
                            color = VersyxColors.TextPrimary,
                            modifier = Modifier.weight(1f),
                        )
                        Switch(
                            checked = disconnectOnLock,
                            onCheckedChange = { disconnectOnLock = it },
                            colors = SwitchDefaults.colors(checkedTrackColor = VersyxColors.AccentLive),
                        )
                    }
                    Text(
                        L10n.string("mobile.vault.auto_lock", "Auto-lock"),
                        style = MaterialTheme.typography.bodySmall,
                        color = VersyxColors.TextSecondary,
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        listOf(0 to "Never", 1 to "1m", 5 to "5m", 15 to "15m").forEach { (mins, label) ->
                            val sel = autoLockMinutes == mins
                            Surface(
                                shape = RoundedCornerShape(VersyxRadius.Control),
                                color = if (sel) VersyxColors.Active else VersyxColors.Card,
                                border = BorderStroke(1.dp, if (sel) VersyxColors.HairlineStrong else VersyxColors.Hairline),
                                modifier = Modifier
                                    .weight(1f)
                                    .clickable { autoLockMinutes = mins },
                            ) {
                                Text(
                                    text = label,
                                    style = MaterialTheme.typography.labelMedium,
                                    color = if (sel) VersyxColors.TextPrimary else VersyxColors.TextMuted,
                                    modifier = Modifier.padding(vertical = 8.dp, horizontal = 8.dp),
                                )
                            }
                        }
                    }
                }

                OutlinedButton(
                    onClick = {
                        onSaveLockSettings(biometricEnabled, lockOnBackground, disconnectOnLock, autoLockMinutes)
                    },
                    modifier = Modifier.fillMaxWidth(),
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    border = BorderStroke(1.dp, VersyxColors.TextPrimary),
                    colors = ButtonDefaults.outlinedButtonColors(
                        containerColor = VersyxColors.Active,
                        contentColor = VersyxColors.TextPrimary,
                    ),
                ) {
                    Text(L10n.string("common.save", "Save"))
                }
            } else {
                // Export backup
                Text(
                    L10n.string("mobile.backup.section_export", "Export backup").uppercase(),
                    style = VersyxMonoStyles.MicroBadge,
                    color = VersyxColors.TextMuted,
                )
                Text(
                    text = L10n.string(
                        "mobile.backup.export_footer",
                        "Create a secure, password-protected backup that you can restore on another device.",
                    ),
                    style = MaterialTheme.typography.bodySmall,
                    color = VersyxColors.TextMuted,
                )
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        L10n.string("mobile.backup.include_secrets", "Include saved passwords and keys"),
                        style = MaterialTheme.typography.bodySmall,
                        color = VersyxColors.TextPrimary,
                        modifier = Modifier.weight(1f),
                    )
                    Switch(
                        checked = exportIncludeSecrets,
                        onCheckedChange = { exportIncludeSecrets = it },
                        colors = SwitchDefaults.colors(checkedTrackColor = VersyxColors.AccentLive),
                    )
                }
                OutlinedTextField(
                    value = exportPassphrase,
                    onValueChange = { exportPassphrase = it },
                    singleLine = true,
                    visualTransformation = PasswordVisualTransformation(),
                    placeholder = {
                        Text(
                            L10n.string("mobile.backup.min_chars", "Min 10 characters"),
                            color = VersyxColors.TextDisabled,
                        )
                    },
                    modifier = Modifier.fillMaxWidth(),
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    colors = OutlinedTextFieldDefaults.colors(
                        focusedBorderColor = VersyxColors.HairlineStrong,
                        unfocusedBorderColor = VersyxColors.Hairline,
                        focusedContainerColor = VersyxColors.Input,
                        unfocusedContainerColor = VersyxColors.Input,
                        focusedTextColor = VersyxColors.TextPrimary,
                        unfocusedTextColor = VersyxColors.TextPrimary,
                    ),
                )
                OutlinedButton(
                    onClick = { onRequestExportBackup(exportIncludeSecrets, exportPassphrase) },
                    enabled = exportPassphrase.length >= 10,
                    modifier = Modifier.fillMaxWidth(),
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    border = BorderStroke(1.dp, VersyxColors.HairlineStrong),
                    colors = ButtonDefaults.outlinedButtonColors(
                        containerColor = VersyxColors.Elevated,
                        contentColor = VersyxColors.TextPrimary,
                    ),
                ) {
                    Icon(Icons.Outlined.Download, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(modifier = Modifier.width(6.dp))
                    Text(L10n.string("mobile.backup.create_backup", "Create Backup"))
                }

                HorizontalDivider(color = VersyxColors.Hairline, thickness = 1.dp)

                // Import backup with preview
                Text(
                    L10n.string("mobile.backup.section_import", "Import backup").uppercase(),
                    style = VersyxMonoStyles.MicroBadge,
                    color = VersyxColors.TextMuted,
                )
                Text(
                    text = L10n.string(
                        "mobile.backup.import_footer",
                        "Restore your connections and settings from a VersyxDesk backup. You’ll be able to review everything before importing.",
                    ),
                    style = MaterialTheme.typography.bodySmall,
                    color = VersyxColors.TextMuted,
                )
                OutlinedTextField(
                    value = importPassphrase,
                    onValueChange = { importPassphrase = it },
                    singleLine = true,
                    visualTransformation = PasswordVisualTransformation(),
                    placeholder = { Text(L10n.string("common.password", "Password"), color = VersyxColors.TextDisabled) },
                    modifier = Modifier.fillMaxWidth(),
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    colors = OutlinedTextFieldDefaults.colors(
                        focusedBorderColor = VersyxColors.HairlineStrong,
                        unfocusedBorderColor = VersyxColors.Hairline,
                        focusedContainerColor = VersyxColors.Input,
                        unfocusedContainerColor = VersyxColors.Input,
                        focusedTextColor = VersyxColors.TextPrimary,
                        unfocusedTextColor = VersyxColors.TextPrimary,
                    ),
                )
                OutlinedButton(
                    onClick = { onRequestPickImportBackup(importPassphrase) },
                    enabled = importPassphrase.isNotEmpty(),
                    modifier = Modifier.fillMaxWidth(),
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    border = BorderStroke(1.dp, VersyxColors.HairlineStrong),
                    colors = ButtonDefaults.outlinedButtonColors(
                        containerColor = VersyxColors.Elevated,
                        contentColor = VersyxColors.TextPrimary,
                    ),
                ) {
                    Icon(Icons.Outlined.UploadFile, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(modifier = Modifier.width(6.dp))
                    Text(L10n.string("mobile.backup.choose_file", "Choose File…"))
                }

                if (backupPreview != null) {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(VersyxColors.Card, RoundedCornerShape(VersyxRadius.Card))
                            .padding(12.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        Text("Backup Preview", style = MaterialTheme.typography.titleSmall, color = VersyxColors.AccentLive)
                        Text(
                            text = "Created ${backupPreview.createdAt}",
                            style = VersyxMonoStyles.MicroBadge,
                            color = VersyxColors.TextMuted,
                        )
                        Text(
                            text = "${backupPreview.hostsCount} PCs · ${backupPreview.hostsWithSecrets} with saved credentials · ${backupPreview.keyDeck.size} shortcuts",
                            style = MaterialTheme.typography.bodySmall,
                            color = VersyxColors.TextPrimary,
                        )
                        if (backupPreview.skippedSandboxHosts > 0) {
                            val entryWord = if (backupPreview.skippedSandboxHosts == 1) "entry" else "entries"
                            Text(
                                text = "Skipped ${backupPreview.skippedSandboxHosts} Windows-only sandbox $entryWord.",
                                style = MaterialTheme.typography.bodySmall,
                                color = VersyxColors.TextMuted,
                            )
                        }
                        Spacer(modifier = Modifier.height(4.dp))
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            OutlinedButton(
                                onClick = { onConfirmApplyBackup(BackupRestoreMode.MERGE) },
                                modifier = Modifier.weight(1f),
                                shape = RoundedCornerShape(VersyxRadius.Control),
                                border = BorderStroke(1.dp, VersyxColors.TextPrimary),
                                colors = ButtonDefaults.outlinedButtonColors(
                                    containerColor = VersyxColors.Active,
                                    contentColor = VersyxColors.TextPrimary,
                                ),
                            ) {
                                Text(L10n.string("mobile.backup.mode_merge", "Merge"))
                            }
                            OutlinedButton(
                                onClick = { onConfirmApplyBackup(BackupRestoreMode.REPLACE) },
                                modifier = Modifier.weight(1f),
                                shape = RoundedCornerShape(VersyxRadius.Control),
                                border = BorderStroke(1.dp, VersyxColors.AccentWarning),
                                colors = ButtonDefaults.outlinedButtonColors(
                                    containerColor = VersyxColors.Elevated,
                                    contentColor = VersyxColors.AccentWarning,
                                ),
                            ) {
                                Text(L10n.string("mobile.backup.mode_replace", "Replace"))
                            }
                        }
                    }
                }
            }
        }
    }
}
