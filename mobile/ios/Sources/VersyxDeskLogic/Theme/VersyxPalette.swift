import Foundation

/// Official Versyx Digital monochrome dark palette tokens (aligned with `docs/UI-GUIDE.md`).
/// "Light is the accent."
public enum VersyxPalette {
    // Surfaces
    public static let stageHex: UInt32 = 0x060606
    public static let inputHex: UInt32 = 0x0A0A0A
    public static let surfaceHex: UInt32 = 0x0E0E0E
    public static let cardHex: UInt32 = 0x111111
    public static let elevatedHex: UInt32 = 0x141414
    public static let hoverHex: UInt32 = 0x171717
    public static let activeHex: UInt32 = 0x1E1E1E
    public static let pillHoverHex: UInt32 = 0x212121

    // Hairlines
    public static let hairlineSubtleHex: UInt32 = 0x1B1B1B
    public static let hairlineHex: UInt32 = 0x222222
    public static let hairlineStrongHex: UInt32 = 0x2F2F2F

    // Ink / Typography
    public static let textPrimaryHex: UInt32 = 0xEDEDED
    public static let textSecondaryHex: UInt32 = 0xBDBDBD
    public static let textMutedHex: UInt32 = 0x9A9A9A
    public static let textDimHex: UInt32 = 0x6E6E6E

    // Restrained Functional Accents
    public static let liveGreenHex: UInt32 = 0x22C55E
    public static let emeraldGlowHex: UInt32 = 0x4ADE80
    public static let warningAmberHex: UInt32 = 0xF59E0B
    public static let errorRedHex: UInt32 = 0xEF4444
    public static let accentSkyHex: UInt32 = 0x38BDF8

    // Radii & Spacing
    public static let radiusXS: Double = 4.0
    public static let radiusSM: Double = 6.0
    public static let radiusMD: Double = 8.0
    public static let radiusLG: Double = 12.0

    // Bundled Geist & Geist Mono font names (matching App/Resources/Fonts/*.ttf)
    public static let uiFontRegular = "Geist-Regular"
    public static let uiFontMedium = "Geist-Medium"
    public static let uiFontSemiBold = "Geist-SemiBold"
    public static let uiFontBold = "Geist-Bold"
    public static let monoFontRegular = "GeistMono-Regular"
    public static let monoFontMedium = "GeistMono-Medium"
    public static let monoFontSemiBold = "GeistMono-SemiBold"
}
