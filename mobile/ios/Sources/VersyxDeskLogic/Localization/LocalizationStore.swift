import Combine
import Foundation

/// Exhaustive typed registry of all 76 `mobile.*` localization keys defined in
/// `crates/versyxdesk-core/src/i18n/keys.rs` across all 12 production locales.
public enum MobileI18nKey: String, CaseIterable, Sendable {
    // Navigation & Settings (5)
    case navMissionControl = "mobile.nav.mission_control"
    case navCompanion = "mobile.nav.companion"
    case navSettings = "mobile.nav.settings"
    case navLanguage = "mobile.nav.language"
    case navLanguagePickerTitle = "mobile.nav.language_picker_title"

    // Input Modes, Virtual Mouse & Keyboard Bar (16)
    case inputTrackpad = "mobile.input.trackpad"
    case inputDirectTouch = "mobile.input.direct_touch"
    case inputVirtualMouse = "mobile.input.virtual_mouse"
    case inputKeyboard = "mobile.input.keyboard"
    case inputModeInput = "mobile.input.mode_input"
    case inputModeShortcuts = "mobile.input.mode_shortcuts"
    case inputModePcKeys = "mobile.input.mode_pc_keys"
    case inputMouseLmb = "mobile.input.mouse_lmb"
    case inputMouseMmb = "mobile.input.mouse_mmb"
    case inputMouseRmb = "mobile.input.mouse_rmb"
    case inputDragLock = "mobile.input.drag_lock"
    case inputDragLockActive = "mobile.input.drag_lock_active"
    case inputScrollStrip = "mobile.input.scroll_strip"
    case inputViewOnlyBanner = "mobile.input.view_only_banner"
    case inputPointerCaptured = "mobile.input.pointer_captured"
    case inputPointerReleaseHint = "mobile.input.pointer_release_hint"

    // Gaming Keymap Editor & Physical Peripherals (22)
    case keymapTitle = "mobile.keymap.title"
    case keymapEditLayout = "mobile.keymap.edit_layout"
    case keymapDoneEditing = "mobile.keymap.done_editing"
    case keymapProfiles = "mobile.keymap.profiles"
    case keymapNewProfile = "mobile.keymap.new_profile"
    case keymapImportProfile = "mobile.keymap.import_profile"
    case keymapExportProfile = "mobile.keymap.export_profile"
    case keymapAddControl = "mobile.keymap.add_control"
    case keymapDeleteControl = "mobile.keymap.delete_control"
    case keymapControlWasd = "mobile.keymap.control_wasd"
    case keymapControlAnalogStick = "mobile.keymap.control_analog_stick"
    case keymapControlDpad = "mobile.keymap.control_dpad"
    case keymapControlKeyButton = "mobile.keymap.control_key_button"
    case keymapControlRadialMenu = "mobile.keymap.control_radial_menu"
    case keymapControlTouchLook = "mobile.keymap.control_touch_look"
    case keymapPropOpacity = "mobile.keymap.prop_opacity"
    case keymapPropSize = "mobile.keymap.prop_size"
    case keymapPropSensitivity = "mobile.keymap.prop_sensitivity"
    case keymapPropInvertY = "mobile.keymap.prop_invert_y"
    case keymapPropLabel = "mobile.keymap.prop_label"
    case peripheralsControllerConnected = "mobile.peripherals.controller_connected"
    case peripheralsStylusConnected = "mobile.peripherals.stylus_connected"

    // Session Display, Clipboard, Files, Shell & Annotations (13)
    case sessionScaleFit = "mobile.session.scale_fit"
    case sessionScaleFill = "mobile.session.scale_fill"
    case sessionMonitors = "mobile.session.monitors"
    case sessionMatchMobileDisplay = "mobile.session.match_mobile_display"
    case sessionDisplayKeepCountdown = "mobile.session.display_keep_countdown"
    case sessionClipboardSync = "mobile.session.clipboard_sync"
    case sessionClipboardSendPhoto = "mobile.session.clipboard_send_photo"
    case sessionFilesAndBrowser = "mobile.session.files_and_browser"
    case sessionUploadFromDevice = "mobile.session.upload_from_device"
    case sessionShareQueueReady = "mobile.session.share_queue_ready"
    case sessionRemoteShell = "mobile.session.remote_shell"
    case sessionAnnotationsAndChat = "mobile.session.annotations_and_chat"
    case sessionLowBandwidthAbr = "mobile.session.low_bandwidth_abr"

    // QR Pairing & Biometric Vault (8)
    case qrScanQr = "mobile.qr.scan_qr"
    case qrCameraPermissionDenied = "mobile.qr.camera_permission_denied"
    case qrOpenSettings = "mobile.qr.open_settings"
    case qrExpiredLinkWarning = "mobile.qr.expired_link_warning"
    case qrRoleAdvisoryBadge = "mobile.qr.role_advisory_badge"
    case vaultUnlockWithBiometrics = "mobile.vault.unlock_with_biometrics"
    case vaultLockedTitle = "mobile.vault.locked_title"
    case vaultBiometricInvalidatedRecovery = "mobile.vault.biometric_invalidated_recovery"

