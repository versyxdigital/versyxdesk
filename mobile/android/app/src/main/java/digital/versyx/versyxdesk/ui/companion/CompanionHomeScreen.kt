package digital.versyx.versyxdesk.ui.companion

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
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material.icons.outlined.Lock
import androidx.compose.material.icons.outlined.PlayArrow
import androidx.compose.material.icons.outlined.QrCodeScanner
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material.icons.outlined.SmartToy
import androidx.compose.material.icons.outlined.Stop
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.SecureFlagPolicy
import digital.versyx.versyxdesk.companion.CompanionApprovalDto
import digital.versyx.versyxdesk.core.L10n
import digital.versyx.versyxdesk.ui.theme.VersyxColors
import digital.versyx.versyxdesk.ui.theme.VersyxMonoStyles
import digital.versyx.versyxdesk.ui.theme.VersyxRadius

/**
 * Root AI Co-Pilot Companion tab screen:
 * - Paired desktop selector (multi-desktop support) + QR Pairing CTA
 * - Fail-closed Desktop Security Vault Locked screen
 * - Pending Approvals with Ghost Action Preview cards + Stop All Runs emergency switch
 * - Live Sessions, Multi-Agent Runs, Threads list, Playbooks launcher, and Region Watcher Alerts.
 */
@Composable
fun CompanionHomeScreen(
    state: CompanionUiState,
    onScanPairQr: () -> Unit,
    onSelectBridge: (String) -> Unit,
    onConnectActiveBridge: () -> Unit,
    onRemoveBridge: (String) -> Unit,
    onRefresh: () -> Unit,
    onApprove: (CompanionApprovalDto) -> Unit,
    onDeny: (CompanionApprovalDto) -> Unit,
    onTakeOverSession: (String) -> Unit,
    onStopAllRuns: () -> Unit,
    onOpenThread: (String) -> Unit,
    onCreateThread: (hostId: String) -> Unit,
    onOpenPlaybooks: () -> Unit,
    onDismissBanner: () -> Unit,
    onConfirmPendingPairing: () -> Unit = {},
    onDismissPendingPairing: () -> Unit = {},
    modifier: Modifier = Modifier,
) {
    Column(
        modifier = modifier
            .fillMaxSize()
            .background(VersyxColors.Stage)
            .statusBarsPadding()
            .testTag("companion_home_screen"),
    ) {
        // Top header
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .background(VersyxColors.Surface)
                .padding(horizontal = 16.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = L10n.string("mobile.nav.companion", "Co-Pilot Companion"),
                    style = MaterialTheme.typography.headlineSmall,
                    color = VersyxColors.TextPrimary,
                )
                val sub = when (state.connectionState) {
                    CompanionConnectionState.CONNECTED ->
                        state.sessionMeta?.desktopName ?: state.activeBridge?.name ?: L10n.string("common.connected", "Connected")
                    CompanionConnectionState.CONNECTING ->
                        L10n.string("mobile.companion.connecting_desktop", "Connecting securely to your desktop…")
                    CompanionConnectionState.DESKTOP_VAULT_LOCKED ->
                        L10n.string("mobile.companion.desktop_vault_locked", "Desktop Vault Locked")
                    CompanionConnectionState.ERROR -> L10n.string("common.disconnected", "Disconnected")
                    CompanionConnectionState.IDLE -> L10n.string("common.disconnected", "Disconnected")
                }
                Text(
                    sub,
                    style = MaterialTheme.typography.bodySmall,
                    color = VersyxColors.TextMuted,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            if (state.connectionState == CompanionConnectionState.CONNECTED) {
                IconButton(onClick = onOpenPlaybooks, modifier = Modifier.testTag("companion_playbooks_btn")) {
                    Icon(Icons.Outlined.PlayArrow, contentDescription = "Playbooks", tint = VersyxColors.AccentLive)
                }
                IconButton(onClick = onRefresh) {
                    Icon(Icons.Outlined.Refresh, contentDescription = "Refresh", tint = VersyxColors.TextSecondary)
                }
            }
            IconButton(onClick = onScanPairQr, modifier = Modifier.testTag("companion_pair_qr_btn")) {
                Icon(Icons.Outlined.QrCodeScanner, contentDescription = "Pair Desktop", tint = VersyxColors.TextPrimary)
            }
        }
        HorizontalDivider(color = VersyxColors.Hairline, thickness = 1.dp)

        // Banner
        val banner = state.errorBanner ?: state.statusBanner
        if (banner != null) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(VersyxColors.Elevated)
                    .padding(horizontal = 16.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = banner,
                    style = MaterialTheme.typography.bodySmall,
                    color = if (state.errorBanner != null) VersyxColors.AccentError else VersyxColors.TextPrimary,
                    modifier = Modifier.weight(1f),
                )
                IconButton(onClick = onDismissBanner, modifier = Modifier.size(24.dp)) {
                    Icon(Icons.Outlined.Close, contentDescription = "Dismiss", tint = VersyxColors.TextMuted, modifier = Modifier.size(14.dp))
                }
            }
            HorizontalDivider(color = VersyxColors.Hairline, thickness = 1.dp)
        }

        // Empty state when no desktop is paired
        if (state.pairedBridges.isEmpty()) {
            Surface(
                shape = RoundedCornerShape(VersyxRadius.Card),
                color = VersyxColors.Surface,
                border = BorderStroke(1.dp, VersyxColors.Hairline),
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(16.dp)
                    .testTag("companion_empty_card"),
            ) {
                Column(
                    modifier = Modifier.padding(24.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Icon(Icons.Outlined.SmartToy, contentDescription = null, tint = VersyxColors.TextMuted, modifier = Modifier.size(36.dp))
                    Text(
                        text = L10n.string("mobile.companion.empty_title", "Pair a Desktop Co-Pilot"),
                        style = MaterialTheme.typography.titleMedium,
                        color = VersyxColors.TextPrimary,
                    )
                    Text(
                        text = L10n.string(
                            "mobile.companion.empty_subtitle",
                            "Pair with the VersyxDesk desktop app on your PC to chat with AI agents, run Playbooks, and approve actions from your phone.",
                        ),
                        style = MaterialTheme.typography.bodySmall,
                        color = VersyxColors.TextMuted,
                    )
                    OutlinedButton(
                        onClick = onScanPairQr,
                        shape = RoundedCornerShape(VersyxRadius.Control),
                        border = BorderStroke(1.dp, VersyxColors.HairlineStrong),
                        colors = ButtonDefaults.outlinedButtonColors(
                            containerColor = VersyxColors.Active,
                            contentColor = VersyxColors.TextPrimary,
                        ),
                    ) {
                        Icon(Icons.Outlined.QrCodeScanner, contentDescription = null, modifier = Modifier.size(16.dp))
                        Spacer(modifier = Modifier.width(6.dp))
                        Text(L10n.string("mobile.companion.pair_desktop", "Pair Desktop"))
                    }
                }
            }
        } else {
            // Multi-desktop selector strip
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState())
                    .padding(horizontal = 16.dp, vertical = 10.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                state.pairedBridges.forEach { bridge ->
                    val selected = bridge.id == state.activeBridge?.id
                    val dotColor = when {
                        !selected -> VersyxColors.TextDisabled
                        state.connectionState == CompanionConnectionState.CONNECTED -> VersyxColors.AccentLive
                        state.connectionState == CompanionConnectionState.DESKTOP_VAULT_LOCKED -> VersyxColors.AccentWarning
                        state.connectionState == CompanionConnectionState.ERROR -> VersyxColors.AccentError
                        else -> VersyxColors.TextSecondary
                    }
                    Surface(
                        shape = RoundedCornerShape(VersyxRadius.Control),
                        color = if (selected) VersyxColors.Active else VersyxColors.Card,
                        border = BorderStroke(1.dp, if (selected) VersyxColors.HairlineStrong else VersyxColors.Hairline),
                        modifier = Modifier.clickable { onSelectBridge(bridge.id) },
                    ) {
                        Row(
                            modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            Box(modifier = Modifier.size(7.dp).clip(CircleShape).background(dotColor))
                            Text(bridge.name, style = MaterialTheme.typography.labelMedium, color = VersyxColors.TextPrimary)
                            IconButton(onClick = { onRemoveBridge(bridge.id) }, modifier = Modifier.size(18.dp)) {
                                Icon(Icons.Outlined.Delete, contentDescription = "Unpair", tint = VersyxColors.TextMuted, modifier = Modifier.size(13.dp))
                            }
                        }
                    }
                }
            }

            when (state.connectionState) {
                CompanionConnectionState.DESKTOP_VAULT_LOCKED -> {
                    Surface(
                        shape = RoundedCornerShape(VersyxRadius.Card),
                        color = VersyxColors.Surface,
                        border = BorderStroke(1.dp, VersyxColors.AccentWarning),
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(16.dp)
                            .testTag("companion_vault_locked_card"),
                    ) {
                        Column(
                            modifier = Modifier.padding(20.dp),
                            horizontalAlignment = Alignment.CenterHorizontally,
                            verticalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            Icon(Icons.Outlined.Lock, contentDescription = null, tint = VersyxColors.AccentWarning, modifier = Modifier.size(28.dp))
                            Text(
                                text = L10n.string("mobile.companion.desktop_vault_locked", "Desktop Security Vault Locked"),
                                style = MaterialTheme.typography.titleMedium,
                                color = VersyxColors.TextPrimary,
                            )
                            Text(
                                text = state.vaultLockedReason ?: "Unlock VersyxDesk on your Windows desktop to resume Co-Pilot sync.",
                                style = MaterialTheme.typography.bodySmall,
                                color = VersyxColors.TextMuted,
                            )
                            OutlinedButton(
                                onClick = onConnectActiveBridge,
                                shape = RoundedCornerShape(VersyxRadius.Control),
                                border = BorderStroke(1.dp, VersyxColors.HairlineStrong),
                            ) {
                                Text(L10n.string("common.retry", "Retry"), color = VersyxColors.TextPrimary)
                            }
                        }
                    }
                }

                CompanionConnectionState.CONNECTING -> {
                    Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                        CircularProgressIndicator(color = VersyxColors.TextPrimary)
                    }
                }

                CompanionConnectionState.IDLE, CompanionConnectionState.ERROR -> {
                    Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                        OutlinedButton(
                            onClick = onConnectActiveBridge,
                            shape = RoundedCornerShape(VersyxRadius.Control),
                            border = BorderStroke(1.dp, VersyxColors.HairlineStrong),
                            colors = ButtonDefaults.outlinedButtonColors(
                                containerColor = VersyxColors.Active,
                                contentColor = VersyxColors.TextPrimary,
                            ),
                        ) {
                            Text("Connect to ${state.activeBridge?.name ?: "Desktop"}")
                        }
                    }
                }

                CompanionConnectionState.CONNECTED -> {
                    // Connected live feed
                    LazyColumn(
                        modifier = Modifier.fillMaxSize(),
                        contentPadding = PaddingValues(16.dp),
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        // Emergency Stop All Runs when any agent is active
                        if (state.activeRuns.isNotEmpty()) {
                            item(key = "active_runs_bar") {
                                Surface(
                                    shape = RoundedCornerShape(VersyxRadius.Control),
                                    color = VersyxColors.Card,
                                    border = BorderStroke(1.dp, VersyxColors.AccentError.copy(alpha = 0.7f)),
                                    modifier = Modifier.fillMaxWidth(),
                                ) {
                                    Row(
                                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                                        verticalAlignment = Alignment.CenterVertically,
                                    ) {
                                        Text(
                                            text = "${state.activeRuns.size} active AI run(s)",
                                            style = MaterialTheme.typography.labelMedium,
                                            color = VersyxColors.TextPrimary,
                                            modifier = Modifier.weight(1f),
                                        )
                                        OutlinedButton(
                                            onClick = onStopAllRuns,
                                            shape = RoundedCornerShape(VersyxRadius.Control),
                                            border = BorderStroke(1.dp, VersyxColors.AccentError),
                                            modifier = Modifier.testTag("companion_stop_all_btn"),
                                        ) {
                                            Icon(Icons.Outlined.Stop, contentDescription = null, tint = VersyxColors.AccentError, modifier = Modifier.size(14.dp))
                                            Spacer(modifier = Modifier.width(4.dp))
                                            Text(L10n.string("mobile.companion.stop_all_runs", "Stop All Runs"), color = VersyxColors.AccentError)
                                        }
                                    }
                                }
                            }
                        }

                        // Pending Approvals w/ Ghost Action Preview
                        if (state.pendingApprovals.isNotEmpty()) {
                            item(key = "hdr_approvals") {
                                Text(
                                    text = L10n.stringPlural(
                                        "mobile.companion.pending_approvals",
                                        state.pendingApprovals.size.toLong(),
                                        mapOf("count" to state.pendingApprovals.size.toString()),
                                        "${state.pendingApprovals.size} pending approval(s)",
                                    ).uppercase(),
                                    style = VersyxMonoStyles.MicroBadge,
                                    color = VersyxColors.AccentWarning,
                                )
                            }
                            items(state.pendingApprovals, key = { it.itemId }) { approval ->
                                CompanionApprovalPreviewCard(
                                    approval = approval,
                                    snapshot = state.approvalSnapshots[approval.itemId],
                                    onApprove = { onApprove(approval) },
                                    onDeny = { onDeny(approval) },
                                    onTakeOver = { onTakeOverSession(approval.sessionId) },
                                )
                            }
                        }

                        // Threads header + quick create
                        item(key = "hdr_threads") {
                            Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                                Text(
                                    L10n.string("mobile.companion.section_threads", "Threads").uppercase(),
                                    style = VersyxMonoStyles.MicroBadge,
                                    color = VersyxColors.TextMuted,
                                    modifier = Modifier.weight(1f),
                                )
                                val defaultHostId = state.sessions.firstOrNull()?.hostId ?: state.hosts.firstOrNull()?.id
                                if (defaultHostId != null) {
                                    IconButton(onClick = { onCreateThread(defaultHostId) }, modifier = Modifier.size(28.dp)) {
                                        Icon(Icons.Outlined.Add, contentDescription = "New thread", tint = VersyxColors.TextPrimary, modifier = Modifier.size(16.dp))
                                    }
                                }
                            }
                        }
                        items(state.threads, key = { it.id }) { thread ->
                            Surface(
                                shape = RoundedCornerShape(VersyxRadius.Control),
                                color = VersyxColors.Card,
                                border = BorderStroke(1.dp, VersyxColors.Hairline),
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .clickable { onOpenThread(thread.id) },
                            ) {
                                Column(modifier = Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                    Text(
                                        text = thread.title,
                                        style = MaterialTheme.typography.titleSmall,
                                        color = VersyxColors.TextPrimary,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                    thread.lastMessagePreview?.let { preview ->
                                        Text(
                                            text = preview,
                                            style = MaterialTheme.typography.bodySmall,
                                            color = VersyxColors.TextMuted,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                    }
                                }
                            }
                        }

                        // Region Watcher Alerts
                        if (state.recentAlerts.isNotEmpty()) {
                            item(key = "hdr_alerts") {
                                Text(
                                    L10n.string("mobile.companion.section_alerts", "Region watcher alerts").uppercase(),
                                    style = VersyxMonoStyles.MicroBadge,
                                    color = VersyxColors.TextMuted,
                                )
                            }
                            items(state.recentAlerts.take(10), key = { it.alertId }) { alert ->
                                Surface(
                                    shape = RoundedCornerShape(VersyxRadius.Control),
                                    color = VersyxColors.Card,
                                    border = BorderStroke(1.dp, VersyxColors.Hairline),
                                    modifier = Modifier.fillMaxWidth(),
                                ) {
                                    Column(modifier = Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                        Text("${alert.hostName} · ${alert.watcherName}", style = VersyxMonoStyles.MicroBadge, color = VersyxColors.AccentInfo)
                                        Text(alert.summary, style = MaterialTheme.typography.bodySmall, color = VersyxColors.TextPrimary)
                                    }
                                }
                            }
                        }

                        item { Spacer(modifier = Modifier.height(24.dp)) }
                    }
                }
            }
        }
    }

    state.pendingPairing?.let { draft ->
        val existingMatch = state.matchingExistingBridge(draft)
        val trimmedHost = draft.host.trim()
        val isLoopback = trimmedHost.equals("127.0.0.1", ignoreCase = true) ||
            trimmedHost.equals("localhost", ignoreCase = true) ||
            trimmedHost == "::1" ||
            trimmedHost == "[::1]" ||
            draft.tunnelSsh
        val cleanFp = draft.fingerprint.replace(":", "").trim().uppercase()
        val fpPreview = if (cleanFp.length > 16) "${cleanFp.take(16)}…${cleanFp.takeLast(8)}" else cleanFp

        AlertDialog(
            onDismissRequest = onDismissPendingPairing,
            properties = DialogProperties(securePolicy = SecureFlagPolicy.SecureOn),
            containerColor = VersyxColors.Surface,
            titleContentColor = VersyxColors.TextPrimary,
            textContentColor = VersyxColors.TextSecondary,
            title = {
                Text(L10n.string("mobile.companion.pair_desktop", "Pair Desktop"))
            },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(
                        text = draft.name?.takeIf { it.isNotBlank() } ?: draft.host,
                        style = MaterialTheme.typography.titleSmall,
                        color = VersyxColors.TextPrimary,
                    )
                    Text(
                        text = "${draft.host}:${draft.port}",
                        style = VersyxMonoStyles.MicroBadge,
                        color = VersyxColors.TextMuted,
                    )
                    if (!draft.device.isNullOrBlank()) {
                        Text(
                            text = draft.device,
                            style = MaterialTheme.typography.bodySmall,
                            color = VersyxColors.TextMuted,
                        )
                    }
                    if (fpPreview.isNotEmpty()) {
                        Text(
                            text = "Fingerprint: $fpPreview",
                            style = VersyxMonoStyles.MicroBadge,
                            color = VersyxColors.TextMuted,
                        )
                    }
                    if (existingMatch != null) {
                        Text(
                            text = "This will replace your existing paired desktop \"${existingMatch.name}\" and update its pinned certificate and access token.",
                            style = MaterialTheme.typography.bodySmall,
                            color = VersyxColors.AccentWarning,
                        )
                    }
                    if (isLoopback) {
                        Text(
                            text = "This pairing link uses a local-only address (127.0.0.1). On your PC, open VersyxDesk → Security Vault → Mobile Companion, select LAN & Tailscale, and scan a new QR code.",
                            style = MaterialTheme.typography.bodySmall,
                            color = VersyxColors.AccentWarning,
                        )
                    }
                }
            },
            confirmButton = {
                OutlinedButton(
                    onClick = onConfirmPendingPairing,
                    enabled = !isLoopback,
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    border = BorderStroke(1.dp, VersyxColors.TextPrimary),
                    modifier = Modifier.testTag("companion_confirm_pair_btn"),
                ) {
                    Text(L10n.string("mobile.companion.pair_desktop", "Pair Desktop"), color = VersyxColors.TextPrimary)
                }
            },
            dismissButton = {
                TextButton(onClick = onDismissPendingPairing) {
                    Text(L10n.string("common.cancel", "Cancel"), color = VersyxColors.TextMuted)
                }
            },
        )
    }
}
