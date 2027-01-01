package digital.versyx.versyxdesk.ui.missioncontrol

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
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
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.FolderOpen
import androidx.compose.material.icons.outlined.Lan
import androidx.compose.material.icons.outlined.QrCodeScanner
import androidx.compose.material.icons.outlined.Visibility
import androidx.compose.material.icons.outlined.VisibilityOff
import androidx.compose.material.icons.outlined.VpnKey
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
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
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.SecureFlagPolicy
import digital.versyx.versyxdesk.core.DiscoveredTarget
import digital.versyx.versyxdesk.core.L10n
import digital.versyx.versyxdesk.core.ParsedHostPairing
import digital.versyx.versyxdesk.core.RdpSecurityMode
import digital.versyx.versyxdesk.core.SavedSshTunnel
import digital.versyx.versyxdesk.core.SavedTarget
import digital.versyx.versyxdesk.core.SshAuthMode
import digital.versyx.versyxdesk.core.SshProbeResult
import digital.versyx.versyxdesk.core.TargetProtocol
import digital.versyx.versyxdesk.core.TransportMode
import digital.versyx.versyxdesk.discovery.LocalTailscaleStatus
import digital.versyx.versyxdesk.ui.theme.VersyxColors
import digital.versyx.versyxdesk.ui.theme.VersyxMonoStyles
import digital.versyx.versyxdesk.ui.theme.VersyxRadius
import java.util.UUID

