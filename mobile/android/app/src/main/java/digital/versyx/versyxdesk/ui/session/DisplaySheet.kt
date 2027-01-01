package digital.versyx.versyxdesk.ui.session

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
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
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import digital.versyx.versyxdesk.core.DisplayModeEntryInfo
import digital.versyx.versyxdesk.core.DisplayModeResponseInfo
import digital.versyx.versyxdesk.core.L10n
import digital.versyx.versyxdesk.core.MonitorDescriptor
import digital.versyx.versyxdesk.ui.theme.VersyxColors
import digital.versyx.versyxdesk.ui.theme.VersyxMonoStyles
import digital.versyx.versyxdesk.ui.theme.VersyxRadius

/**
 * Multi-Monitor selector and Dynamic Display Resize / DPI sheet (`0x2B` / `0x32` / `0x42`).
 * Includes one-tap "Match Mobile Display", host-advertised mode list, DPI presets
 * (`100%`–`200%`), auto-restore on disconnect toggle, and active 15s Keep/Revert buttons.
 */
@Composable
fun DisplaySheet(
    monitors: List<MonitorDescriptor>,
    activeMonitorIndex: Int,
    displayModeResponse: DisplayModeResponseInfo?,
    displayResizeAllowed: Boolean,
    viewportWidthPx: Int,
    viewportHeightPx: Int,
    onSelectMonitor: (Int) -> Unit,
    onRefreshModes: (Int) -> Unit,
    onApplyMode: (width: Int, height: Int, refreshHz: Int?, dpiScalePct: Int?, autoRestore: Boolean) -> Unit,
    onConfirmMode: () -> Unit,
    onRestoreMode: () -> Unit,
    onDismiss: () -> Unit,
) {
    var selectedDpi by remember(displayModeResponse?.currentDpiScalePct) {
        mutableIntStateOf(displayModeResponse?.currentDpiScalePct ?: 100)
    }
    var autoRestore by remember { mutableStateOf(true) }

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
                .testTag("display_sheet"),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = L10n.string("mobile.session.monitors", "Monitors & Display"),
                style = MaterialTheme.typography.titleMedium,
                color = VersyxColors.TextPrimary,
            )

            if (monitors.isNotEmpty()) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    monitors.forEach { mon ->
                        val selected = mon.index == activeMonitorIndex
                        Surface(
                            shape = RoundedCornerShape(VersyxRadius.Control),
                            color = if (selected) VersyxColors.Active else VersyxColors.Card,
                            border = BorderStroke(1.dp, if (selected) VersyxColors.AccentLive else VersyxColors.Hairline),
                            modifier = Modifier
                                .clickable {
                                    onSelectMonitor(mon.index)
                                    onRefreshModes(mon.index)
                                }
                                .testTag("monitor_chip_${mon.index}"),
                        ) {
                            Column(modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp)) {
                                Text(
                                    text = mon.name.ifBlank { "Monitor ${mon.index + 1}" },
                                    style = MaterialTheme.typography.labelMedium,
                                    color = VersyxColors.TextPrimary,
                                )
                                Text(
                                    text = "${mon.width}×${mon.height}${if (mon.isHdr) " · HDR" else ""}",
                                    style = VersyxMonoStyles.Telemetry,
                                    color = VersyxColors.TextMuted,
                                )
                            }
                        }
                    }
                }
            }

            HorizontalDivider(color = VersyxColors.Hairline, thickness = 1.dp)

            if (displayModeResponse?.awaitingConfirm == true) {
                Surface(
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    color = VersyxColors.Elevated,
                    border = BorderStroke(1.dp, VersyxColors.AccentWarning),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Column(
                        modifier = Modifier.padding(12.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Text(
                            text = "Keep new display mode? Reverts automatically in 15s.",
                            style = MaterialTheme.typography.bodySmall,
                            color = VersyxColors.AccentWarning,
                        )
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            OutlinedButton(
                                onClick = onConfirmMode,
                                modifier = Modifier.weight(1f),
                                border = BorderStroke(1.dp, VersyxColors.AccentLive),
                                colors = ButtonDefaults.outlinedButtonColors(
                                    containerColor = VersyxColors.Active,
                                    contentColor = VersyxColors.AccentLive,
                                ),
                            ) {
                                Text("Keep Mode")
                            }
                            OutlinedButton(
                                onClick = onRestoreMode,
                                modifier = Modifier.weight(1f),
                                border = BorderStroke(1.dp, VersyxColors.HairlineStrong),
                            ) {
                                Text("Revert", color = VersyxColors.TextPrimary)
                            }
                        }
                    }
                }
            }

            if (displayResizeAllowed) {
                val matched = computeMatchedDisplayResolution(viewportWidthPx, viewportHeightPx)
                OutlinedButton(
                    onClick = { onApplyMode(matched.first, matched.second, null, selectedDpi, autoRestore) },
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    border = BorderStroke(1.dp, VersyxColors.HairlineStrong),
                    colors = ButtonDefaults.outlinedButtonColors(
                        containerColor = VersyxColors.Active,
                        contentColor = VersyxColors.TextPrimary,
                    ),
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("match_mobile_display_btn"),
                ) {
                    Text(
                        "${L10n.string("mobile.session.match_mobile_display", "Match Mobile Display")} (${matched.first}×${matched.second})",
                    )
                }

                Text(
                    L10n.string("mobile.session.display_dpi_scale", "DPI Scale").uppercase(),
                    style = VersyxMonoStyles.MicroBadge,
                    color = VersyxColors.TextMuted,
                )
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    DPI_PRESETS.forEach { dpi ->
                        val active = selectedDpi == dpi
                        Surface(
                            shape = RoundedCornerShape(VersyxRadius.Control),
                            color = if (active) VersyxColors.Active else VersyxColors.Card,
                            border = BorderStroke(1.dp, if (active) VersyxColors.TextPrimary else VersyxColors.Hairline),
                            modifier = Modifier
                                .weight(1f)
                                .clickable { selectedDpi = dpi },
                        ) {
                            Text(
                                text = "$dpi%",
                                style = VersyxMonoStyles.Telemetry,
                                color = if (active) VersyxColors.TextPrimary else VersyxColors.TextMuted,
                                modifier = Modifier.padding(vertical = 8.dp, horizontal = 4.dp),
                            )
                        }
                    }
                }

                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        text = L10n.string("mobile.session.display_auto_restore", "Auto-restore on disconnect"),
                        style = MaterialTheme.typography.bodySmall,
                        color = VersyxColors.TextSecondary,
                        modifier = Modifier.weight(1f),
                    )
                    Switch(
                        checked = autoRestore,
                        onCheckedChange = { autoRestore = it },
                        colors = SwitchDefaults.colors(checkedTrackColor = VersyxColors.AccentLive),
                    )
                }

                val modes = displayModeResponse?.supportedModes.orEmpty().ifEmpty { DEFAULT_RES_PRESETS }
                Text(
                    L10n.string("mobile.session.display_supported_modes", "Supported Modes").uppercase(),
                    style = VersyxMonoStyles.MicroBadge,
                    color = VersyxColors.TextMuted,
                )
                modes.take(12).forEach { mode ->
                    Surface(
                        shape = RoundedCornerShape(VersyxRadius.Control),
                        color = VersyxColors.Card,
                        border = BorderStroke(1.dp, VersyxColors.Hairline),
                        modifier = Modifier
                            .fillMaxWidth()
                            .clickable {
                                onApplyMode(
                                    mode.width,
                                    mode.height,
                                    mode.refreshHz.takeIf { it > 0 },
                                    selectedDpi,
                                    autoRestore,
                                )
                            },
                    ) {
                        Row(
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = "${mode.width} × ${mode.height}",
                                style = VersyxMonoStyles.Endpoint,
                                color = VersyxColors.TextPrimary,
                                modifier = Modifier.weight(1f),
                            )
                            if (mode.refreshHz > 0) {
                                Text(
                                    text = "${mode.refreshHz} Hz",
                                    style = VersyxMonoStyles.Telemetry,
                                    color = VersyxColors.TextMuted,
                                )
                            }
                        }
                    }
                }

                if (displayModeResponse?.modified == true) {
                    OutlinedButton(
                        onClick = onRestoreMode,
                        shape = RoundedCornerShape(VersyxRadius.Control),
                        border = BorderStroke(1.dp, VersyxColors.Hairline),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text(
                            L10n.string("mobile.session.display_restore_original", "Restore Original Resolution"),
                            color = VersyxColors.TextSecondary,
                        )
                    }
                }
            } else {
                Text(
                    text = L10n.string(
                        "mobile.session.display_resize_unavailable",
                        "Display resizing isn't available for this connection. Enable it in VersyxDesk Host settings using an Owner access token.",
                    ),
                    style = MaterialTheme.typography.bodySmall,
                    color = VersyxColors.TextMuted,
                )
            }

            Spacer(modifier = Modifier.height(8.dp))
        }
    }
}

private val DPI_PRESETS = listOf(100, 125, 150, 175, 200)

private val DEFAULT_RES_PRESETS = listOf(
    DisplayModeEntryInfo(1920, 1080, 60),
    DisplayModeEntryInfo(2560, 1440, 60),
    DisplayModeEntryInfo(1600, 900, 60),
    DisplayModeEntryInfo(1280, 720, 60),
)

internal fun computeMatchedDisplayResolution(viewportW: Int, viewportH: Int): Pair<Int, Int> {
    val w = viewportW.coerceAtLeast(800)
    val h = viewportH.coerceAtLeast(600)
    val clampedW = ((w.coerceIn(800, 3840) + 7) / 8) * 8
    val clampedH = ((h.coerceIn(600, 2160) + 7) / 8) * 8
    return clampedW to clampedH
}
