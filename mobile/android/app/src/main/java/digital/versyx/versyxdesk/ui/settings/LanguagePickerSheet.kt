package digital.versyx.versyxdesk.ui.settings

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Check
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import digital.versyx.versyxdesk.core.L10n
import digital.versyx.versyxdesk.core.LocaleChoice
import digital.versyx.versyxdesk.ui.theme.VersyxColors
import digital.versyx.versyxdesk.ui.theme.VersyxRadius

/**
 * Monochrome 12-Language Picker sheet (`System Default` + all 12 supported locales rendered in
 * desktop-parity `<Native Name> (<Localized Name>)` format). Live-updates every Compose screen
 * immediately via [L10n] without activity restart.
 */
@Composable
fun LanguagePickerSheet(
    selectedPreferenceTag: String,
    systemDefaultLabel: String,
    locales: List<LocaleChoice>,
    onSelectLanguageTag: (String) -> Unit,
    onDismiss: () -> Unit,
) {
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
                .testTag("language_picker_sheet"),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                text = L10n.string("mobile.nav.language_picker_title", "Select Language"),
                style = MaterialTheme.typography.titleMedium,
                color = VersyxColors.TextPrimary,
            )

            LanguageRow(
                label = systemDefaultLabel,
                selected = selectedPreferenceTag.equals("system", ignoreCase = true) || selectedPreferenceTag.isBlank(),
                testTag = "lang_opt_system",
                onClick = { onSelectLanguageTag("system") },
            )

            locales.forEach { loc ->
                LanguageRow(
                    label = loc.pickerLabel.ifBlank { "${loc.nativeName} (${loc.localizedName})" },
                    selected = selectedPreferenceTag.equals(loc.bcp47, ignoreCase = true),
                    testTag = "lang_opt_${loc.bcp47}",
                    onClick = { onSelectLanguageTag(loc.bcp47) },
                )
            }

            Spacer(modifier = Modifier.height(10.dp))
        }
    }
}

@Composable
private fun LanguageRow(
    label: String,
    selected: Boolean,
    testTag: String,
    onClick: () -> Unit,
) {
    Surface(
        shape = RoundedCornerShape(VersyxRadius.Control),
        color = if (selected) VersyxColors.Active else VersyxColors.Card,
        border = BorderStroke(1.dp, if (selected) VersyxColors.AccentLive else VersyxColors.Hairline),
        modifier = Modifier
            .fillMaxWidth()
            .clickable(onClick = onClick)
            .testTag(testTag),
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = label,
                style = MaterialTheme.typography.bodyMedium,
                color = if (selected) VersyxColors.TextPrimary else VersyxColors.TextSecondary,
                modifier = Modifier.weight(1f),
            )
            if (selected) {
                Icon(
                    imageVector = Icons.Outlined.Check,
                    contentDescription = "Selected",
                    tint = VersyxColors.AccentLive,
                    modifier = Modifier.size(18.dp),
                )
            }
        }
    }
}
