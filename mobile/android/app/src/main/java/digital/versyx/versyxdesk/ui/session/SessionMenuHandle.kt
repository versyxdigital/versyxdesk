package digital.versyx.versyxdesk.ui.session

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.Chat
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.ContentPaste
import androidx.compose.material.icons.outlined.DesktopWindows
import androidx.compose.material.icons.outlined.Draw
import androidx.compose.material.icons.outlined.FolderOpen
import androidx.compose.material.icons.outlined.Image
import androidx.compose.material.icons.outlined.Keyboard
import androidx.compose.material.icons.outlined.Mouse
import androidx.compose.material.icons.outlined.PowerSettingsNew
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material.icons.outlined.Security
import androidx.compose.material.icons.outlined.SportsEsports
import androidx.compose.material.icons.outlined.Terminal
import androidx.compose.material.icons.outlined.Tune
import androidx.compose.material.icons.outlined.VolumeOff
import androidx.compose.material.icons.outlined.VolumeUp
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import digital.versyx.versyxdesk.core.L10n
import digital.versyx.versyxdesk.core.MobileInputMode
import digital.versyx.versyxdesk.core.SessionLifecycleState
import digital.versyx.versyxdesk.core.VideoCodecPreference
import digital.versyx.versyxdesk.core.ViewportScaleMode
import digital.versyx.versyxdesk.ui.theme.VersyxColors
import digital.versyx.versyxdesk.ui.theme.VersyxMonoStyles
import digital.versyx.versyxdesk.ui.theme.VersyxRadius
import kotlin.math.roundToInt

/**
 * Compact floating edge-docked session menu handle expanding into quick controls for Scaling,
 * Input Mode, Virtual Gaming Keymap Overlay & Editor, Hardware Pointer Capture, Floating Mouse,
 * Keyboard, Audio, Clipboard Sync + Send Photo, Display/Monitors, Files & Browser, Remote Shell,
 * Annotations, Support Chat, Host Power & Privacy Curtain, Codec/Cellular ABR, and Disconnect.
 */
