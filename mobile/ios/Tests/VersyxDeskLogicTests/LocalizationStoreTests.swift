import XCTest
@testable import VersyxDeskLogic

final class LocalizationStoreTests: XCTestCase {
    @MainActor
    func testAll76MobileI18nKeysAnd12LocaleCatalogSwitch() {
        XCTAssertEqual(MobileI18nKey.allCases.count, 76, "MobileI18nKey must match all 76 mobile.* keys from versyxdesk-core")

        let bridge = MockCoreBridge()
        bridge.translationsByLocale["ja"] = [
            MobileI18nKey.navMissionControl.rawValue: "ミッションコントロール",
            MobileI18nKey.sessionDisplayKeepCountdown.rawValue: "表示モードを維持しますか？{seconds}秒後に元に戻ります"
        ]
        bridge.pluralTranslationsByLocale["ja"] = [
            MobileI18nKey.companionPendingApprovals.rawValue: ("承認待ち {count} 件", "承認待ち {count} 件")
        ]

        let store = LocalizationStore(
            coreBridge: bridge,
            initialSavedLanguage: nil,
            detectedOsLocaleProvider: { "ja-JP" }
        )
        XCTAssertEqual(store.supportedLocales.count, 12)
        XCTAssertEqual(store.resolvedBcp47, "ja")
        XCTAssertTrue(store.systemDefaultLabel.contains("Japanese"))
        XCTAssertEqual(store.tr(.navMissionControl, fallback: "Targets"), "ミッションコントロール")
        XCTAssertEqual(
            store.trFmt(.sessionDisplayKeepCountdown, fallback: "Revert in {seconds}s", args: [("seconds", "12")]),
            "表示モードを維持しますか？12秒後に元に戻ります"
        )
        XCTAssertEqual(
            store.trPlural(.companionPendingApprovals, count: 3, fallbackSingular: "{count} pending", fallbackPlural: "{count} pending"),
            "承認待ち 3 件"
        )

        // Switching explicitly to French updates resolvedBcp47 and syncs L10n.shared
        store.applyLanguageSelection("fr")
        XCTAssertEqual(store.selectedLanguageBcp47, "fr")
        XCTAssertEqual(store.resolvedBcp47, "fr")
        XCTAssertEqual(L10n.shared.currentLocale, "fr")

        // Verify picker labels follow `<Native Name> (<Localized Name>)` for non-English locales
        let frEntry = store.supportedLocales.first { $0.bcp47 == "fr" }
        XCTAssertEqual(frEntry?.pickerLabel, "Français (French)")
    }
}
