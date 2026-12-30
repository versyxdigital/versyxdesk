package digital.versyx.versyxdesk.ui.missioncontrol

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Add
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.Computer
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.outlined.Language
import androidx.compose.material.icons.outlined.Lock
import androidx.compose.material.icons.outlined.PowerSettingsNew
import androidx.compose.material.icons.outlined.QrCodeScanner
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material.icons.outlined.Shield
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import digital.versyx.versyxdesk.core.HostReachabilityInfo
import digital.versyx.versyxdesk.core.HostReachabilityState
import digital.versyx.versyxdesk.core.L10n
import digital.versyx.versyxdesk.core.SavedTarget
import digital.versyx.versyxdesk.ui.theme.VersyxColors
import digital.versyx.versyxdesk.ui.theme.VersyxMonoStyles
import digital.versyx.versyxdesk.ui.theme.VersyxRadius

@Composable
fun MissionControlScreen(
    state: MissionControlUiState,
    onSearchChanged: (String) -> Unit,
    onSelectTag: (String?) -> Unit,
    onToggleGroupByTag: () -> Unit,
    onRefreshReachability: () -> Unit,
    onAddTarget: () -> Unit,
    onScanQr: () -> Unit,
    onOpenVault: () -> Unit,
    onLockVault: () -> Unit,
    onConnectTarget: (SavedTarget) -> Unit,
    onWakeTarget: (SavedTarget) -> Unit,
    onEditTarget: (SavedTarget) -> Unit,
    onDeleteTarget: (SavedTarget) -> Unit,
    onDismissBanner: () -> Unit,
    onOpenLanguagePicker: () -> Unit = {},
    modifier: Modifier = Modifier,
) {
    var pendingDeleteTarget by remember { mutableStateOf<SavedTarget?>(null) }

    pendingDeleteTarget?.let { victim ->
        AlertDialog(
            onDismissRequest = { pendingDeleteTarget = null },
            containerColor = VersyxColors.Surface,
            titleContentColor = VersyxColors.TextPrimary,
            textContentColor = VersyxColors.TextSecondary,
            shape = RoundedCornerShape(VersyxRadius.Card),
            title = { Text("Delete ${victim.name}?") },
            text = {
                Text(
                    text = if (victim.hasSecrets()) {
                        "This permanently removes ${victim.hostname}:${victim.port} along with its saved credentials and SSH keys from this device."
                    } else {
                        "Remove ${victim.hostname}:${victim.port} from Mission Control?"
                    },
                    style = MaterialTheme.typography.bodySmall,
                )
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        pendingDeleteTarget = null
                        onDeleteTarget(victim)
                    },
                ) {
                    Text("Delete", color = VersyxColors.AccentError)
                }
            },
            dismissButton = {
                TextButton(onClick = { pendingDeleteTarget = null }) {
                    Text("Cancel", color = VersyxColors.TextSecondary)
                }
            },
        )
    }

    Column(
        modifier = modifier
            .fillMaxSize()
            .background(VersyxColors.Stage)
            .statusBarsPadding(),
    ) {
        // Monochrome command top bar
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .background(VersyxColors.Surface)
                .padding(horizontal = 16.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = "VersyxDesk",
                    style = MaterialTheme.typography.headlineSmall,
                    color = VersyxColors.TextPrimary,
                )
                Text(
                    text = L10n.string("mobile.nav.mission_control", "Mission Control"),
                    style = MaterialTheme.typography.bodySmall,
                    color = VersyxColors.TextMuted,
                )
            }

            IconButton(
                onClick = onOpenLanguagePicker,
                modifier = Modifier.testTag("mc_language_btn"),
            ) {
                Icon(
                    imageVector = Icons.Outlined.Language,
                    contentDescription = L10n.string("mobile.nav.language", "Language"),
                    tint = VersyxColors.TextSecondary,
                )
            }
            IconButton(
                onClick = onRefreshReachability,
                modifier = Modifier.testTag("mc_refresh_btn"),
            ) {
                if (state.isProbingReachability) {
                    CircularProgressIndicator(
                        modifier = Modifier.size(18.dp),
                        strokeWidth = 2.dp,
                        color = VersyxColors.TextPrimary,
                    )
                } else {
                    Icon(
                        imageVector = Icons.Outlined.Refresh,
                        contentDescription = "Refresh status",
                        tint = VersyxColors.TextSecondary,
                    )
                }
            }
            IconButton(
                onClick = onScanQr,
                modifier = Modifier.testTag("mc_scan_qr_btn"),
            ) {
                Icon(
                    imageVector = Icons.Outlined.QrCodeScanner,
                    contentDescription = "Scan QR pairing code",
                    tint = VersyxColors.TextPrimary,
                )
            }
            IconButton(
                onClick = onOpenVault,
                modifier = Modifier.testTag("mc_vault_btn"),
            ) {
                Icon(
                    imageVector = Icons.Outlined.Shield,
                    contentDescription = "Security Vault and Backup",
                    tint = VersyxColors.TextPrimary,
                )
            }
            if (state.preferences.biometricLockEnabled) {
                IconButton(onClick = onLockVault) {
                    Icon(
                        imageVector = Icons.Outlined.Lock,
                        contentDescription = "Lock Vault now",
                        tint = VersyxColors.AccentWarning,
                    )
                }
            }
            IconButton(
                onClick = onAddTarget,
                modifier = Modifier.testTag("mc_add_target_btn"),
            ) {
                Icon(
                    imageVector = Icons.Outlined.Add,
                    contentDescription = "Add Windows PC",
                    tint = VersyxColors.TextPrimary,
                )
            }
        }
        HorizontalDivider(color = VersyxColors.Hairline, thickness = 1.dp)

        // Status / error banners
        val bannerText = state.errorBanner ?: state.statusBanner
        val isError = state.errorBanner != null
        if (bannerText != null) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(if (isError) Color(0xFF231111) else VersyxColors.Elevated)
                    .padding(horizontal = 16.dp, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = bannerText,
                    style = MaterialTheme.typography.bodySmall,
                    color = if (isError) VersyxColors.AccentError else VersyxColors.TextPrimary,
                    modifier = Modifier.weight(1f),
                )
                IconButton(onClick = onDismissBanner, modifier = Modifier.size(24.dp)) {
                    Icon(
                        imageVector = Icons.Outlined.Close,
                        contentDescription = "Dismiss",
                        tint = VersyxColors.TextMuted,
                        modifier = Modifier.size(16.dp),
                    )
                }
            }
            HorizontalDivider(color = VersyxColors.Hairline, thickness = 1.dp)
        }

        // Instant Search field
        OutlinedTextField(
            value = state.searchQuery,
            onValueChange = onSearchChanged,
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 12.dp)
                .testTag("mc_search_field"),
            placeholder = {
                Text(
                    text = L10n.string("state.ph.mc_search", "Search PCs, IPs, #tags…"),
                    color = VersyxColors.TextMuted,
                    style = MaterialTheme.typography.bodyMedium,
                )
            },
            leadingIcon = {
                Icon(
                    imageVector = Icons.Outlined.Search,
                    contentDescription = null,
                    tint = VersyxColors.TextMuted,
                    modifier = Modifier.size(18.dp),
                )
            },
            trailingIcon = {
                if (state.searchQuery.isNotEmpty()) {
                    IconButton(onClick = { onSearchChanged("") }) {
                        Icon(
                            imageVector = Icons.Outlined.Close,
                            contentDescription = "Clear search",
                            tint = VersyxColors.TextMuted,
                            modifier = Modifier.size(16.dp),
                        )
                    }
                }
            },
            singleLine = true,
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

        // Tag filter chip strip + Group by tag toggle
        if (state.distinctTags.isNotEmpty() || state.allTargets.isNotEmpty()) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState())
                    .padding(horizontal = 16.dp)
                    .padding(bottom = 10.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                FilterChipPill(
                    label = "All (${state.allTargets.size})",
                    selected = state.selectedTag == null,
                    onClick = { onSelectTag(null) },
                )
                state.distinctTags.forEach { (tag, count) ->
                    FilterChipPill(
                        label = "#$tag ($count)",
                        selected = state.selectedTag.equals(tag, ignoreCase = true),
                        onClick = { onSelectTag(tag) },
                    )
                }
                if (state.distinctTags.isNotEmpty()) {
                    FilterChipPill(
                        label = if (state.groupByTag) "Grouped" else L10n.string("launcher.targets.group_by_tag", "Group by tag"),
                        selected = state.groupByTag,
                        onClick = onToggleGroupByTag,
                    )
                }
            }
        }

        // Target list or empty onboarding state
        if (state.filteredTargets.isEmpty()) {
            EmptyMissionControlCard(
                hasAnyTargets = state.allTargets.isNotEmpty(),
                onAddTarget = onAddTarget,
                onScanQr = onScanQr,
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(16.dp),
            )
        } else {
            LazyColumn(
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(horizontal = 16.dp, vertical = 4.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                if (state.groupByTag) {
                    state.groupedTargets.forEach { (groupLabel, groupItems) ->
                        item(key = "hdr_$groupLabel") {
                            Text(
                                text = groupLabel.uppercase(),
                                style = VersyxMonoStyles.MicroBadge,
                                color = VersyxColors.TextMuted,
                                modifier = Modifier.padding(top = 6.dp, bottom = 2.dp),
                            )
                        }
                        items(groupItems, key = { it.id }) { target ->
                            TargetHostCard(
                                target = target,
                                reachability = state.reachabilityByHostId[target.id],
                                onConnect = { onConnectTarget(target) },
                                onWake = { onWakeTarget(target) },
                                onEdit = { onEditTarget(target) },
                                onDelete = { pendingDeleteTarget = target },
                            )
                        }
                    }
                } else {
                    items(state.filteredTargets, key = { it.id }) { target ->
                        TargetHostCard(
                            target = target,
                            reachability = state.reachabilityByHostId[target.id],
                            onConnect = { onConnectTarget(target) },
                            onWake = { onWakeTarget(target) },
                            onEdit = { onEditTarget(target) },
                            onDelete = { pendingDeleteTarget = target },
                        )
                    }
                }
                item { Spacer(modifier = Modifier.height(24.dp)) }
            }
        }
    }
}

