import SwiftUI
import UIKit
import VersyxDeskLogic

extension Color {
    init(hex: UInt32, alpha: Double = 1.0) {
        let r = Double((hex >> 16) & 0xFF) / 255.0
        let g = Double((hex >> 8) & 0xFF) / 255.0
        let b = Double(hex & 0xFF) / 255.0
        self.init(.sRGB, red: r, green: g, blue: b, opacity: alpha)
    }
}

/// Native iOS dark design tokens paired with VersyxDesk's functional accents and monospace metrics.
enum VersyxTheme {
    // Native iOS Settings Surfaces (#000000 background, #1C1C1E inset-grouped rows, #2C2C2E elevated)
    static let stage = Color.black
    static let groupedBackground = Color(uiColor: .secondarySystemGroupedBackground)
    static let groupedElevated = Color(uiColor: .tertiarySystemGroupedBackground)

    // Session & overlay monochrome surfaces
    static let input = Color(hex: VersyxPalette.inputHex)
    static let surface = Color(uiColor: .secondarySystemGroupedBackground)
    static let card = Color(uiColor: .secondarySystemGroupedBackground)
    static let elevated = Color(uiColor: .tertiarySystemGroupedBackground)
    static let hover = Color(hex: VersyxPalette.hoverHex)
    static let active = Color(hex: VersyxPalette.activeHex)
    static let pillHover = Color(hex: VersyxPalette.pillHoverHex)

    // Hairlines
    static let hairlineSubtle = Color(uiColor: .separator).opacity(0.45)
    static let hairline = Color(uiColor: .separator)
    static let hairlineStrong = Color(hex: VersyxPalette.hairlineStrongHex)

    // Semantic Ink
    static let textPrimary = Color.primary
    static let textSecondary = Color.secondary
    static let textMuted = Color(uiColor: .secondaryLabel)
    static let textDim = Color(uiColor: .tertiaryLabel)

    // Functional Accents (reserved strictly for status, warnings, errors, and live indicators)
    static let liveGreen = Color(uiColor: .systemGreen)
    static let emeraldGlow = Color(hex: VersyxPalette.emeraldGlowHex)
    static let warningAmber = Color(uiColor: .systemOrange)
    static let errorRed = Color(uiColor: .systemRed)
    static let accentSky = Color(uiColor: .systemBlue)

    // Native iOS Section Heading (15pt semibold secondary, sentence case)
    static let sectionHeaderFont = Font.system(size: 15, weight: .semibold)

    // Radii
    static let radiusXS: CGFloat = CGFloat(VersyxPalette.radiusXS)
    static let radiusSM: CGFloat = CGFloat(VersyxPalette.radiusSM)
    static let radiusMD: CGFloat = CGFloat(VersyxPalette.radiusMD)
    static let radiusLG: CGFloat = CGFloat(VersyxPalette.radiusLG)

    // Typography (Geist & Geist Mono with automatic iOS CJK fallback)
    static func ui(_ size: CGFloat, weight: Font.Weight = .regular, relativeTo style: Font.TextStyle = .body) -> Font {
        let fontName: String
        switch weight {
        case .bold, .heavy, .black: fontName = VersyxPalette.uiFontBold
        case .semibold: fontName = VersyxPalette.uiFontSemiBold
        case .medium: fontName = VersyxPalette.uiFontMedium
        default: fontName = VersyxPalette.uiFontRegular
        }
        if UIFont(name: fontName, size: size) != nil {
            return Font.custom(fontName, size: size, relativeTo: style)
        }
        return Font.system(size: size, weight: weight, design: .default)
    }

    static func mono(_ size: CGFloat, weight: Font.Weight = .regular, relativeTo style: Font.TextStyle = .caption) -> Font {
        let fontName: String
        switch weight {
        case .semibold, .bold, .heavy, .black: fontName = VersyxPalette.monoFontSemiBold
        case .medium: fontName = VersyxPalette.monoFontMedium
        default: fontName = VersyxPalette.monoFontRegular
        }
        if UIFont(name: fontName, size: size) != nil {
            return Font.custom(fontName, size: size, relativeTo: style).monospacedDigit()
        }
        return Font.system(size: size, weight: weight, design: .monospaced).monospacedDigit()
    }
}

struct VersyxChromeButtonStyle: ButtonStyle {
    enum Variant {
        case primary
        case secondary
        case ghost
        case destructive
        case amber
    }

    let variant: Variant
    var compact: Bool = false

    func makeBody(configuration: Configuration) -> some View {
        let pressed = configuration.isPressed
        let fillColor: Color
        let borderColor: Color
        let textColor: Color

        switch variant {
        case .primary:
            fillColor = pressed ? VersyxTheme.pillHover : VersyxTheme.hover
            borderColor = VersyxTheme.hairlineStrong
            textColor = VersyxTheme.textPrimary
        case .secondary:
            fillColor = pressed ? VersyxTheme.hover : VersyxTheme.surface
            borderColor = VersyxTheme.hairline
            textColor = VersyxTheme.textSecondary
        case .ghost:
            fillColor = pressed ? VersyxTheme.hover : Color.clear
            borderColor = Color.clear
            textColor = VersyxTheme.textSecondary
        case .destructive:
            fillColor = pressed ? VersyxTheme.errorRed.opacity(0.24) : VersyxTheme.errorRed.opacity(0.14)
            borderColor = VersyxTheme.errorRed.opacity(0.45)
            textColor = VersyxTheme.errorRed
        case .amber:
            fillColor = pressed ? VersyxTheme.warningAmber.opacity(0.24) : VersyxTheme.warningAmber.opacity(0.14)
            borderColor = VersyxTheme.warningAmber.opacity(0.45)
            textColor = VersyxTheme.warningAmber
        }

        return configuration.label
            .font(VersyxTheme.ui(compact ? 12 : 13, weight: .medium))
            .foregroundStyle(textColor)
            .padding(.horizontal, compact ? 10 : 14)
            .padding(.vertical, compact ? 6 : 9)
            .background(
                RoundedRectangle(cornerRadius: VersyxTheme.radiusSM, style: .continuous)
                    .fill(fillColor)
            )
            .overlay(
                RoundedRectangle(cornerRadius: VersyxTheme.radiusSM, style: .continuous)
                    .strokeBorder(borderColor, lineWidth: 1)
            )
            .opacity(pressed ? 0.92 : 1.0)
    }
}