@Composable
fun AddEditTargetSheet(
    editingTarget: SavedTarget?,
    pairingPrefill: ParsedHostPairing?,
    discoveredLanHosts: List<DiscoveredTarget>,
    tailscaleStatus: LocalTailscaleStatus,
    sshProbing: Boolean,
    onDismiss: () -> Unit,
    onSave: (SavedTarget) -> Unit,
    onOpenQrScanner: () -> Unit,
    onPickSshPemFile: ((String) -> Unit) -> Unit,
    onProbeSshHostKey: (jumpHost: String, jumpPort: Int, onResult: (Result<SshProbeResult>) -> Unit) -> Unit,
) {
    val seed = remember(editingTarget, pairingPrefill) {
        editingTarget ?: pairingPrefill?.let { MissionControlViewModel.targetFromPairing(it) }
    }

    var protocol by remember(seed) { mutableStateOf(seed?.protocol ?: TargetProtocol.NATIVE) }
    var name by remember(seed) { mutableStateOf(seed?.name.orEmpty()) }
    var hostname by remember(seed) { mutableStateOf(seed?.hostname.orEmpty()) }
    var portText by remember(seed) { mutableStateOf((seed?.port ?: protocol.defaultPort()).toString()) }
    var username by remember(seed) { mutableStateOf(seed?.username.orEmpty()) }
    var password by remember(seed) { mutableStateOf(seed?.password.orEmpty()) }
    var revealPassword by remember { mutableStateOf(false) }
    var domain by remember(seed) { mutableStateOf(seed?.domain.orEmpty()) }
    var rdpSecurity by remember(seed) { mutableStateOf(seed?.rdpSecurity ?: RdpSecurityMode.ANY) }
    var ignoreCert by remember(seed) { mutableStateOf(seed?.ignoreCert ?: false) }
    var pinnedCertSha256 by remember(seed) { mutableStateOf(seed?.pinnedCertSha256.orEmpty()) }
    var transportMode by remember(seed) { mutableStateOf(seed?.transportMode ?: TransportMode.AUTO) }
    var macAddress by remember(seed) { mutableStateOf(seed?.macAddress.orEmpty()) }
    var wolBroadcast by remember(seed) { mutableStateOf(seed?.wolBroadcast.orEmpty()) }
    var tagsCsv by remember(seed) { mutableStateOf(seed?.tags?.joinToString(", ").orEmpty()) }
    var enableAudio by remember(seed) { mutableStateOf(seed?.enableAudio ?: true) }

    // Collapsible SSH Jump Host state
    val initialSshJumpHost = remember(seed) { seed?.sshTunnel?.jumpHost.orEmpty().trim() }
    var sshEnabled by remember(seed) { mutableStateOf(seed?.sshTunnel?.enabled ?: false) }
    var sshJumpHost by remember(seed) { mutableStateOf(initialSshJumpHost) }
    var sshJumpPortText by remember(seed) { mutableStateOf((seed?.sshTunnel?.jumpPort ?: 22).toString()) }
    var sshUsername by remember(seed) { mutableStateOf(seed?.sshTunnel?.username.orEmpty()) }
    var sshAuthMethod by remember(seed) { mutableStateOf(seed?.sshTunnel?.authMethod ?: SshAuthMode.PRIVATE_KEY) }
    var sshPrivateKeyPem by remember(seed) { mutableStateOf(seed?.sshTunnel?.privateKeyPem.orEmpty()) }
    var sshKeyPassphrase by remember(seed) { mutableStateOf(seed?.sshTunnel?.keyPassphrase.orEmpty()) }
    var sshPassword by remember(seed) { mutableStateOf(seed?.sshTunnel?.password.orEmpty()) }
    var sshPinnedHostKey by remember(seed) { mutableStateOf(seed?.sshTunnel?.pinnedHostKeySha256.orEmpty()) }
    var sshCredentialsClearedForHostChange by remember(seed) { mutableStateOf(false) }
    var sshProbeNotice by remember { mutableStateOf<String?>(null) }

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
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = if (editingTarget != null) "Edit Windows PC" else "Add Windows PC",
                    style = MaterialTheme.typography.headlineSmall,
                    color = VersyxColors.TextPrimary,
                    modifier = Modifier.weight(1f),
                )
                OutlinedButton(
                    onClick = onOpenQrScanner,
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    border = BorderStroke(1.dp, VersyxColors.HairlineStrong),
                    colors = ButtonDefaults.outlinedButtonColors(
                        containerColor = VersyxColors.Elevated,
                        contentColor = VersyxColors.TextPrimary,
                    ),
                ) {
                    Icon(Icons.Outlined.QrCodeScanner, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(modifier = Modifier.width(6.dp))
                    Text(L10n.string("mobile.qr.scan_qr", "Scan QR"), style = MaterialTheme.typography.labelMedium)
                }
            }

            // Advisory pairing badge & expired-token warning
            if (pairingPrefill != null) {
                val isExpired = pairingPrefill.isExpired()
                Surface(
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    color = if (isExpired) Color(0xFF2A1212) else VersyxColors.Elevated,
                    border = BorderStroke(
                        1.dp,
                        if (isExpired) VersyxColors.AccentError else VersyxColors.AccentWarning,
                    ),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Row(
                        modifier = Modifier.padding(10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(
                            imageVector = Icons.Outlined.WarningAmber,
                            contentDescription = null,
                            tint = if (isExpired) VersyxColors.AccentError else VersyxColors.AccentWarning,
                            modifier = Modifier.size(18.dp),
                        )
                        Spacer(modifier = Modifier.width(8.dp))
                        val roleLabel = pairingPrefill.role?.displayLabel() ?: "Scoped"
                        Text(
                            text = if (isExpired) {
                                "This guest link has expired ($roleLabel). Ask the PC owner for a new QR code."
                            } else {
                                "Pairing link loaded ($roleLabel access) with a verified fingerprint."
                            },
                            style = MaterialTheme.typography.bodySmall,
                            color = if (isExpired) VersyxColors.AccentError else VersyxColors.TextPrimary,
                        )
                    }
                }
            }

            // LAN mDNS + Tailscale zero-typing discovery strip
            if (discoveredLanHosts.isNotEmpty() || tailscaleStatus.active) {
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Icon(
                            imageVector = Icons.Outlined.Lan,
                            contentDescription = null,
                            tint = VersyxColors.TextMuted,
                            modifier = Modifier.size(14.dp),
                        )
                        Spacer(modifier = Modifier.width(6.dp))
                        Text(
                            text = L10n.string("mobile.editor.nearby_header", "Nearby computers").uppercase(),
                            style = VersyxMonoStyles.MicroBadge,
                            color = VersyxColors.TextMuted,
                        )
                    }
                    Row(
                        modifier = Modifier.horizontalScroll(rememberScrollState()),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        discoveredLanHosts.forEach { host ->
                            Surface(
                                shape = RoundedCornerShape(VersyxRadius.Control),
                                color = VersyxColors.Elevated,
                                border = BorderStroke(1.dp, VersyxColors.Hairline),
                                modifier = Modifier.clickable {
                                    protocol = TargetProtocol.NATIVE
                                    name = host.name
                                    hostname = host.ip
                                    portText = host.port.toString()
                                },
                            ) {
                                Column(modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp)) {
                                    Text(host.name, style = MaterialTheme.typography.labelMedium, color = VersyxColors.TextPrimary)
                                    Text("${host.ip}:${host.port}", style = VersyxMonoStyles.MicroBadge, color = VersyxColors.AccentLive)
                                }
                            }
                        }
                        if (tailscaleStatus.active) {
                            Surface(
                                shape = RoundedCornerShape(VersyxRadius.Control),
                                color = VersyxColors.Elevated,
                                border = BorderStroke(1.dp, VersyxColors.AccentInfo.copy(alpha = 0.5f)),
                                modifier = Modifier.clickable {
                                    if (hostname.isBlank()) hostname = "100."
                                },
                            ) {
                                Column(modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp)) {
                                    Text("Tailscale Preset", style = MaterialTheme.typography.labelMedium, color = VersyxColors.AccentInfo)
                                    Text(
                                        text = tailscaleStatus.localIp?.let { "Local $it" } ?: "100.x.y.z",
                                        style = VersyxMonoStyles.MicroBadge,
                                        color = VersyxColors.TextMuted,
                                    )
                                }
                            }
                        }
                    }
                }
            }

            // Protocol segmented selector
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                TargetProtocol.entries.forEach { p ->
                    val selected = protocol == p
                    Surface(
                        shape = RoundedCornerShape(VersyxRadius.Control),
                        color = if (selected) VersyxColors.Active else VersyxColors.Card,
                        border = BorderStroke(
                            1.dp,
                            if (selected) VersyxColors.TextPrimary else VersyxColors.Hairline,
                        ),
                        modifier = Modifier
                            .weight(1f)
                            .clickable {
                                val oldDefault = protocol.defaultPort().toString()
                                protocol = p
                                if (portText.isBlank() || portText == oldDefault) {
                                    portText = p.defaultPort().toString()
                                }
                            }
                            .testTag("protocol_tab_${p.name}"),
                    ) {
                        Text(
                            text = when (p) {
                                TargetProtocol.NATIVE -> "Versyx Native"
                                TargetProtocol.RDP -> "Direct RDP"
                                TargetProtocol.VNC -> "Direct VNC"
                            },
                            style = MaterialTheme.typography.labelMedium,
                            color = if (selected) VersyxColors.TextPrimary else VersyxColors.TextMuted,
                            modifier = Modifier.padding(vertical = 10.dp, horizontal = 8.dp),
                        )
                    }
                }
            }

            VersyxInputField(
                label = L10n.string("mobile.editor.field_name", "Name"),
                value = name,
                onValueChange = { name = it },
                placeholder = L10n.string("mobile.editor.placeholder_workstation", "Workstation"),
            )

            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                VersyxInputField(
                    label = L10n.string("mobile.editor.field_address", "Address"),
                    value = hostname,
                    onValueChange = { hostname = it },
                    placeholder = "192.0.2.10 or 100.x.y.z",
                    modifier = Modifier.weight(2.2f),
                )
                VersyxInputField(
                    label = L10n.string("mobile.editor.field_port", "Port"),
                    value = portText,
                    onValueChange = { portText = it.filter(Char::isDigit) },
                    placeholder = protocol.defaultPort().toString(),
                    keyboardType = KeyboardType.Number,
                    modifier = Modifier.weight(1f),
                )
            }

            if (protocol == TargetProtocol.RDP) {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    VersyxInputField(
                        label = L10n.string("mobile.editor.field_username", "Username"),
                        value = username,
                        onValueChange = { username = it },
                        modifier = Modifier.weight(1.4f),
                    )
                    VersyxInputField(
                        label = L10n.string("mobile.editor.field_domain", "Domain"),
                        value = domain,
                        onValueChange = { domain = it },
                        placeholder = L10n.string("mobile.common.optional", "Optional"),
                        modifier = Modifier.weight(1f),
                    )
                }
            }

            VersyxInputField(
                label = when (protocol) {
                    TargetProtocol.NATIVE -> L10n.string("mobile.editor.field_access_token", "Access token")
                    TargetProtocol.RDP -> L10n.string("common.password", "Password")
                    TargetProtocol.VNC -> L10n.string("common.password", "Password")
                },
                value = password,
                onValueChange = { password = it },
                isSecret = !revealPassword,
                trailingIcon = {
                    IconButton(onClick = { revealPassword = !revealPassword }) {
                        Icon(
                            imageVector = if (revealPassword) Icons.Outlined.VisibilityOff else Icons.Outlined.Visibility,
                            contentDescription = "Toggle secret visibility",
                            tint = VersyxColors.TextMuted,
                            modifier = Modifier.size(18.dp),
                        )
                    }
                },
            )

            if (protocol == TargetProtocol.NATIVE) {
                VersyxInputField(
                    label = "Certificate Fingerprint (optional)",
                    value = pinnedCertSha256,
                    onValueChange = { pinnedCertSha256 = it },
                    placeholder = "Filled automatically from QR code",
                )
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    TransportMode.entries.forEach { tm ->
                        val sel = transportMode == tm
                        Surface(
                            shape = RoundedCornerShape(VersyxRadius.Control),
                            color = if (sel) VersyxColors.Active else VersyxColors.Card,
                            border = BorderStroke(1.dp, if (sel) VersyxColors.HairlineStrong else VersyxColors.Hairline),
                            modifier = Modifier
                                .weight(1f)
                                .clickable { transportMode = tm },
                        ) {
                            Text(
                                text = when (tm) {
                                    TransportMode.AUTO -> "Auto QUIC"
                                    TransportMode.QUIC -> "QUIC Only"
                                    TransportMode.TCP -> "TCP Only"
                                },
                                style = MaterialTheme.typography.labelMedium,
                                color = if (sel) VersyxColors.TextPrimary else VersyxColors.TextMuted,
                                modifier = Modifier.padding(vertical = 8.dp, horizontal = 8.dp),
                            )
                        }
                    }
                }
            }

            if (protocol == TargetProtocol.RDP) {
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    RdpSecurityMode.entries.forEach { sec ->
                        val sel = rdpSecurity == sec
                        Surface(
                            shape = RoundedCornerShape(VersyxRadius.Control),
                            color = if (sel) VersyxColors.Active else VersyxColors.Card,
                            border = BorderStroke(1.dp, if (sel) VersyxColors.HairlineStrong else VersyxColors.Hairline),
                            modifier = Modifier
                                .weight(1f)
                                .clickable { rdpSecurity = sec },
                        ) {
                            Text(
                                text = sec.name,
                                style = MaterialTheme.typography.labelMedium,
                                color = if (sel) VersyxColors.TextPrimary else VersyxColors.TextMuted,
                                modifier = Modifier.padding(vertical = 8.dp, horizontal = 8.dp),
                            )
                        }
                    }
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("Allow untrusted RDP certificate", style = MaterialTheme.typography.bodySmall, color = VersyxColors.TextSecondary, modifier = Modifier.weight(1f))
                    Switch(
                        checked = ignoreCert,
                        onCheckedChange = { ignoreCert = it },
                        colors = SwitchDefaults.colors(checkedTrackColor = VersyxColors.AccentLive),
                    )
                }
            }

            // Tags & Wake-on-LAN
            VersyxInputField(
                label = "Tags (comma-separated)",
                value = tagsCsv,
                onValueChange = { tagsCsv = it },
                placeholder = "work, studio, gpu",
            )
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                VersyxInputField(
                    label = "Wake-on-LAN MAC",
                    value = macAddress,
                    onValueChange = { macAddress = it },
                    placeholder = "AA:BB:CC:DD:EE:FF",
                    modifier = Modifier.weight(1.3f),
                )
                VersyxInputField(
                    label = "Broadcast IP",
                    value = wolBroadcast,
                    onValueChange = { wolBroadcast = it },
                    placeholder = "Optional",
                    modifier = Modifier.weight(1f),
                )
            }

            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text("Enable remote audio streaming", style = MaterialTheme.typography.bodyMedium, color = VersyxColors.TextPrimary, modifier = Modifier.weight(1f))
                Switch(
                    checked = enableAudio,
                    onCheckedChange = { enableAudio = it },
                    colors = SwitchDefaults.colors(checkedTrackColor = VersyxColors.AccentLive),
                )
            }

            // Collapsible SSH Jump Host / Bastion section
            HorizontalDivider(color = VersyxColors.Hairline, thickness = 1.dp)
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("ssh_jump_toggle_row"),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(Icons.Outlined.VpnKey, contentDescription = null, tint = VersyxColors.TextSecondary, modifier = Modifier.size(18.dp))
                Spacer(modifier = Modifier.width(8.dp))
                Text(
                    text = "SSH Jump Host / Bastion Tunnel",
                    style = MaterialTheme.typography.titleSmall,
                    color = VersyxColors.TextPrimary,
                    modifier = Modifier.weight(1f),
                )
                Switch(
                    checked = sshEnabled,
                    onCheckedChange = { sshEnabled = it },
                    modifier = Modifier.testTag("ssh_jump_switch"),
                    colors = SwitchDefaults.colors(checkedTrackColor = VersyxColors.AccentLive),
                )
            }

            if (sshEnabled) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(VersyxColors.Card, RoundedCornerShape(VersyxRadius.Card))
                        .padding(12.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        VersyxInputField(
                            label = L10n.string("mobile.editor.field_jump_host", "Jump host"),
                            value = sshJumpHost,
                            onValueChange = { updated ->
                                sshJumpHost = updated
                                // Never carry over saved SSH credentials or pinned host key when repointing bastion.
                                if (initialSshJumpHost.isNotEmpty() &&
                                    !sshCredentialsClearedForHostChange &&
                                    updated.trim() != initialSshJumpHost
                                ) {
                                    sshCredentialsClearedForHostChange = true
                                    sshPrivateKeyPem = ""
                                    sshKeyPassphrase = ""
                                    sshPassword = ""
                                    sshPinnedHostKey = ""
                                    sshProbeNotice = "Jump host changed — re-enter credentials and verify the server key."
                                }
                            },
                            placeholder = "bastion.example.net",
                            modifier = Modifier.weight(2.2f),
                        )
                        VersyxInputField(
                            label = L10n.string("mobile.editor.field_ssh_port", "SSH port"),
                            value = sshJumpPortText,
                            onValueChange = { sshJumpPortText = it.filter(Char::isDigit) },
                            keyboardType = KeyboardType.Number,
                            modifier = Modifier.weight(1f),
                        )
                    }
                    VersyxInputField(
                        label = L10n.string("mobile.editor.field_username", "Username"),
                        value = sshUsername,
                        onValueChange = { sshUsername = it },
                    )

                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        SshAuthMode.entries.forEach { mode ->
                            val sel = sshAuthMethod == mode
                            Surface(
                                shape = RoundedCornerShape(VersyxRadius.Control),
                                color = if (sel) VersyxColors.Active else VersyxColors.Surface,
                                border = BorderStroke(1.dp, if (sel) VersyxColors.HairlineStrong else VersyxColors.Hairline),
                                modifier = Modifier
                                    .weight(1f)
                                    .clickable { sshAuthMethod = mode },
                            ) {
                                Text(
                                    text = if (mode == SshAuthMode.PRIVATE_KEY) {
                                        L10n.string("mobile.editor.field_private_key", "Private key")
                                    } else {
                                        L10n.string("common.password", "Password")
                                    },
                                    style = MaterialTheme.typography.labelMedium,
                                    color = if (sel) VersyxColors.TextPrimary else VersyxColors.TextMuted,
                                    modifier = Modifier.padding(vertical = 8.dp, horizontal = 10.dp),
                                )
                            }
                        }
                    }

                    if (sshAuthMethod == SshAuthMode.PRIVATE_KEY) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = if (sshPrivateKeyPem.isBlank()) {
                                    L10n.string("mobile.editor.field_private_key", "Private key")
                                } else {
                                    L10n.string("mobile.editor.key_loaded", "Key loaded")
                                },
                                style = MaterialTheme.typography.bodySmall,
                                color = if (sshPrivateKeyPem.isBlank()) VersyxColors.TextMuted else VersyxColors.AccentLive,
                                modifier = Modifier.weight(1f),
                            )
                            OutlinedButton(
                                onClick = { onPickSshPemFile { pem -> sshPrivateKeyPem = pem } },
                                shape = RoundedCornerShape(VersyxRadius.Control),
                                border = BorderStroke(1.dp, VersyxColors.HairlineStrong),
                            ) {
                                Icon(Icons.Outlined.FolderOpen, contentDescription = null, modifier = Modifier.size(16.dp))
                                Spacer(modifier = Modifier.width(6.dp))
                                Text(
                                    L10n.string("mobile.editor.import_file", "Import file…"),
                                    style = MaterialTheme.typography.labelMedium,
                                )
                            }
                        }
                        VersyxInputField(
                            label = L10n.string("mobile.editor.field_key_passphrase", "Key passphrase"),
                            value = sshKeyPassphrase,
                            onValueChange = { sshKeyPassphrase = it },
                            isSecret = true,
                        )
                    } else {
                        VersyxInputField(
                            label = L10n.string("mobile.editor.field_ssh_password", "SSH password"),
                            value = sshPassword,
                            onValueChange = { sshPassword = it },
                            isSecret = true,
                        )
                    }

                    VersyxInputField(
                        label = L10n.string("mobile.editor.field_server_fingerprint", "Server fingerprint"),
                        value = sshPinnedHostKey,
                        onValueChange = { sshPinnedHostKey = it },
                        placeholder = "SHA256:…",
                    )

                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        OutlinedButton(
                            onClick = {
                                val port = sshJumpPortText.toIntOrNull()?.coerceIn(1, 65535) ?: 22
                                onProbeSshHostKey(sshJumpHost, port) { res ->
                                    res.onSuccess { probe ->
                                        sshPinnedHostKey = probe.fingerprintSha256
                                        sshProbeNotice = "Pinned ${probe.algorithm} host key."
                                    }.onFailure { err ->
                                        sshProbeNotice = err.message ?: "Host key probe failed."
                                    }
                                }
                            },
                            enabled = sshJumpHost.isNotBlank() && !sshProbing,
                            shape = RoundedCornerShape(VersyxRadius.Control),
                            border = BorderStroke(1.dp, VersyxColors.HairlineStrong),
                        ) {
                            if (sshProbing) {
                                CircularProgressIndicator(modifier = Modifier.size(14.dp), strokeWidth = 2.dp, color = VersyxColors.TextPrimary)
                                Spacer(modifier = Modifier.width(6.dp))
                            }
                            Text("Probe & Pin", style = MaterialTheme.typography.labelMedium)
                        }
                        sshProbeNotice?.let { notice ->
                            Text(notice, style = MaterialTheme.typography.bodySmall, color = VersyxColors.TextSecondary)
                        }
                    }
                }
            }

            Spacer(modifier = Modifier.height(6.dp))

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                OutlinedButton(
                    onClick = onDismiss,
                    modifier = Modifier.weight(1f),
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    border = BorderStroke(1.dp, VersyxColors.Hairline),
                    colors = ButtonDefaults.outlinedButtonColors(contentColor = VersyxColors.TextSecondary),
                ) {
                    Text("Cancel")
                }
                OutlinedButton(
                    onClick = {
                        val port = portText.toIntOrNull()?.coerceIn(1, 65535) ?: protocol.defaultPort()
                        val sshTunnel = if (sshEnabled) {
                            SavedSshTunnel(
                                enabled = true,
                                jumpHost = sshJumpHost.trim(),
                                jumpPort = sshJumpPortText.toIntOrNull()?.coerceIn(1, 65535) ?: 22,
                                username = sshUsername.trim(),
                                authMethod = sshAuthMethod,
                                privateKeyPem = sshPrivateKeyPem.ifBlank { null },
                                keyPassphrase = sshKeyPassphrase.ifBlank { null },
                                password = sshPassword.ifBlank { null },
                                pinnedHostKeySha256 = sshPinnedHostKey.trim().ifBlank { null },
                                useKnownHosts = false,
                            )
                        } else {
                            null
                        }
                        onSave(
                            SavedTarget(
                                id = editingTarget?.id ?: UUID.randomUUID().toString(),
                                name = name.trim().ifBlank { hostname.trim() },
                                description = editingTarget?.description,
                                protocol = protocol,
                                hostname = hostname.trim(),
                                port = port,
                                username = username.trim().ifBlank { null },
                                password = password.ifBlank { null },
                                domain = domain.trim().ifBlank { null },
                                rdpSecurity = rdpSecurity,
                                ignoreCert = ignoreCert,
                                pinnedCertSha256 = pinnedCertSha256.trim().ifBlank { null },
                                transportMode = transportMode,
                                macAddress = macAddress.trim().ifBlank { null },
                                wolBroadcast = wolBroadcast.trim().ifBlank { null },
                                width = editingTarget?.width ?: 1920,
                                height = editingTarget?.height ?: 1080,
                                dpi = editingTarget?.dpi ?: 96,
                                enableAudio = enableAudio,
                                sshTunnel = sshTunnel,
                                tags = tagsCsv.split(',').map { it.trim() }.filter { it.isNotEmpty() },
                                advisoryRole = seed?.advisoryRole,
                                advisoryExpiresAtUnix = seed?.advisoryExpiresAtUnix,
                                createdAtIso = editingTarget?.createdAtIso,
                                updatedAtIso = editingTarget?.updatedAtIso,
                            ),
                        )
                    },
                    enabled = hostname.isNotBlank(),
                    modifier = Modifier
                        .weight(1.4f)
                        .testTag("save_target_btn"),
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    border = BorderStroke(1.dp, VersyxColors.TextPrimary),
                    colors = ButtonDefaults.outlinedButtonColors(
                        containerColor = VersyxColors.Active,
                        contentColor = VersyxColors.TextPrimary,
                    ),
                ) {
                    Text(if (editingTarget != null) "Save Changes" else "Save PC")
                }
            }
        }
    }
}