@Composable
private fun FilterChipPill(
    label: String,
    selected: Boolean,
    onClick: () -> Unit,
) {
    Surface(
        shape = RoundedCornerShape(VersyxRadius.Control),
        color = if (selected) VersyxColors.Active else VersyxColors.Surface,
        border = BorderStroke(
            width = 1.dp,
            color = if (selected) VersyxColors.HairlineStrong else VersyxColors.Hairline,
        ),
        modifier = Modifier.clickable(onClick = onClick),
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelMedium,
            color = if (selected) VersyxColors.TextPrimary else VersyxColors.TextMuted,
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
        )
    }
}

@Composable
private fun TargetHostCard(
    target: SavedTarget,
    reachability: HostReachabilityInfo?,
    onConnect: () -> Unit,
    onWake: () -> Unit,
    onEdit: () -> Unit,
    onDelete: () -> Unit,
) {
    val dotColor = when (reachability?.state) {
        HostReachabilityState.ONLINE -> VersyxColors.AccentLive
        HostReachabilityState.SLEEPING -> VersyxColors.AccentWarning
        HostReachabilityState.OFFLINE -> VersyxColors.TextDisabled
        else -> VersyxColors.HairlineStrong
    }
    val hasWol = !target.macAddress.isNullOrBlank()
    val highlightWake = hasWol && reachability?.state == HostReachabilityState.SLEEPING

    Surface(
        shape = RoundedCornerShape(VersyxRadius.Card),
        color = VersyxColors.Card,
        border = BorderStroke(1.dp, VersyxColors.Hairline),
        modifier = Modifier
            .fillMaxWidth()
            .clickable(onClick = onConnect)
            .testTag("target_card_${target.id}"),
    ) {
        Column(modifier = Modifier.padding(14.dp)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(
                    modifier = Modifier
                        .size(8.dp)
                        .clip(CircleShape)
                        .background(dotColor),
                )
                Spacer(modifier = Modifier.width(8.dp))
                Text(
                    text = target.name,
                    style = MaterialTheme.typography.titleMedium,
                    color = VersyxColors.TextPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                MicroTagBadge(text = target.protocol.badgeLabel())
                if (target.sshTunnel?.enabled == true) {
                    Spacer(modifier = Modifier.width(6.dp))
                    MicroTagBadge(text = "SSH")
                }
                if (target.isTailscaleHost()) {
                    Spacer(modifier = Modifier.width(6.dp))
                    MicroTagBadge(text = "TS", tint = VersyxColors.AccentInfo)
                }
            }

            Spacer(modifier = Modifier.height(6.dp))

            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = "${target.hostname}:${target.port}",
                    style = VersyxMonoStyles.Endpoint,
                    color = VersyxColors.TextMuted,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                reachability?.latencyMs?.let { ms ->
                    Text(
                        text = "${ms} ms",
                        style = VersyxMonoStyles.Telemetry,
                        color = VersyxColors.AccentLive,
                    )
                }
            }

            if (target.advisoryRole != null || target.isAdvisoryExpired()) {
                Spacer(modifier = Modifier.height(6.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    target.advisoryRole?.let { role ->
                        MicroTagBadge(
                            text = role.displayLabel().uppercase(),
                            tint = if (role.name == "OWNER") VersyxColors.TextSecondary else VersyxColors.AccentWarning,
                        )
                    }
                    if (target.isAdvisoryExpired()) {
                        MicroTagBadge(text = "EXPIRED", tint = VersyxColors.AccentError)
                    }
                }
            }

            if (target.tags.isNotEmpty()) {
                Spacer(modifier = Modifier.height(8.dp))
                Row(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    modifier = Modifier.horizontalScroll(rememberScrollState()),
                ) {
                    target.tags.forEach { tag ->
                        Text(
                            text = "#$tag",
                            style = VersyxMonoStyles.MicroBadge,
                            color = VersyxColors.TextMuted,
                            modifier = Modifier
                                .background(VersyxColors.Elevated, RoundedCornerShape(VersyxRadius.Badge))
                                .padding(horizontal = 6.dp, vertical = 2.dp),
                        )
                    }
                }
            }

            Spacer(modifier = Modifier.height(10.dp))
            HorizontalDivider(color = VersyxColors.HairlineSubtle, thickness = 1.dp)
            Spacer(modifier = Modifier.height(8.dp))

            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                OutlinedButton(
                    onClick = onConnect,
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    border = BorderStroke(1.dp, VersyxColors.HairlineStrong),
                    colors = ButtonDefaults.outlinedButtonColors(
                        containerColor = VersyxColors.Active,
                        contentColor = VersyxColors.TextPrimary,
                    ),
                    contentPadding = PaddingValues(horizontal = 14.dp, vertical = 6.dp),
                ) {
                    val connectKey = when (target.protocol.name) {
                        "RDP" -> "launcher.card.connect_rdp"
                        "VNC" -> "launcher.card.connect_vnc"
                        else -> "launcher.card.connect_native"
                    }
                    Text(
                        text = L10n.string(connectKey, "Connect"),
                        style = MaterialTheme.typography.labelMedium,
                    )
                }

                if (hasWol) {
                    OutlinedButton(
                        onClick = onWake,
                        shape = RoundedCornerShape(VersyxRadius.Control),
                        border = BorderStroke(
                            1.dp,
                            if (highlightWake) VersyxColors.AccentWarning else VersyxColors.Hairline,
                        ),
                        colors = ButtonDefaults.outlinedButtonColors(
                            containerColor = VersyxColors.Elevated,
                            contentColor = if (highlightWake) VersyxColors.AccentWarning else VersyxColors.TextSecondary,
                        ),
                        contentPadding = PaddingValues(horizontal = 10.dp, vertical = 6.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Outlined.PowerSettingsNew,
                            contentDescription = "Wake on LAN",
                            modifier = Modifier.size(14.dp),
                        )
                        Spacer(modifier = Modifier.width(4.dp))
                        Text(text = L10n.string("launcher.card.wake", "Wake"), style = MaterialTheme.typography.labelMedium)
                    }
                }

                Spacer(modifier = Modifier.weight(1f))

                IconButton(onClick = onEdit, modifier = Modifier.size(32.dp)) {
                    Icon(
                        imageVector = Icons.Outlined.Edit,
                        contentDescription = "Edit target",
                        tint = VersyxColors.TextMuted,
                        modifier = Modifier.size(16.dp),
                    )
                }
                IconButton(onClick = onDelete, modifier = Modifier.size(32.dp)) {
                    Icon(
                        imageVector = Icons.Outlined.Delete,
                        contentDescription = "Delete target",
                        tint = VersyxColors.TextMuted,
                        modifier = Modifier.size(16.dp),
                    )
                }
            }
        }
    }
}

