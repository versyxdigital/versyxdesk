import Foundation
import XCTest
@testable import VersyxDeskLogic

private final class MutableLocaleBox: @unchecked Sendable {
    private let lock = NSLock()
    private var value: String

    init(_ initial: String) {
        self.value = initial
    }

    func get() -> String {
        lock.lock()
        defer { lock.unlock() }
        return value
    }

    func set(_ next: String) {
        lock.lock()
        value = next
        lock.unlock()
    }
}

final class LocalizationStoreTests: XCTestCase {
    override func tearDown() {
        L10n.shared.configure(
            localeBcp47: "en",
            lookup: { _, _ in nil },
            formatLookup: { _, _, _ in nil },
            pluralLookup: { _, _, _, _ in nil }
        )
        super.tearDown()
    }

    @MainActor
    func testAll425MobileI18nKeysAnd12LocaleCatalogSwitch() {
        XCTAssertEqual(
            MobileI18nKey.allCases.count,
            425,
            "MobileI18nKey must match all 425 mobile.* keys from versyxdesk-core"
        )
        XCTAssertEqual(
            SharedI18nKey.allCases.count,
            39,
            "SharedI18nKey must expose all 39 shared common.* keys"
        )

        let bridge = MockCoreBridge()
        bridge.translationsByLocale["ja"] = [
            MobileI18nKey.navMissionControl.rawValue: "ミッションコントロール",
            MobileI18nKey.sessionDisplayKeepCountdown.rawValue: "表示モードを維持しますか？{seconds}秒後に元に戻ります",
            SharedI18nKey.done.rawValue: "完了"
        ]
        bridge.pluralTranslationsByLocale["ja"] = [
            MobileI18nKey.companionPendingApprovals.rawValue: ("承認待ち {count} 件", "承認待ち {count} 件"),
            MobileI18nKey.hostsBackupImportedCount.rawValue: ("バックアップから {count} 台の PC をインポートしました。", "バックアップから {count} 台の PC をインポートしました。")
        ]
        bridge.translationsByLocale["es"] = [
            MobileI18nKey.hostsSecurityVault.rawValue: "Bóveda de seguridad",
            MobileI18nKey.hostsAddWindowsPc.rawValue: "Añadir PC con Windows",
            MobileI18nKey.sessionTouchMode.rawValue: "Modo táctil"
        ]

        let osLocaleBox = MutableLocaleBox("ja-JP")
        let store = LocalizationStore(
            coreBridge: bridge,
            initialSavedLanguage: nil,
            detectedOsLocaleProvider: { osLocaleBox.get() }
        )
        XCTAssertEqual(store.supportedLocales.count, 12)
        XCTAssertEqual(store.resolvedBcp47, "ja")
        XCTAssertEqual(store.swiftUILocale.identifier, "ja")
        XCTAssertTrue(store.systemDefaultLabel.contains("Japanese"))
        XCTAssertEqual(store.tr(.navMissionControl, fallback: "Targets"), "ミッションコントロール")
        XCTAssertEqual(store.common(.done, fallback: "Done"), "完了")
        XCTAssertEqual(
            store.trFmt(.sessionDisplayKeepCountdown, fallback: "Revert in {seconds}s", args: [("seconds", "12")]),
            "表示モードを維持しますか？12秒後に元に戻ります"
        )
        XCTAssertEqual(
            store.trPlural(.companionPendingApprovals, count: 3, fallbackSingular: "{count} pending", fallbackPlural: "{count} pending"),
            "承認待ち 3 件"
        )
        // L10n.shared must mirror plural and shared key lookups immediately
        XCTAssertEqual(
            L10n.shared.trPlural(.hostsBackupImportedCount, count: 2, fallbackSingular: "Imported {count}", fallbackPlural: "Imported {count}"),
            "バックアップから 2 台の PC をインポートしました。"
        )
        XCTAssertEqual(L10n.shared.common(.done, fallback: "Done"), "完了")

        // Changing iOS system language while following System Default refreshes on foreground return
        osLocaleBox.set("es-ES")
        store.refreshSystemLocaleIfFollowingSystem()
        XCTAssertEqual(store.resolvedBcp47, "es")
        XCTAssertEqual(store.swiftUILocale.identifier, "es")
        XCTAssertEqual(store.tr(.hostsSecurityVault, fallback: "Security Vault"), "Bóveda de seguridad")
        XCTAssertEqual(store.tr(.hostsAddWindowsPc, fallback: "Add Windows PC"), "Añadir PC con Windows")
        XCTAssertEqual(store.tr(.sessionTouchMode, fallback: "Touch mode"), "Modo táctil")

        // Switching explicitly to French overrides system language and ignores OS locale changes
        store.applyLanguageSelection("fr")
        XCTAssertEqual(store.selectedLanguageBcp47, "fr")
        XCTAssertEqual(store.resolvedBcp47, "fr")
        XCTAssertEqual(L10n.shared.currentLocale, "fr")
        osLocaleBox.set("de-DE")
        store.refreshSystemLocaleIfFollowingSystem()
        XCTAssertEqual(store.resolvedBcp47, "fr")

        // Verify picker labels follow `<Native Name> (<Localized Name>)` for non-English locales
        let frEntry = store.supportedLocales.first { $0.bcp47 == "fr" }
        XCTAssertEqual(frEntry?.pickerLabel, "Français (French)")
    }
}
