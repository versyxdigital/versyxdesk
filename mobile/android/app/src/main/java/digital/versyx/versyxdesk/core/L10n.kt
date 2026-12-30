package digital.versyx.versyxdesk.core

import java.util.Locale

/**
 * Lightweight localization facade bridging VersyxDesk's shared 12-locale `versyxdesk-core::i18n`
 * catalog. In Milestone 26 shared desktop keys resolve via [MobileCoreBridge.i18nT] while
 * mobile-specific labels fall back cleanly to English until Milestone 27 Item 3 adds mobile keys
 * across all 12 locales.
 */
object L10n {
    @Volatile
    private var bridge: MobileCoreBridge? = null

    @Volatile
    var activeLocaleBcp47: String = "en"
        private set

    fun configure(coreBridge: MobileCoreBridge, preferredLocale: String? = null) {
        bridge = coreBridge
        val resolved = if (preferredLocale.isNullOrBlank() || preferredLocale == "system") {
            runCatching { coreBridge.i18nResolveOsLocale(Locale.getDefault().toLanguageTag()) }
                .getOrDefault("en")
        } else {
            runCatching { coreBridge.i18nResolveOsLocale(preferredLocale) }.getOrDefault("en")
        }
        activeLocaleBcp47 = resolved
    }

    fun tr(key: String, fallback: String): String {
        val currentBridge = bridge ?: return fallback
        return runCatching { currentBridge.i18nT(activeLocaleBcp47, key) }
            .getOrNull()
            ?.takeIf { it.isNotBlank() }
            ?: fallback
    }

    fun trFmt(key: String, args: Map<String, String>, fallback: String): String {
        val currentBridge = bridge ?: return fallback
        return runCatching { currentBridge.i18nTFmt(activeLocaleBcp47, key, args) }
            .getOrNull()
            ?.takeIf { it.isNotBlank() }
            ?: fallback
    }

    fun trPlural(
        key: String,
        count: Long,
        args: Map<String, String> = emptyMap(),
        fallback: String,
    ): String {
        val currentBridge = bridge ?: return fallback
        return runCatching { currentBridge.i18nTPlural(activeLocaleBcp47, key, count, args) }
            .getOrNull()
            ?.takeIf { it.isNotBlank() }
            ?: fallback
    }
}
