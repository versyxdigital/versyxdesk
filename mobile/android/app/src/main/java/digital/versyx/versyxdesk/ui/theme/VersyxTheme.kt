package digital.versyx.versyxdesk.ui.theme

import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable

private val VersyxDarkColorScheme = darkColorScheme(
    primary = VersyxColors.TextPrimary,
    onPrimary = VersyxColors.Stage,
    primaryContainer = VersyxColors.Active,
    onPrimaryContainer = VersyxColors.TextPrimary,
    secondary = VersyxColors.TextSecondary,
    onSecondary = VersyxColors.Stage,
    secondaryContainer = VersyxColors.Elevated,
    onSecondaryContainer = VersyxColors.TextPrimary,
    tertiary = VersyxColors.AccentLive,
    onTertiary = VersyxColors.Stage,
    background = VersyxColors.Stage,
    onBackground = VersyxColors.TextPrimary,
    surface = VersyxColors.Surface,
    onSurface = VersyxColors.TextPrimary,
    surfaceVariant = VersyxColors.Elevated,
    onSurfaceVariant = VersyxColors.TextMuted,
    outline = VersyxColors.Hairline,
    outlineVariant = VersyxColors.HairlineSubtle,
    error = VersyxColors.AccentError,
    onError = VersyxColors.Stage,
)

private val VersyxShapes = Shapes(
    extraSmall = RoundedCornerShape(VersyxRadius.Badge),
    small = RoundedCornerShape(VersyxRadius.Control),
    medium = RoundedCornerShape(VersyxRadius.Card),
    large = RoundedCornerShape(VersyxRadius.Overlay),
    extraLarge = RoundedCornerShape(VersyxRadius.Overlay),
)

@Composable
fun VersyxTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = VersyxDarkColorScheme,
        typography = VersyxTypography,
        shapes = VersyxShapes,
        content = content,
    )
}