@Composable
private fun VersyxInputField(
    label: String,
    value: String,
    onValueChange: (String) -> Unit,
    modifier: Modifier = Modifier,
    placeholder: String = "",
    isSecret: Boolean = false,
    keyboardType: KeyboardType = KeyboardType.Text,
    trailingIcon: @Composable (() -> Unit)? = null,
) {
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(
            text = label,
            style = MaterialTheme.typography.bodySmall,
            color = VersyxColors.TextSecondary,
        )
        OutlinedTextField(
            value = value,
            onValueChange = onValueChange,
            modifier = Modifier.fillMaxWidth(),
            singleLine = true,
            placeholder = if (placeholder.isNotEmpty()) {
                { Text(placeholder, color = VersyxColors.TextDisabled, style = MaterialTheme.typography.bodySmall) }
            } else {
                null
            },
            visualTransformation = if (isSecret) PasswordVisualTransformation() else VisualTransformation.None,
            keyboardOptions = KeyboardOptions(keyboardType = keyboardType),
            trailingIcon = trailingIcon,
            shape = RoundedCornerShape(VersyxRadius.Control),
            colors = OutlinedTextFieldDefaults.colors(
                focusedBorderColor = VersyxColors.HairlineStrong,
                unfocusedBorderColor = VersyxColors.Hairline,
                focusedContainerColor = VersyxColors.Input,
                unfocusedContainerColor = VersyxColors.Input,
                focusedTextColor = VersyxColors.TextPrimary,
                unfocusedTextColor = VersyxColors.TextPrimary,
                cursorColor = VersyxColors.TextPrimary,
            ),
        )
    }
}
