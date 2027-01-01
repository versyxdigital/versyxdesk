package digital.versyx.versyxdesk.ui.keymap

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Add
import androidx.compose.material.icons.outlined.Check
import androidx.compose.material.icons.outlined.FileDownload
import androidx.compose.material.icons.outlined.FileUpload
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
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
import digital.versyx.versyxdesk.keymap.KeymapProfile
import digital.versyx.versyxdesk.ui.theme.VersyxColors
import digital.versyx.versyxdesk.ui.theme.VersyxMonoStyles
import digital.versyx.versyxdesk.ui.theme.VersyxRadius

enum class NewKeymapControlType {
    WASD_PAD,
    ANALOG_STICK,
    D_PAD,
    KEY_BUTTON,
    RADIAL_MENU,
    TOUCH_LOOK_PAD,
}

/**
 * Monochrome floating top toolbar shown during Virtual Gaming Keymap Edit Mode.
 * Supports switching profiles, adding any of the 6 control types, importing/exporting portable
 * JSON profiles via Android SAF, and finishing layout editing cleanly.
 */
@Composable
fun KeymapEditorBar(
    activeProfile: KeymapProfile,
    allProfiles: List<KeymapProfile>,
    onSelectProfile: (KeymapProfile) -> Unit,
    onAddControl: (NewKeymapControlType) -> Unit,
    onImportJson: () -> Unit,
    onExportJson: () -> Unit,
    onDoneEditing: () -> Unit,
    modifier: Modifier = Modifier,
) {
    var showProfileMenu by remember { mutableStateOf(false) }
    var showAddMenu by remember { mutableStateOf(false) }

    Surface(
        shape = RoundedCornerShape(VersyxRadius.Card),
        color = VersyxColors.Surface,
        border = BorderStroke(1.dp, VersyxColors.HairlineStrong),
        modifier = modifier
            .fillMaxWidth()
            .statusBarsPadding()
            .padding(horizontal = 12.dp, vertical = 8.dp)
            .testTag("keymap_editor_bar"),
    ) {
        Column(modifier = Modifier.padding(10.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text(
                    text = L10n.string("mobile.keymap.edit_layout", "Edit Layout"),
                    style = VersyxMonoStyles.MicroBadge,
                    color = VersyxColors.AccentLive,
                )
                Surface(
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    color = VersyxColors.Elevated,
                    border = BorderStroke(1.dp, VersyxColors.Hairline),
                    onClick = { showProfileMenu = true },
                    modifier = Modifier.weight(1f),
                ) {
                    Text(
                        text = activeProfile.name,
                        style = MaterialTheme.typography.labelMedium,
                        color = VersyxColors.TextPrimary,
                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                    )
                    DropdownMenu(
                        expanded = showProfileMenu,
                        onDismissRequest = { showProfileMenu = false },
                    ) {
                        allProfiles.forEach { prof ->
                            DropdownMenuItem(
                                text = { Text(prof.name) },
                                onClick = {
                                    showProfileMenu = false
                                    onSelectProfile(prof)
                                },
                            )
                        }
                    }
                }
                Surface(
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    color = VersyxColors.Active,
                    border = BorderStroke(1.dp, VersyxColors.AccentLive),
                    onClick = onDoneEditing,
                    modifier = Modifier.testTag("keymap_done_editing_btn"),
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(Icons.Outlined.Check, contentDescription = null, tint = VersyxColors.AccentLive, modifier = Modifier.size(14.dp))
                        Spacer(modifier = Modifier.width(4.dp))
                        Text(
                            text = L10n.string("mobile.keymap.done_editing", "Done Editing"),
                            style = MaterialTheme.typography.labelMedium,
                            color = VersyxColors.TextPrimary,
                        )
                    }
                }
            }

            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Surface(
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    color = VersyxColors.Card,
                    border = BorderStroke(1.dp, VersyxColors.HairlineStrong),
                    onClick = { showAddMenu = true },
                    modifier = Modifier.testTag("keymap_add_control_btn"),
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(Icons.Outlined.Add, contentDescription = null, tint = VersyxColors.TextPrimary, modifier = Modifier.size(14.dp))
                        Spacer(modifier = Modifier.width(4.dp))
                        Text(
                            text = L10n.string("mobile.keymap.add_control", "Add Control"),
                            style = MaterialTheme.typography.labelSmall,
                            color = VersyxColors.TextPrimary,
                        )
                    }
                    DropdownMenu(
                        expanded = showAddMenu,
                        onDismissRequest = { showAddMenu = false },
                    ) {
                        listOf(
                            NewKeymapControlType.WASD_PAD to L10n.tr("mobile.keymap.control_wasd", "WASD Pad"),
                            NewKeymapControlType.ANALOG_STICK to L10n.tr("mobile.keymap.control_analog_stick", "Analog Stick"),
                            NewKeymapControlType.D_PAD to L10n.tr("mobile.keymap.control_dpad", "D-Pad"),
                            NewKeymapControlType.KEY_BUTTON to L10n.tr("mobile.keymap.control_key_button", "Key Button"),
                            NewKeymapControlType.RADIAL_MENU to L10n.tr("mobile.keymap.control_radial_menu", "Radial Menu"),
                            NewKeymapControlType.TOUCH_LOOK_PAD to L10n.tr("mobile.keymap.control_touch_look", "Touch-Look Pad"),
                        ).forEach { (type, label) ->
                            DropdownMenuItem(
                                text = { Text(label) },
                                onClick = {
                                    showAddMenu = false
                                    onAddControl(type)
                                },
                            )
                        }
                    }
                }

                Surface(
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    color = VersyxColors.Card,
                    border = BorderStroke(1.dp, VersyxColors.Hairline),
                    onClick = onImportJson,
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(Icons.Outlined.FileUpload, contentDescription = null, tint = VersyxColors.TextSecondary, modifier = Modifier.size(14.dp))
                        Spacer(modifier = Modifier.width(4.dp))
                        Text(
                            text = L10n.string("mobile.keymap.import_profile", "Import JSON"),
                            style = MaterialTheme.typography.labelSmall,
                            color = VersyxColors.TextSecondary,
                        )
                    }
                }

                Surface(
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    color = VersyxColors.Card,
                    border = BorderStroke(1.dp, VersyxColors.Hairline),
                    onClick = onExportJson,
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(Icons.Outlined.FileDownload, contentDescription = null, tint = VersyxColors.TextSecondary, modifier = Modifier.size(14.dp))
                        Spacer(modifier = Modifier.width(4.dp))
                        Text(
                            text = L10n.string("mobile.keymap.export_profile", "Export JSON"),
                            style = MaterialTheme.typography.labelSmall,
                            color = VersyxColors.TextSecondary,
                        )
                    }
                }
            }
        }
    }
}
