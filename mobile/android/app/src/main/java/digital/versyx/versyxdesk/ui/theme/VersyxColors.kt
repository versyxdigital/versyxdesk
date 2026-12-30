package digital.versyx.versyxdesk.ui.theme

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp

/**
 * Official Versyx Digital monochrome dark palette ("Light is the accent.") aligned with
 * `docs/UI-GUIDE.md`.
 */
object VersyxColors {
    val Stage = Color(0xFF060606)
    val Input = Color(0xFF0A0A0A)
    val Surface = Color(0xFF0E0E0E)
    val Card = Color(0xFF111111)
    val Elevated = Color(0xFF141414)
    val Hover = Color(0xFF171717)
    val Active = Color(0xFF1E1E1E)
    val PillHover = Color(0xFF212121)

    val HairlineSubtle = Color(0xFF1B1B1B)
    val Hairline = Color(0xFF222222)
    val HairlineStrong = Color(0xFF2F2F2F)

    val TextPrimary = Color(0xFFEDEDED)
    val TextSecondary = Color(0xFFBDBDBD)
    val TextMuted = Color(0xFF9A9A9A)
    val TextDisabled = Color(0xFF666666)

    // Functional accents used strictly sparingly.
    val AccentLive = Color(0xFF22C55E)
    val AccentWarning = Color(0xFFF59E0B)
    val AccentError = Color(0xFFEF4444)
    val AccentInfo = Color(0xFF38BDF8)

    val OverlayScrim = Color(0xCC060606)
    val FloatingSurface = Color(0xD6141414)
}

object VersyxRadius {
    val Badge = 3.dp
    val Control = 4.dp
    val Card = 6.dp
    val Overlay = 8.dp
}
