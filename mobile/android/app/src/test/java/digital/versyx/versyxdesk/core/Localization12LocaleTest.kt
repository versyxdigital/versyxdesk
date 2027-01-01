package digital.versyx.versyxdesk.core

import digital.versyx.versyxdesk.FakeMobileCoreBridge
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class Localization12LocaleTest {

    @Test
    fun supportsAll12LocalesResolvesOsTagsAndFormatsPlaceholdersAndPlurals() {
        val bridge = FakeMobileCoreBridge().apply {
            customTranslations["fr" to "mobile.nav.companion"] = "Compagnon IA"
            customTranslations["ja" to "mobile.nav.companion"] = "AIコンパニオン"
            customTranslations["pl" to "mobile.companion.pending_approvals"] = "{count} oczekujące zatwierdzenia"
            customTranslations["uk" to "mobile.session.display_keep_countdown"] = "Повернення через {seconds} с"
        }

        val locales = L10n.supportedLocales("en")
        assertEquals(12, locales.size)
        val expectedCodes = listOf("en", "fr", "it", "de", "pl", "es", "pt-BR", "ru", "uk", "ja", "zh-CN", "ko")
        assertEquals(expectedCodes, locales.map { it.bcp47 })
        assertTrue(locales.first { it.bcp47 == "fr" }.pickerLabel.contains("Français"))
        assertTrue(locales.first { it.bcp47 == "ja" }.pickerLabel.contains("日本語"))

        assertEquals("fr", L10n.configure(bridge, "system", osLocaleTag = "fr-CA"))
        assertEquals("Compagnon IA", L10n.tr("mobile.nav.companion", "Co-Pilot"))

        assertEquals("ja", L10n.configure(bridge, "ja"))
        assertEquals("AIコンパニオン", L10n.tr("mobile.nav.companion", "Co-Pilot"))

        assertEquals("pl", L10n.configure(bridge, "pl"))
        assertEquals(
            "3 oczekujące zatwierdzenia",
            L10n.trPlural("mobile.companion.pending_approvals", 3L, fallback = "3 pending"),
        )

        assertEquals("uk", L10n.configure(bridge, "uk"))
        assertEquals(
            "Повернення через 12 с",
            L10n.trFmt("mobile.session.display_keep_countdown", mapOf("seconds" to "12"), fallback = "12s"),
        )

        assertTrue(L10n.systemDefaultLabel("en", osLocaleTag = "ko-KR").contains("ko"))

        // Restore English for other tests
        L10n.configure(bridge, "en")
    }
}
