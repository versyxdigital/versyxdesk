package digital.versyx.versyxdesk.core

import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import java.util.Locale

/**
 * CompositionLocal carrying the active BCP-47 UI locale (`en`, `fr`, `it`, `de`, `pl`, `es`,
 * `pt-BR`, `ru`, `uk`, `ja`, `zh-CN`, `ko`) so switching languages live re-composes every screen
 * immediately without restarting `MainActivity`.
 */
val LocalL10nLocale = compositionLocalOf { "en" }

/**
 * Reactive localization facade backed by VersyxDesk's shared 12-locale `versyxdesk-core::i18n`
 * catalog (`3,181` keys including all 425 `mobile.*` keys and CLDR 4-form Slavic plurals).
 */
object L10n {
    @Volatile
    private var bridge: MobileCoreBridge? = null

    private val _localeFlow = MutableStateFlow("en")
    val localeFlow: StateFlow<String> = _localeFlow.asStateFlow()

    @Volatile
    var preferenceTag: String = "system"
        private set

    val activeLocaleBcp47: String
        get() = _localeFlow.value

    fun configure(
        coreBridge: MobileCoreBridge,
        preferredLocale: String? = null,
        osLocaleTag: String = Locale.getDefault().toLanguageTag(),
    ): String {
        bridge = coreBridge
        val rawPref = preferredLocale?.trim().orEmpty().ifEmpty { "system" }
        preferenceTag = rawPref
        val resolved = if (rawPref.equals("system", ignoreCase = true)) {
            runCatching { coreBridge.i18nResolveOsLocale(osLocaleTag) }.getOrDefault("en")
        } else {
            runCatching { coreBridge.i18nResolveOsLocale(rawPref) }.getOrDefault("en")
        }
        _localeFlow.value = resolved
        return resolved
    }

    fun supportedLocales(uiLocaleBcp47: String = activeLocaleBcp47): List<LocaleChoice> {
        val currentBridge = bridge ?: return FALLBACK_LOCALES
        val fetched = runCatching { currentBridge.i18nSupportedLocales(uiLocaleBcp47) }.getOrDefault(emptyList())
        return fetched.ifEmpty { FALLBACK_LOCALES }
    }

    fun systemDefaultLabel(
        uiLocaleBcp47: String = activeLocaleBcp47,
        osLocaleTag: String = Locale.getDefault().toLanguageTag(),
    ): String {
        val currentBridge = bridge
        if (currentBridge != null) {
            val detected = runCatching { currentBridge.i18nResolveOsLocale(osLocaleTag) }.getOrDefault("en")
            val label = runCatching { currentBridge.i18nSystemDefaultLabel(uiLocaleBcp47, detected) }.getOrNull()
            if (!label.isNullOrBlank()) return label
        }
        return "System Default ($activeLocaleBcp47)"
    }

    fun tr(key: String, fallback: String, localeBcp47: String = activeLocaleBcp47): String {
        val currentBridge = bridge ?: return fallback
        return runCatching { currentBridge.i18nT(localeBcp47, key) }
            .getOrNull()
            ?.takeIf { it.isNotBlank() }
            ?: fallback
    }

    fun trFmt(
        key: String,
        args: Map<String, String>,
        fallback: String,
        localeBcp47: String = activeLocaleBcp47,
    ): String {
        val currentBridge = bridge ?: return fallback
        return runCatching { currentBridge.i18nTFmt(localeBcp47, key, args) }
            .getOrNull()
            ?.takeIf { it.isNotBlank() }
            ?: fallback
    }

    fun trPlural(
        key: String,
        count: Long,
        args: Map<String, String> = emptyMap(),
        fallback: String,
        localeBcp47: String = activeLocaleBcp47,
    ): String {
        val currentBridge = bridge ?: return fallback
        return runCatching { currentBridge.i18nTPlural(localeBcp47, key, count, args) }
            .getOrNull()
            ?.takeIf { it.isNotBlank() }
            ?: fallback
    }

    /** Composable helper that subscribes to [LocalL10nLocale] so text updates immediately on switch. */
    @Composable
    fun string(key: String, fallback: String): String {
        val locale = LocalL10nLocale.current
        return tr(key, fallback, locale)
    }

    @Composable
    fun stringFmt(key: String, args: Map<String, String>, fallback: String): String {
        val locale = LocalL10nLocale.current
        return trFmt(key, args, fallback, locale)
    }

    @Composable
    fun stringPlural(
        key: String,
        count: Long,
        args: Map<String, String> = emptyMap(),
        fallback: String,
    ): String {
        val locale = LocalL10nLocale.current
        return trPlural(key, count, args, fallback, locale)
    }

    val FALLBACK_LOCALES: List<LocaleChoice> = listOf(
        LocaleChoice("en", "English", "English", "English", "English"),
        LocaleChoice("fr", "Français", "French", "French", "Français (French)"),
        LocaleChoice("it", "Italiano", "Italian", "Italian", "Italiano (Italian)"),
        LocaleChoice("de", "Deutsch", "German", "German", "Deutsch (German)"),
        LocaleChoice("pl", "Polski", "Polish", "Polish", "Polski (Polish)"),
        LocaleChoice("es", "Español", "Spanish", "Spanish", "Español (Spanish)"),
        LocaleChoice("pt-BR", "Português — Brasil", "Portuguese (Brazil)", "Portuguese — Brazil", "Português — Brasil (Portuguese — Brazil)"),
        LocaleChoice("ru", "Русский", "Russian", "Russian", "Русский (Russian)"),
        LocaleChoice("uk", "Українська", "Ukrainian", "Ukrainian", "Українська (Ukrainian)"),
        LocaleChoice("ja", "日本語", "Japanese", "Japanese", "日本語 (Japanese)"),
        LocaleChoice("zh-CN", "简体中文", "Simplified Chinese", "Simplified Chinese", "简体中文 (Simplified Chinese)"),
        LocaleChoice("ko", "한국어", "Korean", "Korean", "한국어 (Korean)"),
    )
}