    // AI Co-Pilot Companion & Notifications (12)
    case companionEmptyTitle = "mobile.companion.empty_title"
    case companionEmptySubtitle = "mobile.companion.empty_subtitle"
    case companionPairDesktop = "mobile.companion.pair_desktop"
    case companionPairedDesktops = "mobile.companion.paired_desktops"
    case companionDesktopVaultLocked = "mobile.companion.desktop_vault_locked"
    case companionPendingApprovals = "mobile.companion.pending_approvals"
    case companionGhostPreviewBadge = "mobile.companion.ghost_preview_badge"
    case companionApprove = "mobile.companion.approve"
    case companionDeny = "mobile.companion.deny"
    case companionStopAllRuns = "mobile.companion.stop_all_runs"
    case companionNotifApprovalTitle = "mobile.companion.notif_approval_title"
    case companionNotifWatcherTitle = "mobile.companion.notif_watcher_title"
}

/// Reactive SwiftUI localization store backed by `versyxdesk-mobile-core`'s 12-locale catalog
/// (`en`, `fr`, `it`, `de`, `pl`, `es`, `pt-BR`, `ru`, `uk`, `ja`, `zh-CN`, `ko`).
/// Keeps `L10n.shared` synchronized so both SwiftUI views and non-SwiftUI helpers immediately
/// re-render when the user picks a new language or imports a `.vxdbackup`.
@MainActor
public final class LocalizationStore: ObservableObject {
    @Published public private(set) var selectedLanguageBcp47: String?
    @Published public private(set) var resolvedBcp47: String = "en"
    @Published public private(set) var supportedLocales: [LocaleInfoModel] = []
    @Published public private(set) var systemDefaultLabel: String = "System Default (English)"

    private let coreBridge: VersyxCoreBridgeProtocol
    private let detectedOsLocaleProvider: @Sendable () -> String

    public init(
        coreBridge: VersyxCoreBridgeProtocol,
        initialSavedLanguage: String? = nil,
        detectedOsLocaleProvider: @escaping @Sendable () -> String = {
            Locale.preferredLanguages.first ?? Locale.current.identifier
        }
    ) {
        self.coreBridge = coreBridge
        self.detectedOsLocaleProvider = detectedOsLocaleProvider
        applyLanguageSelection(initialSavedLanguage)
    }

    public func applyLanguageSelection(_ savedBcp47: String?) {
        let trimmed = savedBcp47?.trimmingCharacters(in: .whitespacesAndNewlines)
        let selected = (trimmed?.isEmpty == false) ? trimmed : nil
        self.selectedLanguageBcp47 = selected

        let osTag = detectedOsLocaleProvider()
        let effective = selected.map { coreBridge.resolveOsLocale($0) } ?? coreBridge.resolveOsLocale(osTag)
        self.resolvedBcp47 = effective.isEmpty ? "en" : effective

        self.supportedLocales = coreBridge.supportedLocales(uiLocaleBcp47: self.resolvedBcp47)
        self.systemDefaultLabel = coreBridge.systemDefaultLabel(
            uiLocaleBcp47: self.resolvedBcp47,
            detectedOsBcp47: osTag
        )

        let bridge = self.coreBridge
        L10n.shared.configure(
            localeBcp47: self.resolvedBcp47,
            lookup: { locale, key in
                bridge.translate(localeBcp47: locale, key: key)
            },
            formatLookup: { locale, key, args in
                bridge.translateFormatted(localeBcp47: locale, key: key, args: args)
            }
        )
    }

    public func tr(_ key: MobileI18nKey, fallback: String) -> String {
        tr(key.rawValue, fallback: fallback)
    }

    public func tr(_ key: String, fallback: String) -> String {
        if let resolved = coreBridge.translate(localeBcp47: resolvedBcp47, key: key), !resolved.isEmpty {
            return resolved
        }
        return fallback
    }

    public func trFmt(_ key: MobileI18nKey, fallback: String, args: [(String, String)]) -> String {
        trFmt(key.rawValue, fallback: fallback, args: args)
    }

    public func trFmt(_ key: String, fallback: String, args: [(String, String)]) -> String {
        if let resolved = coreBridge.translateFormatted(localeBcp47: resolvedBcp47, key: key, args: args), !resolved.isEmpty {
            return resolved
        }
        return L10n.interpolate(template: fallback, args: args)
    }

    public func trPlural(
        _ key: MobileI18nKey,
        count: UInt64,
        fallbackSingular: String,
        fallbackPlural: String,
        extraArgs: [(String, String)] = []
    ) -> String {
        var allArgs = [("count", String(count))]
        allArgs.append(contentsOf: extraArgs)
        if let resolved = coreBridge.translatePlural(
            localeBcp47: resolvedBcp47,
            key: key.rawValue,
            count: count,
            args: allArgs
        ), !resolved.isEmpty {
            return resolved
        }
        let template = count == 1 ? fallbackSingular : fallbackPlural
        return L10n.interpolate(template: template, args: allArgs)
    }
}