@Composable
fun SessionMenuHandle(
    state: SessionUiState,
    containerWidthPx: Float,
    containerHeightPx: Float,
    onToggleExpanded: () -> Unit,
    onSelectScaleMode: (ViewportScaleMode) -> Unit,
    onSelectInputMode: (MobileInputMode) -> Unit,
    onToggleFloatingMouse: () -> Unit,
    onToggleKeyboard: () -> Unit,
    onToggleAudioMute: () -> Unit,
    onToggleHud: () -> Unit,
    onSelectCodec: (VideoCodecPreference) -> Unit,
    onToggleLowBandwidthAbr: (Boolean) -> Unit,
    onRequestKeyframe: () -> Unit,
    onDisconnect: () -> Unit,
    onPositionChanged: (rightEdge: Boolean, yFraction: Float) -> Unit = { _, _ -> },
    // Milestone 27 power-user & gaming actions (default no-ops for backwards test compatibility)
    onToggleKeymapOverlay: () -> Unit = {},
    onEditKeymapLayout: () -> Unit = {},
    onTogglePointerCapture: () -> Unit = {},
    onToggleClipboardAutoSync: (Boolean) -> Unit = {},
    onPushClipboardNow: () -> Unit = {},
    onSendClipboardPhoto: () -> Unit = {},
    onOpenDisplaySheet: () -> Unit = {},
    onOpenFileBrowserSheet: () -> Unit = {},
    onOpenShellDrawer: () -> Unit = {},
    onToggleAnnotations: () -> Unit = {},
    onOpenSupportChat: () -> Unit = {},
    onOpenPowerSheet: () -> Unit = {},
    modifier: Modifier = Modifier,
) {
    var dockedRight by remember(state.menuHandleRightEdge) { mutableStateOf(state.menuHandleRightEdge) }
    var yFraction by remember(state.menuHandleYFraction) { mutableFloatStateOf(state.menuHandleYFraction) }
    var handleWidthPx by remember { mutableIntStateOf(112) }

    val statusDotColor = when (state.lifecycleState) {
        SessionLifecycleState.Connected -> VersyxColors.AccentLive
        is SessionLifecycleState.ApprovalPending,
        is SessionLifecycleState.Reconnecting -> VersyxColors.AccentWarning
        SessionLifecycleState.Connecting -> VersyxColors.TextSecondary
        is SessionLifecycleState.Disconnected -> VersyxColors.AccentError
    }

    val safeW = containerWidthPx.coerceAtLeast(300f)
    val safeH = containerHeightPx.coerceAtLeast(300f)
    val maxY = (safeH - 140f).roundToInt().coerceAtLeast(72)
    val yOffsetPx = (safeH * yFraction).roundToInt().coerceIn(72, maxY)
    val caps = state.capabilities

    Box(modifier = modifier.fillMaxSize()) {
        if (!state.menuExpanded) {
            val xOffsetPx = if (dockedRight) {
                (safeW - handleWidthPx - 10f).roundToInt().coerceAtLeast(8)
            } else {
                10
            }

            Surface(
                shape = RoundedCornerShape(VersyxRadius.Overlay),
                color = VersyxColors.FloatingSurface,
                border = BorderStroke(1.dp, VersyxColors.HairlineStrong),
                modifier = Modifier
                    .align(Alignment.TopStart)
                    .onSizeChanged { sz ->
                        if (sz.width > 0) handleWidthPx = sz.width
                    }
                    .offset { IntOffset(xOffsetPx, yOffsetPx) }
                    .pointerInput(safeW, safeH) {
                        detectDragGestures(
                            onDragEnd = { onPositionChanged(dockedRight, yFraction) },
                            onDrag = { change, dragAmount ->
                                change.consume()
                                val nextY = ((yFraction * safeH) + dragAmount.y) / safeH
                                yFraction = nextY.coerceIn(0.10f, 0.80f)
                                if (dragAmount.x < -18f) dockedRight = false
                                if (dragAmount.x > 18f) dockedRight = true
                            },
                        )
                    }
                    .clickable(onClick = onToggleExpanded)
                    .testTag("session_menu_handle"),
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Box(
                        modifier = Modifier
                            .size(7.dp)
                            .clip(CircleShape)
                            .background(statusDotColor),
                    )
                    Icon(
                        imageVector = Icons.Outlined.Tune,
                        contentDescription = "Session controls",
                        tint = VersyxColors.TextPrimary,
                        modifier = Modifier.size(16.dp),
                    )
                }
            }
        } else {
            Surface(
                shape = RoundedCornerShape(VersyxRadius.Overlay),
                color = VersyxColors.Surface,
                border = BorderStroke(1.dp, VersyxColors.HairlineStrong),
                modifier = Modifier
                    .align(if (dockedRight) Alignment.TopEnd else Alignment.TopStart)
                    .padding(top = 56.dp, end = 12.dp, start = 12.dp, bottom = 24.dp)
                    .widthIn(min = 270.dp, max = 320.dp)
                    .testTag("session_menu_panel"),
            ) {
                Column(
                    modifier = Modifier
                        .verticalScroll(rememberScrollState())
                        .padding(14.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Box(
                            modifier = Modifier
                                .size(8.dp)
                                .clip(CircleShape)
                                .background(statusDotColor),
                        )
                        Spacer(modifier = Modifier.width(8.dp))
                        Text(
                            text = state.target.name,
                            style = MaterialTheme.typography.titleSmall,
                            color = VersyxColors.TextPrimary,
                            modifier = Modifier.weight(1f),
                        )
                        IconButton(onClick = onToggleExpanded, modifier = Modifier.size(28.dp)) {
                            Icon(Icons.Outlined.Close, contentDescription = "Close menu", tint = VersyxColors.TextMuted, modifier = Modifier.size(16.dp))
                        }
                    }

                    HorizontalDivider(color = VersyxColors.Hairline, thickness = 1.dp)

                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        QuickToggleTile(
                            label = L10n.string("mobile.input.keyboard", "Keyboard"),
                            active = state.keyboardVisible,
                            icon = Icons.Outlined.Keyboard,
                            onClick = onToggleKeyboard,
                            modifier = Modifier.weight(1f),
                        )
                        QuickToggleTile(
                            label = L10n.string("mobile.input.virtual_mouse", "Mouse"),
                            active = state.showFloatingMouse,
                            icon = Icons.Outlined.Mouse,
                            onClick = onToggleFloatingMouse,
                            modifier = Modifier.weight(1f),
                        )
                        QuickToggleTile(
                            label = if (state.audioMuted) {
                                L10n.string("common.muted", "Muted")
                            } else {
                                L10n.string("mobile.session.audio", "Audio")
                            },
                            active = !state.audioMuted && state.audioSupported,
                            icon = if (state.audioMuted) Icons.Outlined.VolumeOff else Icons.Outlined.VolumeUp,
                            onClick = onToggleAudioMute,
                            modifier = Modifier.weight(1f),
                        )
                        QuickToggleTile(
                            label = L10n.string("common.refresh", "Refresh"),
                            active = false,
                            icon = Icons.Outlined.Refresh,
                            onClick = onRequestKeyframe,
                            modifier = Modifier.weight(1f),
                        )
                    }

                    // Gaming Keymap & Hardware Pointer Capture (hidden in View-Only sessions)
                    if (state.inputAllowed) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            QuickToggleTile(
                                label = L10n.string("mobile.keymap.title", "Keymap"),
                                active = state.keymapOverlayEnabled,
                                icon = Icons.Outlined.SportsEsports,
                                onClick = onToggleKeymapOverlay,
                                modifier = Modifier.weight(1f).testTag("menu_keymap_toggle"),
                            )
                            QuickToggleTile(
                                label = L10n.string("mobile.keymap.edit_layout", "Edit Layout"),
                                active = state.keymapEditMode,
                                icon = Icons.Outlined.Tune,
                                onClick = onEditKeymapLayout,
                                modifier = Modifier.weight(1f).testTag("menu_keymap_edit"),
                            )
                            QuickToggleTile(
                                label = if (state.pointerCaptured) {
                                    L10n.string("common.locked", "Locked")
                                } else {
                                    L10n.string("mobile.session.lock_mouse_pointer", "Lock mouse")
                                },
                                active = state.pointerCaptured,
                                icon = Icons.Outlined.Mouse,
                                onClick = onTogglePointerCapture,
                                modifier = Modifier.weight(1f),
                            )
                        }
                    }

                    // Power-User Tools grid (capability-gated)
                    Text(
                        L10n.string("mobile.session.section_tools", "Tools").uppercase(),
                        style = VersyxMonoStyles.MicroBadge,
                        color = VersyxColors.TextMuted,
                    )
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        QuickToggleTile(
                            label = L10n.string("mobile.session.section_display", "Display"),
                            active = state.showDisplaySheet,
                            icon = Icons.Outlined.DesktopWindows,
                            onClick = onOpenDisplaySheet,
                            modifier = Modifier.weight(1f).testTag("menu_display_btn"),
                        )
                        if (caps == null || caps.filesAllowed || caps.fileBrowserAllowed) {
                            QuickToggleTile(
                                label = L10n.string("mobile.session.files_and_browser", "Files"),
                                active = state.showFileBrowserSheet,
                                icon = Icons.Outlined.FolderOpen,
                                onClick = onOpenFileBrowserSheet,
                                modifier = Modifier.weight(1f).testTag("menu_files_btn"),
                            )
                        }
                        if (caps?.remoteShellAllowed == true) {
                            QuickToggleTile(
                                label = L10n.string("mobile.session.remote_shell", "Shell"),
                                active = state.shellOpen,
                                icon = Icons.Outlined.Terminal,
                                onClick = onOpenShellDrawer,
                                modifier = Modifier.weight(1f).testTag("menu_shell_btn"),
                            )
                        }
                    }

                    val showRow2 = (caps?.annotationsAllowed == true) ||
                        (caps?.supportChatAllowed == true) ||
                        (caps?.powerActionsAllowed == true) ||
                        (caps?.privacyCurtainAllowed == true)
                    if (showRow2) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            if (caps?.annotationsAllowed == true) {
                                QuickToggleTile(
                                    label = "Annotate",
                                    active = state.annotationsActive,
                                    icon = Icons.Outlined.Draw,
                                    onClick = onToggleAnnotations,
                                    modifier = Modifier.weight(1f),
                                )
                            }
                            if (caps?.supportChatAllowed == true) {
                                QuickToggleTile(
                                    label = if (state.unreadChatCount > 0) "Chat (${state.unreadChatCount})" else "Chat",
                                    active = state.unreadChatCount > 0,
                                    icon = Icons.AutoMirrored.Outlined.Chat,
                                    onClick = onOpenSupportChat,
                                    modifier = Modifier.weight(1f),
                                )
                            }
                            if (caps?.powerActionsAllowed == true || caps?.privacyCurtainAllowed == true) {
                                QuickToggleTile(
                                    label = "Host",
                                    active = state.privacyCurtainActive,
                                    icon = Icons.Outlined.Security,
                                    onClick = onOpenPowerSheet,
                                    modifier = Modifier.weight(1f).testTag("menu_power_btn"),
                                )
                            }
                        }
                    }

                    // Clipboard sync + photo push
                    if (caps == null || caps.clipboardAllowed) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            QuickToggleTile(
                                label = "Push Clip",
                                active = false,
                                icon = Icons.Outlined.ContentPaste,
                                onClick = onPushClipboardNow,
                                modifier = Modifier.weight(1f),
                            )
                            if (caps?.clipboardImageSupported == true) {
                                QuickToggleTile(
                                    label = "Send Photo",
                                    active = false,
                                    icon = Icons.Outlined.Image,
                                    onClick = onSendClipboardPhoto,
                                    modifier = Modifier.weight(1f),
                                )
                            }
                        }
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Text(
                                text = L10n.string("mobile.session.clipboard_sync", "Clipboard Sync"),
                                style = MaterialTheme.typography.bodySmall,
                                color = VersyxColors.TextSecondary,
                                modifier = Modifier.weight(1f),
                            )
                            Switch(
                                checked = state.clipboardAutoSync,
                                onCheckedChange = onToggleClipboardAutoSync,
                                colors = SwitchDefaults.colors(checkedTrackColor = VersyxColors.AccentLive),
                            )
                        }
                    }

                    Text(
                        L10n.string("mobile.session.touch_mode", "Touch mode").uppercase(),
                        style = VersyxMonoStyles.MicroBadge,
                        color = VersyxColors.TextMuted,
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        MobileInputMode.entries.forEach { mode ->
                            SegmentOption(
                                label = mode.displayLabel(),
                                selected = state.inputMode == mode,
                                onClick = { onSelectInputMode(mode) },
                                modifier = Modifier.weight(1f),
                            )
                        }
                    }

                    Text(
                        L10n.string("mobile.session.section_display", "Display").uppercase(),
                        style = VersyxMonoStyles.MicroBadge,
                        color = VersyxColors.TextMuted,
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        ViewportScaleMode.entries.forEach { mode ->
                            SegmentOption(
                                label = mode.displayLabel(),
                                selected = state.scaleMode == mode,
                                onClick = { onSelectScaleMode(mode) },
                                modifier = Modifier.weight(1f),
                            )
                        }
                    }

                    Text(
                        L10n.string("mobile.session.video_codec", "Video codec").uppercase(),
                        style = VersyxMonoStyles.MicroBadge,
                        color = VersyxColors.TextMuted,
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                        listOf(
                            VideoCodecPreference.AUTO to "Auto",
                            VideoCodecPreference.HEVC to "HEVC",
                            VideoCodecPreference.H264 to "H.264",
                            VideoCodecPreference.TILES to "Tiles",
                        ).forEach { (pref, label) ->
                            SegmentOption(
                                label = label,
                                selected = state.selectedCodecPreference == pref,
                                onClick = { onSelectCodec(pref) },
                                modifier = Modifier.weight(1f),
                            )
                        }
                    }

                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(
                            text = L10n.string("mobile.session.low_bandwidth_abr", "Save mobile data"),
                            style = MaterialTheme.typography.bodySmall,
                            color = VersyxColors.TextSecondary,
                            modifier = Modifier.weight(1f),
                        )
                        Switch(
                            checked = state.lowBandwidthProfile,
                            onCheckedChange = onToggleLowBandwidthAbr,
                            colors = SwitchDefaults.colors(checkedTrackColor = VersyxColors.AccentLive),
                        )
                    }

                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text("Show telemetry HUD", style = MaterialTheme.typography.bodySmall, color = VersyxColors.TextSecondary, modifier = Modifier.weight(1f))
                        Switch(
                            checked = state.showTelemetryHud,
                            onCheckedChange = { onToggleHud() },
                            colors = SwitchDefaults.colors(checkedTrackColor = VersyxColors.AccentLive),
                        )
                    }

                    HorizontalDivider(color = VersyxColors.Hairline, thickness = 1.dp)

                    Surface(
                        shape = RoundedCornerShape(VersyxRadius.Control),
                        color = VersyxColors.Elevated,
                        border = BorderStroke(1.dp, VersyxColors.AccentError.copy(alpha = 0.6f)),
                        modifier = Modifier
                            .fillMaxWidth()
                            .clickable(onClick = onDisconnect),
                    ) {
                        Row(
                            modifier = Modifier.padding(vertical = 10.dp, horizontal = 12.dp),
                            horizontalArrangement = Arrangement.Center,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Icon(
                                imageVector = Icons.Outlined.PowerSettingsNew,
                                contentDescription = null,
                                tint = VersyxColors.AccentError,
                                modifier = Modifier.size(16.dp),
                            )
                            Spacer(modifier = Modifier.width(6.dp))
                            Text(L10n.string("common.disconnect", "Disconnect"), style = MaterialTheme.typography.labelMedium, color = VersyxColors.AccentError)
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun QuickToggleTile(
    label: String,
    active: Boolean,
    icon: ImageVector,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Surface(
        shape = RoundedCornerShape(VersyxRadius.Control),
        color = if (active) VersyxColors.Active else VersyxColors.Card,
        border = BorderStroke(1.dp, if (active) VersyxColors.AccentLive else VersyxColors.Hairline),
        modifier = modifier.clickable(onClick = onClick),
    ) {
        Column(
            modifier = Modifier.padding(vertical = 8.dp, horizontal = 4.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Icon(
                imageVector = icon,
                contentDescription = label,
                tint = if (active) VersyxColors.TextPrimary else VersyxColors.TextMuted,
                modifier = Modifier.size(16.dp),
            )
            Spacer(modifier = Modifier.height(2.dp))
            Text(
                text = label,
                style = VersyxMonoStyles.MicroBadge,
                color = if (active) VersyxColors.TextPrimary else VersyxColors.TextMuted,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                textAlign = TextAlign.Center,
            )
        }
    }
}

@Composable
private fun SegmentOption(
    label: String,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Surface(
        shape = RoundedCornerShape(VersyxRadius.Control),
        color = if (selected) VersyxColors.Active else VersyxColors.Card,
        border = BorderStroke(1.dp, if (selected) VersyxColors.TextPrimary else VersyxColors.Hairline),
        modifier = modifier.clickable(onClick = onClick),
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.bodySmall,
            color = if (selected) VersyxColors.TextPrimary else VersyxColors.TextMuted,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            textAlign = TextAlign.Center,
            modifier = Modifier
                .fillMaxWidth()
                .padding(vertical = 6.dp, horizontal = 6.dp),
        )
    }
}