@Composable
private fun EmptyMissionControlCard(
    hasAnyTargets: Boolean,
    onAddTarget: () -> Unit,
    onScanQr: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Surface(
        shape = RoundedCornerShape(VersyxRadius.Card),
        color = VersyxColors.Surface,
        border = BorderStroke(1.dp, VersyxColors.Hairline),
        modifier = modifier,
    ) {
        Column(
            modifier = Modifier.padding(24.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Icon(
                imageVector = Icons.Outlined.Computer,
                contentDescription = null,
                tint = VersyxColors.TextMuted,
                modifier = Modifier.size(36.dp),
            )
            Spacer(modifier = Modifier.height(12.dp))
            Text(
                text = if (hasAnyTargets) "No matching Windows PCs" else "Add your first Windows PC",
                style = MaterialTheme.typography.titleMedium,
                color = VersyxColors.TextPrimary,
            )
            Spacer(modifier = Modifier.height(6.dp))
            Text(
                text = if (hasAnyTargets) {
                    "Clear your search query or tag filter to view saved hosts."
                } else {
                    "Scan a VersyxDesk Host QR code for zero-typing TLS-pinned setup, or add a Native v2, RDP, VNC, or SSH Jump Host target."
                },
                style = MaterialTheme.typography.bodySmall,
                color = VersyxColors.TextMuted,
            )
            if (!hasAnyTargets) {
                Spacer(modifier = Modifier.height(16.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    OutlinedButton(
                        onClick = onScanQr,
                        shape = RoundedCornerShape(VersyxRadius.Control),
                        border = BorderStroke(1.dp, VersyxColors.HairlineStrong),
                        colors = ButtonDefaults.outlinedButtonColors(
                            containerColor = VersyxColors.Active,
                            contentColor = VersyxColors.TextPrimary,
                        ),
                    ) {
                        Icon(
                            imageVector = Icons.Outlined.QrCodeScanner,
                            contentDescription = null,
                            modifier = Modifier.size(16.dp),
                        )
                        Spacer(modifier = Modifier.width(6.dp))
                        Text("Scan QR")
                    }
                    OutlinedButton(
                        onClick = onAddTarget,
                        shape = RoundedCornerShape(VersyxRadius.Control),
                        border = BorderStroke(1.dp, VersyxColors.Hairline),
                        colors = ButtonDefaults.outlinedButtonColors(
                            containerColor = VersyxColors.Elevated,
                            contentColor = VersyxColors.TextPrimary,
                        ),
                    ) {
                        Icon(
                            imageVector = Icons.Outlined.Add,
                            contentDescription = null,
                            modifier = Modifier.size(16.dp),
                        )
                        Spacer(modifier = Modifier.width(6.dp))
                        Text("Add PC")
                    }
                }
            }
        }
    }
}

@Composable
internal fun MicroTagBadge(
    text: String,
    tint: Color = VersyxColors.TextSecondary,
) {
    Text(
        text = text,
        style = VersyxMonoStyles.MicroBadge,
        color = tint,
        modifier = Modifier
            .background(VersyxColors.Elevated, RoundedCornerShape(VersyxRadius.Badge))
            .padding(horizontal = 6.dp, vertical = 2.dp),
    )
}
