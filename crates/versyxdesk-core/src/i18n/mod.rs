//! Pure-Rust Internationalization (i18n) & Localization Foundation for VersyxDesk.
//!
//! Supports 12 BCP-47 locales (`en`, `fr`, `it`, `de`, `pl`, `es`, `pt-BR`, `ru`, `uk`, `ja`,
//! `zh-CN`, `ko`), `System Default` OS-locale detection, CLDR cardinal pluralization, single-pass
//! named `{placeholder}` interpolation, a `12 × 12` `<Native Name> (<Localized Name>)` picker
//! matrix, locale-aware formatting helpers, and a dev/QA `+35%` pseudo-locale (`qps-ploc`).
//!
//! Machine-facing protocol surfaces (MCP tool names/schemas/responses, Native v2 wire enums,
//! REST/WS/config JSON keys, technical Diagnostics keys, and internal `tracing` logs) remain
//! strictly canonical English.

pub mod catalog;
pub mod keys;
pub mod names;

use catalog::{CatalogEntry, IndexedCatalog};
use chrono::{Datelike as _, NaiveDate, NaiveDateTime, NaiveTime, Timelike as _};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::borrow::Cow;
use std::fmt;
use std::sync::LazyLock;

pub use keys::MsgKey;
pub use names::{
    english_name, format_language_picker_label, format_system_default_label, localized_name,
    native_name,
};

/// Environment variable enabling the `+35%` pseudo-locale (`qps-ploc`) in release builds for QA.
pub const ENV_ENABLE_PSEUDO_LOCALE: &str = "VERSYXDESK_ENABLE_PSEUDO_LOCALE";
/// Compatibility environment variable previously used to preview East Asian (CJK) script rows in
/// Language Picker dropdowns before Milestone 24 activated all 12 locales in production.
pub const ENV_PREVIEW_ALL_LOCALES: &str = "VERSYXDESK_PREVIEW_ALL_LOCALES";

const EN_CATALOG_JSON: &str = include_str!("../../locales/en.json");
const FR_CATALOG_JSON: &str = include_str!("../../locales/fr.json");
const IT_CATALOG_JSON: &str = include_str!("../../locales/it.json");
const DE_CATALOG_JSON: &str = include_str!("../../locales/de.json");
const PL_CATALOG_JSON: &str = include_str!("../../locales/pl.json");
const ES_CATALOG_JSON: &str = include_str!("../../locales/es.json");
const PT_BR_CATALOG_JSON: &str = include_str!("../../locales/pt-BR.json");
const RU_CATALOG_JSON: &str = include_str!("../../locales/ru.json");
const UK_CATALOG_JSON: &str = include_str!("../../locales/uk.json");
const JA_CATALOG_JSON: &str = include_str!("../../locales/ja.json");
const ZH_CN_CATALOG_JSON: &str = include_str!("../../locales/zh-CN.json");
const KO_CATALOG_JSON: &str = include_str!("../../locales/ko.json");

fn load_embedded_catalog(tag: &str, json: &str) -> IndexedCatalog {
    IndexedCatalog::from_json_str(json).unwrap_or_else(|err| {
        tracing::error!("Failed loading embedded {tag}.json catalog: {err}");
        IndexedCatalog::empty()
    })
}

static EN_CATALOG: LazyLock<IndexedCatalog> =
    LazyLock::new(|| load_embedded_catalog("en", EN_CATALOG_JSON));
static FR_CATALOG: LazyLock<IndexedCatalog> =
    LazyLock::new(|| load_embedded_catalog("fr", FR_CATALOG_JSON));
static IT_CATALOG: LazyLock<IndexedCatalog> =
    LazyLock::new(|| load_embedded_catalog("it", IT_CATALOG_JSON));
static DE_CATALOG: LazyLock<IndexedCatalog> =
    LazyLock::new(|| load_embedded_catalog("de", DE_CATALOG_JSON));
static PL_CATALOG: LazyLock<IndexedCatalog> =
    LazyLock::new(|| load_embedded_catalog("pl", PL_CATALOG_JSON));
static ES_CATALOG: LazyLock<IndexedCatalog> =
    LazyLock::new(|| load_embedded_catalog("es", ES_CATALOG_JSON));
static PT_BR_CATALOG: LazyLock<IndexedCatalog> =
    LazyLock::new(|| load_embedded_catalog("pt-BR", PT_BR_CATALOG_JSON));
static RU_CATALOG: LazyLock<IndexedCatalog> =
    LazyLock::new(|| load_embedded_catalog("ru", RU_CATALOG_JSON));
static UK_CATALOG: LazyLock<IndexedCatalog> =
    LazyLock::new(|| load_embedded_catalog("uk", UK_CATALOG_JSON));
static JA_CATALOG: LazyLock<IndexedCatalog> =
    LazyLock::new(|| load_embedded_catalog("ja", JA_CATALOG_JSON));
static ZH_CN_CATALOG: LazyLock<IndexedCatalog> =
    LazyLock::new(|| load_embedded_catalog("zh-CN", ZH_CN_CATALOG_JSON));
static KO_CATALOG: LazyLock<IndexedCatalog> =
    LazyLock::new(|| load_embedded_catalog("ko", KO_CATALOG_JSON));

/// All 12 VersyxDesk target locales (English baseline + 11 localized languages).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Locale {
    #[default]
    En,
    Fr,
    It,
    De,
    Pl,
    Es,
    PtBr,
    Ru,
    Uk,
    Ja,
    ZhCn,
    Ko,
}

impl Locale {
    /// Canonical display order for all 12 supported locales (English first, then alphabetical by
    /// canonical native/Latin script order with Cyrillic and CJK cleanly grouped).
    pub const ALL: [Locale; 12] = [
        Locale::En,
        Locale::De,
        Locale::Es,
        Locale::Fr,
        Locale::It,
        Locale::Pl,
        Locale::PtBr,
        Locale::Ru,
        Locale::Uk,
        Locale::Ja,
        Locale::ZhCn,
        Locale::Ko,
    ];

    /// Canonical BCP-47 language tag persisted in `config.json` / `host.json` / IPC.
    pub const fn bcp47(self) -> &'static str {
        match self {
            Locale::En => "en",
            Locale::Fr => "fr",
            Locale::It => "it",
            Locale::De => "de",
            Locale::Pl => "pl",
            Locale::Es => "es",
            Locale::PtBr => "pt-BR",
            Locale::Ru => "ru",
            Locale::Uk => "uk",
            Locale::Ja => "ja",
            Locale::ZhCn => "zh-CN",
            Locale::Ko => "ko",
        }
    }

    /// Locale tag passed to `gpui_component::set_locale(...)`.
    ///
    /// `gpui-component 1.1.0` bundles built-in UI strings for `en`, `es`, `fr`, `ja`, `ko`,
    /// `pt-BR`, `ru`, `uk`, and `zh-CN`, falling back gracefully to `en` for `de`, `it`, and `pl`.
    pub const fn gpui_component_tag(self) -> &'static str {
        match self {
            Locale::En => "en",
            Locale::Fr => "fr",
            Locale::Es => "es",
            Locale::PtBr => "pt-BR",
            Locale::Ru => "ru",
            Locale::Uk => "uk",
            Locale::Ja => "ja",
            Locale::ZhCn => "zh-CN",
            Locale::Ko => "ko",
            Locale::De | Locale::It | Locale::Pl => "en",
        }
    }

    /// Whether this locale currently has 100% verified catalog coverage for production pickers.
    ///
    /// Milestone 21 enabled `En`; Milestone 23 enabled all 8 European locales (`Fr`, `It`, `De`,
    /// `Pl`, `Es`, `PtBr`, `Ru`, `Uk`); Milestone 24 enables all 3 East Asian (CJK) locales
    /// (`Ja`, `ZhCn`, `Ko`), completing all 12 supported production languages.
    pub const fn is_production_ready(self) -> bool {
        let _ = self;
        true
    }

    /// Returns locales shown in the Language Picker dropdown.
    ///
    /// All 12 supported locales are production-ready; `include_dev_preview` is retained for
    /// backward compatibility with `ENV_PREVIEW_ALL_LOCALES`.
    pub fn selectable_locales(include_dev_preview: bool) -> Vec<Locale> {
        if include_dev_preview {
            Locale::ALL.to_vec()
        } else {
            Locale::ALL
                .into_iter()
                .filter(|l| l.is_production_ready())
                .collect()
        }
    }

    /// Strict BCP-47 parser for persisted preferences and API inputs (case-insensitive, accepts
    /// `-` or `_` separator).
    pub fn parse_bcp47(raw: &str) -> Option<Locale> {
        let normalized = raw.trim().replace('_', "-").to_ascii_lowercase();
        match normalized.as_str() {
            "en" | "en-us" | "en-gb" => Some(Locale::En),
            "fr" | "fr-fr" => Some(Locale::Fr),
            "it" | "it-it" => Some(Locale::It),
            "de" | "de-de" => Some(Locale::De),
            "pl" | "pl-pl" => Some(Locale::Pl),
            "es" | "es-es" => Some(Locale::Es),
            "pt-br" | "pt" => Some(Locale::PtBr),
            "ru" | "ru-ru" => Some(Locale::Ru),
            "uk" | "uk-ua" => Some(Locale::Uk),
            "ja" | "ja-jp" => Some(Locale::Ja),
            "zh-cn" | "zh-hans" | "zh-hans-cn" | "zh-sg" | "zh-hans-sg" | "zh" => {
                Some(Locale::ZhCn)
            }
            "ko" | "ko-kr" => Some(Locale::Ko),
            _ => None,
        }
    }

    /// Maps an arbitrary OS locale identifier (e.g. `"de-AT"`, `"fr-CA"`, `"es-419"`,
    /// `"zh-Hans-CN"`, `"pt_BR.UTF-8"`, `"uk_UA"`) to a supported `Locale`, returning `None`
    /// when the language is outside VersyxDesk's 12 supported locales.
    pub fn try_from_os_tag(raw: &str) -> Option<Locale> {
        // Strip POSIX encoding / modifier suffixes like `.UTF-8` or `@euro`.
        let stripped = raw
            .trim()
            .split(['.', '@'])
            .next()
            .unwrap_or("")
            .trim();
        if stripped.is_empty() {
            return None;
        }
        let normalized = stripped.replace('_', "-").to_ascii_lowercase();
        if let Some(exact) = Locale::parse_bcp47(&normalized) {
            return Some(exact);
        }
        let mut parts = normalized.split('-');
        let primary = parts.next().unwrap_or("");
        let rest: Vec<&str> = parts.collect();
        match primary {
            "en" => Some(Locale::En),
            "fr" => Some(Locale::Fr),
            "it" => Some(Locale::It),
            "de" => Some(Locale::De),
            "pl" => Some(Locale::Pl),
            "es" => Some(Locale::Es),
            "pt" => Some(Locale::PtBr),
            "ru" => Some(Locale::Ru),
            "uk" => Some(Locale::Uk),
            "ja" => Some(Locale::Ja),
            "ko" => Some(Locale::Ko),
            "zh" => {
                // Keep Traditional-only tags (`zh-Hant`, `zh-TW`, `zh-HK`, `zh-MO`) unmapped
                // rather than surprising Traditional readers with Simplified UI.
                let is_traditional = rest
                    .iter()
                    .any(|seg| matches!(*seg, "hant" | "tw" | "hk" | "mo"));
                if is_traditional {
                    None
                } else {
                    Some(Locale::ZhCn)
                }
            }
            _ => None,
        }
    }

    /// Maps an arbitrary OS locale identifier to the best matching VersyxDesk `Locale`, falling
    /// back to `Locale::En` for unsupported languages.
    pub fn from_os_tag(raw: &str) -> Locale {
        Self::try_from_os_tag(raw).unwrap_or(Locale::En)
    }

    /// Windows DirectWrite fallback font family priority order layered behind bundled `Geist`.
    ///
    /// Bundled `Geist` / `Geist Mono` already include 100% native glyph coverage for Latin
    /// extended, Polish, Russian Cyrillic, and Ukrainian Cyrillic. Ordering the active CJK system
    /// font first eliminates Han-unification drift when rendering Japanese vs Simplified Chinese.
    pub const fn directwrite_fallback_families(self) -> &'static [&'static str] {
        match self {
            Locale::Ja => &["Yu Gothic UI", "Meiryo UI", "Meiryo", "Segoe UI"],
            Locale::ZhCn => &["Microsoft YaHei UI", "Microsoft YaHei", "SimSun", "Segoe UI"],
            Locale::Ko => &["Malgun Gothic", "Segoe UI"],
            Locale::En
            | Locale::Fr
            | Locale::It
            | Locale::De
            | Locale::Pl
            | Locale::Es
            | Locale::PtBr
            | Locale::Ru
            | Locale::Uk => &["Segoe UI", "Yu Gothic UI", "Microsoft YaHei UI", "Malgun Gothic"],
        }
    }
}

impl fmt::Display for Locale {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.bcp47())
    }
}

/// Persisted user language preference stored in `UiPreferences.language` and `host.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LanguagePreference {
    /// Follow the operating system's display language (falling back to English).
    #[default]
    System,
    /// Explicitly pinned BCP-47 locale.
    Locale(Locale),
    /// Dev/QA `+35%` expanded pseudo-locale (`qps-ploc`). Ignored in normal release builds.
    Pseudo,
}

impl LanguagePreference {
    pub const fn as_tag(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Locale(loc) => loc.bcp47(),
            Self::Pseudo => "qps-ploc",
        }
    }

    /// Strict parser used by REST API validation and IPC validation.
    pub fn parse_strict(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.eq_ignore_ascii_case("system") {
            return Some(Self::System);
        }
        if trimmed.eq_ignore_ascii_case("qps-ploc") {
            return Some(Self::Pseudo);
        }
        Locale::parse_bcp47(trimmed).map(Self::Locale)
    }

    /// Strips dev-only `Pseudo` back to `System` for portable backups or release safety.
    pub const fn sanitized_for_portable_storage(self) -> Self {
        match self {
            Self::Pseudo => Self::System,
            other => other,
        }
    }

    /// Normalizes a persisted preference for runtime loading: collapses `Pseudo` to `System`
    /// whenever `allow_pseudo == false` (normal release builds).
    pub const fn normalize_for_runtime(self, allow_pseudo: bool) -> Self {
        if matches!(self, Self::Pseudo) && !allow_pseudo {
            Self::System
        } else {
            self
        }
    }

    /// Validates an explicit write request (HTTP API / Host IPC): rejects `Pseudo` when
    /// `allow_pseudo == false`.
    pub fn validate_for_write(self, allow_pseudo: bool) -> Result<Self, &'static str> {
        if matches!(self, Self::Pseudo) && !allow_pseudo {
            Err("Pseudo-locale is disabled in this build.")
        } else {
            Ok(self)
        }
    }
}

impl Serialize for LanguagePreference {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_tag())
    }
}

impl<'de> Deserialize<'de> for LanguagePreference {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        LanguagePreference::parse_strict(&raw).ok_or_else(|| {
            serde::de::Error::custom(format!(
                "unsupported language tag \"{raw}\" (expected \"system\" or a supported BCP-47 locale)"
            ))
        })
    }
}

/// Resilient serde deserializer for disk configs (`config.json`, `host.json`, `HostSnapshot`)
/// so unknown, corrupt, or future language tags safely fall back to `LanguagePreference::System`.
pub fn deserialize_language_preference_or_default<'de, D>(
    deserializer: D,
) -> Result<LanguagePreference, D::Error>
where
    D: Deserializer<'de>,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(val).unwrap_or_default())
}

/// Concrete runtime language resolved from `LanguagePreference` + OS locale + feature gates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ResolvedLanguage {
    pub locale: Locale,
    pub pseudo: bool,
}

impl Default for ResolvedLanguage {
    fn default() -> Self {
        Self {
            locale: Locale::En,
            pseudo: false,
        }
    }
}

impl ResolvedLanguage {
    pub const ENGLISH: Self = Self {
        locale: Locale::En,
        pseudo: false,
    };

    pub const fn new(locale: Locale) -> Self {
        Self {
            locale,
            pseudo: false,
        }
    }

    pub const fn pseudo() -> Self {
        Self {
            locale: Locale::En,
            pseudo: true,
        }
    }
}

fn env_flag_enabled(var: &str) -> bool {
    std::env::var(var)
        .ok()
        .map(|v| {
            let t = v.trim();
            t == "1"
                || t.eq_ignore_ascii_case("true")
                || t.eq_ignore_ascii_case("yes")
                || t.eq_ignore_ascii_case("on")
        })
        .unwrap_or(false)
}

/// Returns `true` when the `+35%` QA pseudo-locale (`qps-ploc`) is permitted in this process
/// (always enabled in debug builds; opt-in via `VERSYXDESK_ENABLE_PSEUDO_LOCALE=1` in release).
pub fn is_pseudo_locale_allowed() -> bool {
    cfg!(debug_assertions) || env_flag_enabled(ENV_ENABLE_PSEUDO_LOCALE)
}

/// Compatibility helper for `VERSYXDESK_PREVIEW_ALL_LOCALES=1`, previously used to expose East
/// Asian (CJK) script rows in Language Picker dropdowns before Milestone 24 activated all 12
/// locales in production.
pub fn is_dev_locale_preview_enabled() -> bool {
    env_flag_enabled(ENV_PREVIEW_ALL_LOCALES)
}

/// Returns `true` only when dev preview is enabled AND at least one locale in `Locale::ALL` is
/// still gated out of production pickers (so once all 12 locales are production-ready, neither
/// Client nor Host Card displays a stale preview banner).
pub fn should_show_dev_locale_preview_hint(allow_preview: bool) -> bool {
    allow_preview && Locale::ALL.iter().any(|l| !l.is_production_ready())
}

/// Parses a Windows `GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, ...)` double-NUL-terminated
/// UTF-16 buffer and returns the first supported VersyxDesk `Locale` in priority order.
pub fn resolve_locale_from_windows_mui_list(wide_buf: &[u16]) -> Option<Locale> {
    let mut start = 0usize;
    while start < wide_buf.len() {
        let mut end = start;
        while end < wide_buf.len() && wide_buf[end] != 0 {
            end += 1;
        }
        if end == start {
            // Double-NUL terminator reached.
            break;
        }
        let tag = String::from_utf16_lossy(&wide_buf[start..end]);
        if let Some(loc) = Locale::try_from_os_tag(&tag) {
            return Some(loc);
        }
        start = end + 1;
    }
    None
}

/// Resolves a POSIX locale from ordered `LC_ALL` / `LC_MESSAGES` / `LANG` candidates, skipping
/// empty values and `C` / `POSIX` (including `C.UTF-8` / `POSIX.UTF-8`).
pub fn resolve_locale_from_unix_env(candidates: &[Option<&str>]) -> Locale {
    for val in candidates.iter().flatten() {
        let trimmed = val.trim();
        let base = trimmed.split(['.', '@']).next().unwrap_or("").trim();
        if base.is_empty()
            || base.eq_ignore_ascii_case("C")
            || base.eq_ignore_ascii_case("POSIX")
        {
            continue;
        }
        return Locale::from_os_tag(trimmed);
    }
    Locale::En
}

/// Detects the current user's OS display language without initializing COM/WinRT.
///
/// On Windows, queries the user's MUI Display Language list first (`GetUserPreferredUILanguages`)
/// so a user running English Windows with a European Regional Format still resolves to English,
/// falling back to `GetUserDefaultLocaleName` only if MUI enumeration fails.
pub fn detect_system_locale() -> Locale {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Globalization::{
            GetUserDefaultLocaleName, GetUserPreferredUILanguages, MUI_LANGUAGE_NAME,
        };
        use windows::core::PWSTR;

        const MAX_MUI_BUF_UNITS: u32 = 4096;
        let mut num_langs: u32 = 0;
        let mut buf_len: u32 = 0;
        if unsafe {
            GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut num_langs, None, &mut buf_len)
        }
        .is_ok()
            && num_langs > 0
            && buf_len > 1
            && buf_len <= MAX_MUI_BUF_UNITS
        {
            let mut wide = vec![0u16; buf_len as usize];
            let mut actual_len = buf_len;
            let mut actual_langs: u32 = 0;
            if unsafe {
                GetUserPreferredUILanguages(
                    MUI_LANGUAGE_NAME,
                    &mut actual_langs,
                    Some(PWSTR(wide.as_mut_ptr())),
                    &mut actual_len,
                )
            }
            .is_ok()
                && actual_langs > 0
            {
                let used = (actual_len as usize).min(wide.len());
                if let Some(loc) = resolve_locale_from_windows_mui_list(&wide[..used]) {
                    return loc;
                }
                return Locale::En;
            }
        }

        // Fallback when MUI query is unavailable: LOCALE_NAME_MAX_LENGTH is 85 UTF-16 units.
        let mut buf = [0u16; 85];
        let len = unsafe { GetUserDefaultLocaleName(&mut buf) };
        if len > 1 {
            let slice_len = (len as usize).min(buf.len()).saturating_sub(1);
            let tag = String::from_utf16_lossy(&buf[..slice_len]);
            return Locale::from_os_tag(&tag);
        }
        Locale::En
    }

    #[cfg(not(target_os = "windows"))]
    {
        let lc_all = std::env::var("LC_ALL").ok();
        let lc_msg = std::env::var("LC_MESSAGES").ok();
        let lang = std::env::var("LANG").ok();
        resolve_locale_from_unix_env(&[lc_all.as_deref(), lc_msg.as_deref(), lang.as_deref()])
    }
}

/// Pure resolver mapping `(pref, os_locale, allow_pseudo, allow_dev_locales)` to the concrete
/// runtime `ResolvedLanguage`.
///
/// Guarantees that un-translated locales never leak into production UI when
/// `allow_dev_locales == false` and that `Pseudo` never activates when `allow_pseudo == false`.
pub fn resolve_language_preference(
    pref: LanguagePreference,
    os_locale: Locale,
    allow_pseudo: bool,
    allow_dev_locales: bool,
) -> ResolvedLanguage {
    match pref {
        LanguagePreference::Pseudo => {
            if allow_pseudo {
                ResolvedLanguage::pseudo()
            } else {
                resolve_candidate_locale(os_locale, allow_dev_locales)
            }
        }
        LanguagePreference::System => resolve_candidate_locale(os_locale, allow_dev_locales),
        LanguagePreference::Locale(loc) => resolve_candidate_locale(loc, allow_dev_locales),
    }
}

fn resolve_candidate_locale(candidate: Locale, allow_dev_locales: bool) -> ResolvedLanguage {
    if allow_dev_locales || candidate.is_production_ready() {
        ResolvedLanguage::new(candidate)
    } else {
        ResolvedLanguage::ENGLISH
    }
}

/// Resolves `pref` using the current process's detected OS locale and dev/QA gates.
pub fn resolve_runtime_language(pref: LanguagePreference, os_locale: Locale) -> ResolvedLanguage {
    resolve_language_preference(
        pref,
        os_locale,
        is_pseudo_locale_allowed(),
        is_dev_locale_preview_enabled(),
    )
}

/// CLDR cardinal plural categories required across all 12 VersyxDesk locales.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PluralCategory {
    One,
    Few,
    Many,
    Other,
}

/// Returns the CLDR cardinal plural category for integer `n` in `locale`.
///
/// Follows Unicode CLDR cardinal rules:
/// - `En`, `De`, `It`, `Es`: `one` (`n == 1`), `other`
/// - `Fr`, `PtBr`: `one` (`n == 0 || n == 1`), `other`
/// - `Pl`: `one` (`n == 1`), `few` (`2..=4` mod 10, not `12..=14` mod 100), `many` (all other ints)
/// - `Ru`, `Uk`: `one` (`1` mod 10, not `11` mod 100), `few` (`2..=4` mod 10, not `12..=14` mod 100),
///   `many` (all other ints)
/// - `Ja`, `ZhCn`, `Ko`: `other`
pub const fn plural_category(locale: Locale, n: u64) -> PluralCategory {
    let mod10 = n % 10;
    let mod100 = n % 100;
    match locale {
        Locale::En | Locale::De | Locale::It | Locale::Es => {
            if n == 1 {
                PluralCategory::One
            } else {
                PluralCategory::Other
            }
        }
        Locale::Fr | Locale::PtBr => {
            if n <= 1 {
                PluralCategory::One
            } else {
                PluralCategory::Other
            }
        }
        Locale::Pl => {
            if n == 1 {
                PluralCategory::One
            } else if matches!(mod10, 2..=4) && !matches!(mod100, 12..=14) {
                PluralCategory::Few
            } else {
                PluralCategory::Many
            }
        }
        Locale::Ru | Locale::Uk => {
            if mod10 == 1 && mod100 != 11 {
                PluralCategory::One
            } else if matches!(mod10, 2..=4) && !matches!(mod100, 12..=14) {
                PluralCategory::Few
            } else {
                PluralCategory::Many
            }
        }
        Locale::Ja | Locale::ZhCn | Locale::Ko => PluralCategory::Other,
    }
}

/// Required CLDR plural forms enforced by catalog parity validation for `locale`.
pub const fn required_plural_categories(locale: Locale) -> &'static [PluralCategory] {
    match locale {
        Locale::En | Locale::Fr | Locale::It | Locale::De | Locale::Es | Locale::PtBr => {
            &[PluralCategory::One, PluralCategory::Other]
        }
        Locale::Pl | Locale::Ru | Locale::Uk => &[
            PluralCategory::One,
            PluralCategory::Few,
            PluralCategory::Many,
            PluralCategory::Other,
        ],
        Locale::Ja | Locale::ZhCn | Locale::Ko => &[PluralCategory::Other],
    }
}

fn catalog_for_locale(locale: Locale) -> Option<&'static IndexedCatalog> {
    // All 12 locale catalogs are embedded and parsed lazily on first use via
    // `LazyLock<IndexedCatalog>` so inactive locales incur zero startup latency and zero heap
    // memory; `lookup_plural_template_in` still guarantees English CLDR plural fallback if an
    // empty/missing catalog is ever encountered.
    match locale {
        Locale::En => Some(&EN_CATALOG),
        Locale::Fr => Some(&FR_CATALOG),
        Locale::It => Some(&IT_CATALOG),
        Locale::De => Some(&DE_CATALOG),
        Locale::Pl => Some(&PL_CATALOG),
        Locale::Es => Some(&ES_CATALOG),
        Locale::PtBr => Some(&PT_BR_CATALOG),
        Locale::Ru => Some(&RU_CATALOG),
        Locale::Uk => Some(&UK_CATALOG),
        Locale::Ja => Some(&JA_CATALOG),
        Locale::ZhCn => Some(&ZH_CN_CATALOG),
        Locale::Ko => Some(&KO_CATALOG),
    }
}

fn lookup_text_template(locale: Locale, key: MsgKey) -> &'static str {
    let primary = catalog_for_locale(locale).and_then(|c| c.get(key));
    let entry = primary.or_else(|| EN_CATALOG.get(key));
    match entry {
        Some(CatalogEntry::Text(s)) => s.as_str(),
        Some(CatalogEntry::Plural(forms)) => {
            forms.select(PluralCategory::Other).unwrap_or(key.key())
        }
        None => key.key(),
    }
}

fn lookup_plural_template_in(
    primary_catalog: Option<&IndexedCatalog>,
    locale: Locale,
    key: MsgKey,
    count: u64,
) -> &str {
    if let Some(entry) = primary_catalog.and_then(|c| c.get(key)) {
        let cat = plural_category(locale, count);
        match entry {
            CatalogEntry::Plural(forms) => {
                if let Some(s) = forms.select(cat) {
                    return s;
                }
            }
            CatalogEntry::Text(s) => return s.as_str(),
        }
    }
    let en_cat = plural_category(Locale::En, count);
    match EN_CATALOG.get(key) {
        Some(CatalogEntry::Plural(forms)) => forms.select(en_cat).unwrap_or(key.key()),
        Some(CatalogEntry::Text(s)) => s.as_str(),
        None => key.key(),
    }
}

fn lookup_plural_template(locale: Locale, key: MsgKey, count: u64) -> &'static str {
    lookup_plural_template_in(catalog_for_locale(locale), locale, key, count)
}

fn unescape_braces(text: &str) -> String {
    text.replace("{{", "{").replace("}}", "}")
}

/// Looks up a static message string for `lang` with zero heap allocation on the common path.
///
/// Unescapes literal `{{` / `}}` braces for consistency with `t_fmt()`. In dev/QA pseudo-locale
/// mode (`lang.pseudo == true`), returns the `+35%` expanded pseudo form.
pub fn t(lang: ResolvedLanguage, key: MsgKey) -> Cow<'static, str> {
    let raw = lookup_text_template(lang.locale, key);
    if lang.pseudo {
        let pseudo = pseudo_localize(raw);
        if pseudo.contains("{{") || pseudo.contains("}}") {
            Cow::Owned(unescape_braces(&pseudo))
        } else {
            Cow::Owned(pseudo)
        }
    } else if raw.contains("{{") || raw.contains("}}") {
        Cow::Owned(unescape_braces(raw))
    } else {
        Cow::Borrowed(raw)
    }
}

/// Looks up a parameterized message and interpolates named `{placeholder}` tokens in a single
/// non-recursive pass (supporting arbitrary non-English / SOV word order).
pub fn t_fmt(lang: ResolvedLanguage, key: MsgKey, args: &[(&str, &str)]) -> String {
    let raw = lookup_text_template(lang.locale, key);
    if lang.pseudo {
        let pseudo_tpl = pseudo_localize(raw);
        interpolate_single_pass(&pseudo_tpl, args)
    } else {
        interpolate_single_pass(raw, args)
    }
}

/// Looks up a CLDR-pluralized message for `count`, automatically providing `{count}` (formatted
/// with locale-appropriate grouping) alongside any additional named `args`.
pub fn t_plural(
    lang: ResolvedLanguage,
    key: MsgKey,
    count: u64,
    args: &[(&str, &str)],
) -> String {
    let raw = lookup_plural_template(lang.locale, key, count);
    let count_str = format_integer(lang.locale, count);
    let mut full_args: Vec<(&str, &str)> = Vec::with_capacity(args.len() + 1);
    full_args.push(("count", count_str.as_str()));
    for &(k, v) in args {
        if k != "count" {
            full_args.push((k, v));
        }
    }
    if lang.pseudo {
        let pseudo_tpl = pseudo_localize(raw);
        interpolate_single_pass(&pseudo_tpl, &full_args)
    } else {
        interpolate_single_pass(raw, &full_args)
    }
}

/// Single-pass `{name}` template interpolation.
///
/// - Substitutes each `{name}` once without re-scanning inserted argument values.
/// - Unescapes `{{` -> `{` and `}}` -> `}`.
/// - Leaves unknown placeholders verbatim rather than panicking.
pub fn interpolate_single_pass(template: &str, args: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let bytes = template.as_bytes();
    let mut i = 0usize;
    let mut chunk_start = 0usize;

    while i < bytes.len() {
        match bytes[i] {
            b'{' => {
                out.push_str(&template[chunk_start..i]);
                if i + 1 < bytes.len() && bytes[i + 1] == b'{' {
                    out.push('{');
                    i += 2;
                    chunk_start = i;
                    continue;
                }
                let start = i + 1;
                let mut end = start;
                while end < bytes.len() && bytes[end] != b'}' {
                    end += 1;
                }
                if end < bytes.len() {
                    let name = &template[start..end];
                    if let Some((_, val)) = args.iter().find(|(k, _)| *k == name) {
                        out.push_str(val);
                    } else {
                        out.push('{');
                        out.push_str(name);
                        out.push('}');
                    }
                    i = end + 1;
                    chunk_start = i;
                } else {
                    out.push_str(&template[i..]);
                    return out;
                }
            }
            b'}' if i + 1 < bytes.len() && bytes[i + 1] == b'}' => {
                out.push_str(&template[chunk_start..i]);
                out.push('}');
                i += 2;
                chunk_start = i;
            }
            _ => i += 1,
        }
    }
    if chunk_start < bytes.len() {
        out.push_str(&template[chunk_start..]);
    }
    out
}

/// Deterministic `+35%` pseudo-locale (`qps-ploc`) transformer for layout expansion stress QA.
///
/// - Preserves `{placeholder}` tokens and `{{`/`}}` escapes verbatim so interpolation remains valid.
/// - Converts visible ASCII letters to legible accented Latin glyphs supported natively by `Geist`.
/// - Wraps output in `[` … `]` and appends expansion characters targeting ~35% length growth so
///   clipped buttons, unwrapped labels, or TopBar drag-zone regressions surface immediately.
pub fn pseudo_localize(template: &str) -> String {
    if template.is_empty() {
        return String::new();
    }
    let mut body = String::with_capacity(template.len() * 2 + 8);
    let mut visible_chars = 0usize;
    let bytes = template.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'{' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'{' {
                body.push_str("{{");
                visible_chars += 1;
                i += 2;
                continue;
            }
            let mut end = i + 1;
            while end < bytes.len() && bytes[end] != b'}' {
                end += 1;
            }
            if end < bytes.len() {
                body.push_str(&template[i..=end]);
                i = end + 1;
                continue;
            }
        }
        if bytes[i] == b'}' && i + 1 < bytes.len() && bytes[i + 1] == b'}' {
            body.push_str("}}");
            visible_chars += 1;
            i += 2;
            continue;
        }
        let ch = template[i..].chars().next().unwrap_or('\0');
        i += ch.len_utf8();
        visible_chars += 1;
        body.push(pseudo_accent_char(ch));
    }

    // Target +35% growth over visible text (counting the `[` and `]` boundary markers).
    let target_extra = visible_chars.saturating_mul(35).div_ceil(100);
    let pad_chars = target_extra.saturating_sub(2);
    let mut out = String::with_capacity(body.len() + pad_chars * 2 + 4);
    out.push('[');
    out.push_str(&body);
    if pad_chars == 1 {
        out.push('~');
    } else if pad_chars >= 2 {
        out.push(' ');
        const FILLER: &[char] = &['~', '·', 'á', 'é', 'ñ', 'ü'];
        for idx in 0..(pad_chars - 1) {
            out.push(FILLER[idx % FILLER.len()]);
        }
    }
    out.push(']');
    out
}

const fn pseudo_accent_char(ch: char) -> char {
    match ch {
        'a' => 'á',
        'A' => 'Á',
        'c' => 'ç',
        'C' => 'Ç',
        'd' => 'đ',
        'D' => 'Đ',
        'e' => 'é',
        'E' => 'É',
        'i' => 'í',
        'I' => 'Í',
        'l' => 'ł',
        'L' => 'Ł',
        'n' => 'ñ',
        'N' => 'Ñ',
        'o' => 'ó',
        'O' => 'Ó',
        's' => 'š',
        'S' => 'Š',
        'u' => 'ü',
        'U' => 'Ü',
        'y' => 'ý',
        'Y' => 'Ý',
        'z' => 'ž',
        'Z' => 'Ž',
        other => other,
    }
}

/// Locale-aware integer formatting with thousands grouping separators.
pub fn format_integer(locale: Locale, value: u64) -> String {
    let sep = match locale {
        Locale::En | Locale::Ja | Locale::ZhCn | Locale::Ko => ",",
        Locale::De | Locale::It | Locale::Es | Locale::PtBr => ".",
        Locale::Fr | Locale::Pl | Locale::Ru | Locale::Uk => "\u{202F}",
    };
    let digits = value.to_string();
    let len = digits.len();
    if len <= 3 {
        return digits;
    }
    let mut out = String::with_capacity(len + (len / 3) * sep.len());
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (len - idx).is_multiple_of(3) {
            out.push_str(sep);
        }
        out.push(ch);
    }
    out
}

/// Locale-aware fixed-precision decimal formatting (`.` vs `,` decimal mark).
///
/// Handles non-finite values cleanly (`"NaN"`, `"inf"`, `"-inf"`) and suppresses `-0` / `-0.00`
/// when negative inputs round to zero.
pub fn format_decimal(locale: Locale, value: f64, decimals: usize) -> String {
    if value.is_nan() {
        return "NaN".to_string();
    }
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-inf".to_string()
        } else {
            "inf".to_string()
        };
    }
    let dec_sep = match locale {
        Locale::En | Locale::Ja | Locale::ZhCn | Locale::Ko => '.',
        Locale::Fr
        | Locale::It
        | Locale::De
        | Locale::Pl
        | Locale::Es
        | Locale::PtBr
        | Locale::Ru
        | Locale::Uk => ',',
    };
    let abs_formatted = format!("{:.*}", decimals, value.abs());
    let rounds_to_zero = abs_formatted
        .bytes()
        .all(|b| b == b'0' || b == b'.');
    let negative = value.is_sign_negative() && !rounds_to_zero;
    let (int_part, frac_part) = match abs_formatted.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (abs_formatted.as_str(), None),
    };
    let grouped_int = int_part
        .parse::<u64>()
        .map(|n| format_integer(locale, n))
        .unwrap_or_else(|_| int_part.to_string());
    let mut out = String::with_capacity(grouped_int.len() + decimals + 2);
    if negative {
        out.push('-');
    }
    out.push_str(&grouped_int);
    if let Some(frac) = frac_part
        && !frac.is_empty()
    {
        out.push(dec_sep);
        out.push_str(frac);
    }
    out
}

/// Locale-aware short numeric calendar date formatter across all 12 supported locales.
pub fn format_date_short(locale: Locale, date: NaiveDate) -> String {
    let y = date.year();
    let m = date.month();
    let d = date.day();
    match locale {
        Locale::En => format!("{m:02}/{d:02}/{y:04}"),
        Locale::De | Locale::Pl | Locale::Ru | Locale::Uk => format!("{d:02}.{m:02}.{y:04}"),
        Locale::Fr | Locale::It | Locale::Es | Locale::PtBr => format!("{d:02}/{m:02}/{y:04}"),
        Locale::Ja | Locale::ZhCn => format!("{y:04}/{m:02}/{d:02}"),
        Locale::Ko => format!("{y:04}.{m:02}.{d:02}"),
    }
}

/// Locale-aware short time (`HH:MM` / `h:mm AM|PM`) formatter across all 12 supported locales.
pub fn format_time_hm(locale: Locale, time: NaiveTime) -> String {
    let h = time.hour();
    let min = time.minute();
    match locale {
        Locale::En => {
            let (hour12, meridiem) = match h {
                0 => (12, "AM"),
                1..=11 => (h, "AM"),
                12 => (12, "PM"),
                _ => (h - 12, "PM"),
            };
            format!("{hour12}:{min:02} {meridiem}")
        }
        Locale::Fr
        | Locale::It
        | Locale::De
        | Locale::Pl
        | Locale::Es
        | Locale::PtBr
        | Locale::Ru
        | Locale::Uk
        | Locale::Ja
        | Locale::ZhCn
        | Locale::Ko => format!("{h:02}:{min:02}"),
    }
}

/// Locale-aware short combined date & time formatter (`<date> <time>` / `<date>, <time>`).
pub fn format_datetime_short(locale: Locale, dt: NaiveDateTime) -> String {
    let d = format_date_short(locale, dt.date());
    let t_str = format_time_hm(locale, dt.time());
    match locale {
        Locale::En | Locale::De | Locale::Pl | Locale::Ru | Locale::Uk => format!("{d}, {t_str}"),
        Locale::Fr
        | Locale::It
        | Locale::Es
        | Locale::PtBr
        | Locale::Ja
        | Locale::ZhCn
        | Locale::Ko => format!("{d} {t_str}"),
    }
}

/// Formats a human-readable localized duration (e.g., `"45 seconds"`, `"3 minutes"`, `"2 hours"`).
pub fn format_duration_short(lang: ResolvedLanguage, total_secs: u64) -> String {
    if total_secs < 60 {
        t_plural(lang, MsgKey::LangUnitSecond, total_secs, &[])
    } else if total_secs < 3600 {
        t_plural(lang, MsgKey::LangUnitMinute, total_secs / 60, &[])
    } else {
        t_plural(lang, MsgKey::LangUnitHour, total_secs / 3600, &[])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use catalog::{
        extract_placeholders, parse_catalog_json, validate_canonical_english_catalog,
        validate_locale_parity, validate_locale_quality,
    };

    /// Shared test gate verifying any translated non-English catalog passes strict parity,
    /// quality/script hygiene, and zero-unresolved-placeholder rendering across all 2,690 keys
    /// and critical CLDR plural boundaries.
    fn assert_translated_locale_complete(locale: Locale, locale_json: &str) {
        let en = validate_canonical_english_catalog(EN_CATALOG_JSON)
            .expect("en.json must pass canonical validation");
        validate_locale_quality(&en, locale, locale_json)
            .unwrap_or_else(|e| panic!("Locale {locale:?} failed quality validation: {e}"));

        // Verify the runtime loader is actually wired and populated (not silently falling back to EN).
        let runtime_catalog = catalog_for_locale(locale)
            .unwrap_or_else(|| panic!("Locale {locale:?} is not wired in catalog_for_locale()"));
        for &key in MsgKey::ALL {
            assert!(
                runtime_catalog.get(key).is_some(),
                "Locale {locale:?} runtime catalog missing MsgKey::{key:?} (\"{}\")",
                key.key()
            );
        }

        let lang = ResolvedLanguage::new(locale);
        let counts = [0u64, 1, 2, 4, 5, 11, 12, 14, 21, 22, 101, 112];
        for &key in MsgKey::ALL {
            let entry = EN_CATALOG
                .get(key)
                .unwrap_or_else(|| panic!("MsgKey::{key:?} missing from EN_CATALOG"));
            match entry {
                CatalogEntry::Text(en_tpl) => {
                    let phs = extract_placeholders(en_tpl).unwrap();
                    if phs.is_empty() {
                        let rendered = t(lang, key);
                        assert!(
                            !rendered.trim().is_empty(),
                            "locale {locale:?} t({key:?}) rendered empty"
                        );
                    } else {
                        let args: Vec<(&str, &str)> =
                            phs.iter().map(|p| (p.as_str(), "VAL")).collect();
                        let rendered = t_fmt(lang, key, &args);
                        assert!(
                            !rendered.trim().is_empty(),
                            "locale {locale:?} t_fmt({key:?}) rendered empty"
                        );
                        assert!(
                            !phs.iter().any(|p| rendered.contains(&format!("{{{p}}}"))),
                            "unresolved placeholder in {locale:?} t_fmt({key:?}): {rendered:?}"
                        );
                    }
                }
                CatalogEntry::Plural(en_forms) => {
                    let baseline = extract_placeholders(
                        en_forms
                            .exact(PluralCategory::Other)
                            .expect("other form must exist"),
                    )
                    .unwrap();
                    let extra_args: Vec<(&str, &str)> = baseline
                        .iter()
                        .filter(|p| p.as_str() != "count")
                        .map(|p| (p.as_str(), "VAL"))
                        .collect();
                    for &n in &counts {
                        let rendered = t_plural(lang, key, n, &extra_args);
                        assert!(
                            !rendered.trim().is_empty(),
                            "locale {locale:?} t_plural({key:?}, {n}) rendered empty"
                        );
                        assert!(
                            !baseline
                                .iter()
                                .any(|p| rendered.contains(&format!("{{{p}}}"))),
                            "unresolved placeholder in {locale:?} t_plural({key:?}, {n}): {rendered:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn canonical_english_catalog_is_valid_bijection() {
        let parsed = validate_canonical_english_catalog(EN_CATALOG_JSON)
            .expect("en.json must pass strict validation");
        assert_eq!(parsed.len(), MsgKey::ALL.len());
    }

    #[test]
    fn duplicate_json_keys_are_rejected() {
        let dup = r#"{"a": "one", "a": "two"}"#;
        let err = parse_catalog_json(dup).expect_err("duplicate key must fail");
        assert!(err.contains("duplicate translation key"), "got: {err}");
    }

    #[test]
    fn locale_bcp47_and_os_tag_normalization_cover_all_12_locales() {
        assert_eq!(Locale::ALL.len(), 12);
        for loc in Locale::ALL {
            assert_eq!(Locale::parse_bcp47(loc.bcp47()), Some(loc));
            assert_eq!(Locale::from_os_tag(loc.bcp47()), loc);
        }
        assert_eq!(Locale::from_os_tag("de-AT"), Locale::De);
        assert_eq!(Locale::from_os_tag("fr_CA.UTF-8"), Locale::Fr);
        assert_eq!(Locale::from_os_tag("pt_BR"), Locale::PtBr);
        assert_eq!(Locale::from_os_tag("pt-PT"), Locale::PtBr);
        assert_eq!(Locale::from_os_tag("es-419"), Locale::Es);
        assert_eq!(Locale::from_os_tag("pl-PL"), Locale::Pl);
        assert_eq!(Locale::from_os_tag("ru_RU.UTF-8"), Locale::Ru);
        assert_eq!(Locale::from_os_tag("uk-UA"), Locale::Uk);
        assert_eq!(Locale::from_os_tag("ja-JP"), Locale::Ja);
        assert_eq!(Locale::from_os_tag("zh-Hans-CN"), Locale::ZhCn);
        assert_eq!(Locale::from_os_tag("zh-SG"), Locale::ZhCn);
        assert_eq!(Locale::from_os_tag("zh-TW"), Locale::En);
        assert_eq!(Locale::from_os_tag("zh-Hant-HK"), Locale::En);
        assert_eq!(Locale::from_os_tag("ko-KR"), Locale::Ko);
        assert_eq!(Locale::from_os_tag("sv-SE"), Locale::En);
        assert_eq!(Locale::from_os_tag(""), Locale::En);
    }

    #[test]
    fn language_preference_resilient_deserialization_falls_back_to_system() {
        #[derive(Deserialize)]
        struct Wrapper {
            #[serde(default, deserialize_with = "deserialize_language_preference_or_default")]
            language: LanguagePreference,
        }

        let ok: Wrapper = serde_json::from_str(r#"{"language":"pt-BR"}"#).unwrap();
        assert_eq!(ok.language, LanguagePreference::Locale(Locale::PtBr));

        let unknown: Wrapper = serde_json::from_str(r#"{"language":"xx-ZZ"}"#).unwrap();
        assert_eq!(unknown.language, LanguagePreference::System);

        let wrong_type: Wrapper = serde_json::from_str(r#"{"language":123}"#).unwrap();
        assert_eq!(wrong_type.language, LanguagePreference::System);

        let missing: Wrapper = serde_json::from_str(r#"{}"#).unwrap();
        assert_eq!(missing.language, LanguagePreference::System);
    }

    #[test]
    fn twelve_by_twelve_language_picker_name_matrix_invariants() {
        assert_eq!(
            format_language_picker_label(Locale::De, Locale::En),
            "Deutsch (German)"
        );
        assert_eq!(format_language_picker_label(Locale::De, Locale::De), "Deutsch");
        assert_eq!(format_language_picker_label(Locale::En, Locale::En), "English");
        assert_eq!(
            format_language_picker_label(Locale::PtBr, Locale::En),
            "Português (Brasil) (Brazilian Portuguese)"
        );
        assert_eq!(
            format_language_picker_label(Locale::ZhCn, Locale::En),
            "简体中文 (Standard Chinese)"
        );
        assert_eq!(
            format_language_picker_label(Locale::De, Locale::Ja),
            "Deutsch (ドイツ語)"
        );
        assert_eq!(
            format_language_picker_label(Locale::De, Locale::ZhCn),
            "Deutsch (德语)"
        );
        assert_eq!(
            format_language_picker_label(Locale::De, Locale::Ko),
            "Deutsch (독일어)"
        );
        // No redundant "(Italiano)" when active Spanish or Portuguese uses the exact same spelling.
        assert_eq!(
            format_language_picker_label(Locale::It, Locale::Es),
            "Italiano"
        );

        for active in Locale::ALL {
            for target in Locale::ALL {
                let nat = native_name(target);
                let loc = localized_name(target, active);
                assert!(!nat.is_empty());
                assert!(!loc.is_empty());
                assert!(
                    !loc.contains('(') && !loc.contains(')'),
                    "localized_name({target:?}, {active:?}) must not contain parentheses: {loc}"
                );
                let formatted = format_language_picker_label(target, active);
                assert!(
                    !formatted.contains("))"),
                    "double nested parens in label: {formatted}"
                );
                if target == active {
                    assert_eq!(formatted, nat);
                }
            }
        }
    }

    #[test]
    fn cldr_plural_categories_for_all_12_locales() {
        // English / German / Italian / Spanish: 1 -> One, else Other
        for loc in [Locale::En, Locale::De, Locale::It, Locale::Es] {
            assert_eq!(plural_category(loc, 0), PluralCategory::Other);
            assert_eq!(plural_category(loc, 1), PluralCategory::One);
            assert_eq!(plural_category(loc, 2), PluralCategory::Other);
            assert_eq!(plural_category(loc, 21), PluralCategory::Other);
        }
        // French / Brazilian Portuguese: 0 and 1 -> One
        for loc in [Locale::Fr, Locale::PtBr] {
            assert_eq!(plural_category(loc, 0), PluralCategory::One);
            assert_eq!(plural_category(loc, 1), PluralCategory::One);
            assert_eq!(plural_category(loc, 2), PluralCategory::Other);
        }
        // Polish: 1 -> One; 2..4, 22..24 -> Few; 0, 5..21, 25..31, 112 -> Many
        assert_eq!(plural_category(Locale::Pl, 0), PluralCategory::Many);
        assert_eq!(plural_category(Locale::Pl, 1), PluralCategory::One);
        assert_eq!(plural_category(Locale::Pl, 2), PluralCategory::Few);
        assert_eq!(plural_category(Locale::Pl, 4), PluralCategory::Few);
        assert_eq!(plural_category(Locale::Pl, 5), PluralCategory::Many);
        assert_eq!(plural_category(Locale::Pl, 12), PluralCategory::Many);
        assert_eq!(plural_category(Locale::Pl, 14), PluralCategory::Many);
        assert_eq!(plural_category(Locale::Pl, 21), PluralCategory::Many);
        assert_eq!(plural_category(Locale::Pl, 22), PluralCategory::Few);
        assert_eq!(plural_category(Locale::Pl, 112), PluralCategory::Many);
        // Russian & Ukrainian: 1, 21, 101 -> One; 2..4, 22..24 -> Few; 0, 5..20, 11, 111 -> Many
        for loc in [Locale::Ru, Locale::Uk] {
            assert_eq!(plural_category(loc, 0), PluralCategory::Many);
            assert_eq!(plural_category(loc, 1), PluralCategory::One);
            assert_eq!(plural_category(loc, 2), PluralCategory::Few);
            assert_eq!(plural_category(loc, 4), PluralCategory::Few);
            assert_eq!(plural_category(loc, 5), PluralCategory::Many);
            assert_eq!(plural_category(loc, 11), PluralCategory::Many);
            assert_eq!(plural_category(loc, 12), PluralCategory::Many);
            assert_eq!(plural_category(loc, 21), PluralCategory::One);
            assert_eq!(plural_category(loc, 22), PluralCategory::Few);
            assert_eq!(plural_category(loc, 101), PluralCategory::One);
            assert_eq!(plural_category(loc, 111), PluralCategory::Many);
        }
        // CJK: always Other
        for loc in [Locale::Ja, Locale::ZhCn, Locale::Ko] {
            for n in [0, 1, 2, 5, 21] {
                assert_eq!(plural_category(loc, n), PluralCategory::Other);
            }
        }
    }

    #[test]
    fn single_pass_interpolation_supports_sov_and_prevents_recursive_expansion() {
        // SOV order: `{count}` and `{host}` can appear in any order.
        let res = interpolate_single_pass(
            "{host} で {count} 件のファイル ({{literal}})",
            &[("count", "3"), ("host", "{count}")],
        );
        assert_eq!(res, "{count} で 3 件のファイル ({literal})");
    }

    #[test]
    fn pseudo_localize_preserves_placeholders_and_expands_visible_length() {
        let tpl = "Display language set to {language}";
        let pseudo = pseudo_localize(tpl);
        assert!(pseudo.starts_with('[') && pseudo.ends_with(']'));
        assert!(pseudo.contains("{language}"), "placeholder mangled: {pseudo}");
        assert_eq!(
            extract_placeholders(&pseudo).unwrap(),
            extract_placeholders(tpl).unwrap()
        );
        let normal = t_fmt(
            ResolvedLanguage::ENGLISH,
            MsgKey::LangPickerToastUpdated,
            &[("language", "English")],
        );
        let rendered = t_fmt(
            ResolvedLanguage::pseudo(),
            MsgKey::LangPickerToastUpdated,
            &[("language", "English")],
        );
        assert!(rendered.contains("English"));
        assert!(
            rendered.chars().count() >= (normal.chars().count() * 125) / 100,
            "expected >=25% growth over rendered text: normal={normal:?} ({}) pseudo={rendered:?} ({})",
            normal.chars().count(),
            rendered.chars().count()
        );
        let static_plain = t(ResolvedLanguage::ENGLISH, MsgKey::LangPickerLiveReloadHint);
        let static_pseudo = t(ResolvedLanguage::pseudo(), MsgKey::LangPickerLiveReloadHint);
        assert!(
            static_pseudo.chars().count() >= (static_plain.chars().count() * 135) / 100,
            "expected >=35% growth on static text: plain={static_plain:?} ({}) pseudo={static_pseudo:?} ({})",
            static_plain.chars().count(),
            static_pseudo.chars().count()
        );
    }

    #[test]
    fn production_gate_hides_untranslated_and_pseudo_locales() {
        // Production (allow_pseudo = false, allow_dev_locales = false) enables all 12 supported
        // locales (EN + 8 European + 3 East Asian CJK) while keeping dev-only Pseudo gated.
        for ready in Locale::ALL {
            assert!(
                ready.is_production_ready(),
                "Locale::{ready:?} must be active in production"
            );
            assert_eq!(
                resolve_language_preference(
                    LanguagePreference::Locale(ready),
                    Locale::En,
                    false,
                    false
                ),
                ResolvedLanguage::new(ready)
            );
            assert_eq!(
                resolve_language_preference(LanguagePreference::System, ready, false, false),
                ResolvedLanguage::new(ready)
            );
        }
        assert_eq!(
            resolve_language_preference(LanguagePreference::Pseudo, Locale::En, false, false),
            ResolvedLanguage::ENGLISH
        );
        // Dev/QA flag enables Pseudo-Locale while preserving all 12 production locales.
        assert_eq!(
            resolve_language_preference(LanguagePreference::Locale(Locale::Ja), Locale::En, true, true),
            ResolvedLanguage::new(Locale::Ja)
        );
        assert_eq!(
            resolve_language_preference(LanguagePreference::Pseudo, Locale::En, true, false),
            ResolvedLanguage::pseudo()
        );
        assert_eq!(Locale::selectable_locales(false), Locale::ALL.to_vec());
        assert_eq!(Locale::selectable_locales(true).len(), 12);
        assert!(
            !should_show_dev_locale_preview_hint(false),
            "preview hint must stay hidden when allow_preview is false"
        );
        assert!(
            !should_show_dev_locale_preview_hint(true),
            "preview hint must stay suppressed once all 12 locales are production-ready"
        );
        for loc in Locale::ALL {
            assert_eq!(
                loc.is_production_ready(),
                catalog_for_locale(loc).is_some(),
                "Locale::{loc:?} production gate must stay 1:1 synchronized with catalog_for_locale()"
            );
        }
    }

    #[test]
    fn locale_parity_validator_catches_missing_keys_bad_placeholders_and_missing_slavic_forms() {
        let en = validate_canonical_english_catalog(EN_CATALOG_JSON).unwrap();
        // Self-parity passes.
        validate_locale_parity(&en, Locale::En, EN_CATALOG_JSON).unwrap();

        // Missing key fails.
        let err = validate_locale_parity(&en, Locale::De, "{}").unwrap_err();
        assert!(err.contains("missing key"), "got: {err}");

        // Placeholder typo fails.
        let bad_ph = EN_CATALOG_JSON.replace("{language}", "{lang_typo}");
        let err = validate_locale_parity(&en, Locale::De, &bad_ph).unwrap_err();
        assert!(err.contains("placeholder mismatch"), "got: {err}");

        // Missing Slavic `few` form fails for Polish/Russian/Ukrainian.
        let missing_few = EN_CATALOG_JSON.replace(r#""few": "{count} hosts","#, "");
        let err = validate_locale_parity(&en, Locale::Pl, &missing_few).unwrap_err();
        assert!(err.contains("missing required CLDR form"), "got: {err}");
    }

    #[test]
    fn locale_number_and_duration_formatting() {
        assert_eq!(format_integer(Locale::En, 1234567), "1,234,567");
        assert_eq!(format_integer(Locale::De, 1234567), "1.234.567");
        assert_eq!(format_integer(Locale::Fr, 1234567), "1\u{202F}234\u{202F}567");
        assert_eq!(format_decimal(Locale::En, 1234.5, 2), "1,234.50");
        assert_eq!(format_decimal(Locale::De, 1234.5, 2), "1.234,50");
        assert_eq!(
            format_duration_short(ResolvedLanguage::ENGLISH, 1),
            "1 second"
        );
        assert_eq!(
            format_duration_short(ResolvedLanguage::ENGLISH, 45),
            "45 seconds"
        );
        assert_eq!(
            format_duration_short(ResolvedLanguage::ENGLISH, 120),
            "2 minutes"
        );
    }

    #[test]
    fn untranslated_locale_plural_fallback_uses_english_plural_rules() {
        // Empty or missing catalog fallback must always use English CLDR plural rules (never
        // applying e.g. CJK `Other` for 1, French `One` for 0, or Slavic `One` for 21 onto EN).
        let empty = IndexedCatalog::empty();
        assert_eq!(
            lookup_plural_template_in(Some(&empty), Locale::Ja, MsgKey::LangUnitSecond, 1),
            "{count} second"
        );
        assert_eq!(
            lookup_plural_template_in(None, Locale::Ja, MsgKey::LangUnitSecond, 2),
            "{count} seconds"
        );
        assert_eq!(
            lookup_plural_template_in(Some(&empty), Locale::Fr, MsgKey::LangUnitSecond, 0),
            "{count} seconds"
        );
        assert_eq!(
            lookup_plural_template_in(Some(&empty), Locale::Ru, MsgKey::LangUnitSecond, 21),
            "{count} seconds"
        );
        assert_eq!(
            lookup_plural_template_in(Some(&empty), Locale::Uk, MsgKey::LangUnitHost, 21),
            "{count} hosts"
        );
        assert_eq!(
            lookup_plural_template_in(None, Locale::Ru, MsgKey::LangUnitSecond, 1),
            "{count} second"
        );
    }

    #[test]
    fn western_european_fr_de_es_catalogs_pass_full_validation_and_plural_checks() {
        assert_translated_locale_complete(Locale::Fr, FR_CATALOG_JSON);
        assert_translated_locale_complete(Locale::De, DE_CATALOG_JSON);
        assert_translated_locale_complete(Locale::Es, ES_CATALOG_JSON);

        // French CLDR: 0 and 1 are both singular (`one`), 2 is plural (`other`).
        let fr = ResolvedLanguage::new(Locale::Fr);
        assert_eq!(t_plural(fr, MsgKey::LangUnitSecond, 0, &[]), "0 seconde");
        assert_eq!(t_plural(fr, MsgKey::LangUnitSecond, 1, &[]), "1 seconde");
        assert_eq!(t_plural(fr, MsgKey::LangUnitSecond, 2, &[]), "2 secondes");
        assert!(t(fr, MsgKey::ChromeTakeoverShort).contains("Prendre la main"));
        assert!(t(fr, MsgKey::HostCurtainTitle).contains("Rideau de confidentialité"));

        // German CLDR: 1 is singular (`one`), 0 and 2 are plural (`other`).
        let de = ResolvedLanguage::new(Locale::De);
        assert_eq!(t_plural(de, MsgKey::LangUnitSecond, 0, &[]), "0 Sekunden");
        assert_eq!(t_plural(de, MsgKey::LangUnitSecond, 1, &[]), "1 Sekunde");
        assert_eq!(t_plural(de, MsgKey::LangUnitSecond, 2, &[]), "2 Sekunden");
        assert!(t(de, MsgKey::ChromeTakeoverShort).contains("Übernehmen"));
        assert!(t(de, MsgKey::HostCurtainTitle).contains("Sichtschutz"));

        // Spanish CLDR: 1 is singular (`one`), 0 and 2 are plural (`other`).
        let es = ResolvedLanguage::new(Locale::Es);
        assert_eq!(t_plural(es, MsgKey::LangUnitSecond, 0, &[]), "0 segundos");
        assert_eq!(t_plural(es, MsgKey::LangUnitSecond, 1, &[]), "1 segundo");
        assert_eq!(t_plural(es, MsgKey::LangUnitSecond, 2, &[]), "2 segundos");
        assert!(t(es, MsgKey::ChromeTakeoverShort).contains("Tomar el control"));
        assert!(t(es, MsgKey::HostCurtainTitle).contains("Cortina de privacidad"));
    }

    #[test]
    fn italian_and_brazilian_portuguese_catalogs_pass_full_validation_and_plural_checks() {
        assert_translated_locale_complete(Locale::It, IT_CATALOG_JSON);
        assert_translated_locale_complete(Locale::PtBr, PT_BR_CATALOG_JSON);

        // Italian CLDR: 1 is singular (`one`), 0 and 2 are plural (`other`).
        let it = ResolvedLanguage::new(Locale::It);
        assert_eq!(t_plural(it, MsgKey::LangUnitSecond, 0, &[]), "0 secondi");
        assert_eq!(t_plural(it, MsgKey::LangUnitSecond, 1, &[]), "1 secondo");
        assert_eq!(t_plural(it, MsgKey::LangUnitSecond, 2, &[]), "2 secondi");
        assert!(t(it, MsgKey::ChromeTakeoverShort).contains("Prendi il controllo"));
        assert!(t(it, MsgKey::HostCurtainTitle).contains("Schermo privacy"));

        // Brazilian Portuguese CLDR: 0 and 1 are both singular (`one`), 2 is plural (`other`).
        let pt = ResolvedLanguage::new(Locale::PtBr);
        assert_eq!(t_plural(pt, MsgKey::LangUnitSecond, 0, &[]), "0 segundo");
        assert_eq!(t_plural(pt, MsgKey::LangUnitSecond, 1, &[]), "1 segundo");
        assert_eq!(t_plural(pt, MsgKey::LangUnitSecond, 2, &[]), "2 segundos");
        assert!(t(pt, MsgKey::ChromeTakeoverShort).contains("Assumir o controle"));
        assert!(t(pt, MsgKey::HostCurtainTitle).contains("Cortina de privacidade"));
    }

    #[test]
    fn slavic_pl_ru_uk_catalogs_pass_full_validation_and_4form_plural_checks() {
        assert_translated_locale_complete(Locale::Pl, PL_CATALOG_JSON);
        assert_translated_locale_complete(Locale::Ru, RU_CATALOG_JSON);
        assert_translated_locale_complete(Locale::Uk, UK_CATALOG_JSON);

        // Polish 4-form CLDR: 1 -> one, 2..4/22..24 -> few, 0/5..21/112 -> many (notably 21 is `many`).
        let pl = ResolvedLanguage::new(Locale::Pl);
        assert_eq!(t_plural(pl, MsgKey::LangUnitSecond, 0, &[]), "0 sekund");
        assert_eq!(t_plural(pl, MsgKey::LangUnitSecond, 1, &[]), "1 sekunda");
        assert_eq!(t_plural(pl, MsgKey::LangUnitSecond, 2, &[]), "2 sekundy");
        assert_eq!(t_plural(pl, MsgKey::LangUnitSecond, 4, &[]), "4 sekundy");
        assert_eq!(t_plural(pl, MsgKey::LangUnitSecond, 5, &[]), "5 sekund");
        assert_eq!(t_plural(pl, MsgKey::LangUnitSecond, 12, &[]), "12 sekund");
        assert_eq!(t_plural(pl, MsgKey::LangUnitSecond, 21, &[]), "21 sekund");
        assert_eq!(t_plural(pl, MsgKey::LangUnitSecond, 22, &[]), "22 sekundy");
        assert_eq!(t_plural(pl, MsgKey::LangUnitSecond, 112, &[]), "112 sekund");
        assert_eq!(t_plural(pl, MsgKey::LangUnitHost, 1, &[]), "1 host");
        assert_eq!(t_plural(pl, MsgKey::LangUnitHost, 2, &[]), "2 hosty");
        assert_eq!(t_plural(pl, MsgKey::LangUnitHost, 5, &[]), "5 hostów");
        assert!(t(pl, MsgKey::ChromeTakeoverShort).contains("Przejmij kontrolę"));
        assert!(t(pl, MsgKey::HostCurtainTitle).contains("Kurtyna prywatności"));

        // Russian 4-form CLDR: 1/21/101 -> one, 2..4/22..24 -> few, 0/5..20/11/111 -> many.
        let ru = ResolvedLanguage::new(Locale::Ru);
        assert_eq!(t_plural(ru, MsgKey::LangUnitSecond, 0, &[]), "0 секунд");
        assert_eq!(t_plural(ru, MsgKey::LangUnitSecond, 1, &[]), "1 секунда");
        assert_eq!(t_plural(ru, MsgKey::LangUnitSecond, 2, &[]), "2 секунды");
        assert_eq!(t_plural(ru, MsgKey::LangUnitSecond, 4, &[]), "4 секунды");
        assert_eq!(t_plural(ru, MsgKey::LangUnitSecond, 5, &[]), "5 секунд");
        assert_eq!(t_plural(ru, MsgKey::LangUnitSecond, 11, &[]), "11 секунд");
        assert_eq!(t_plural(ru, MsgKey::LangUnitSecond, 21, &[]), "21 секунда");
        assert_eq!(t_plural(ru, MsgKey::LangUnitSecond, 22, &[]), "22 секунды");
        assert_eq!(t_plural(ru, MsgKey::LangUnitSecond, 101, &[]), "101 секунда");
        assert_eq!(t_plural(ru, MsgKey::LangUnitSecond, 111, &[]), "111 секунд");
        assert_eq!(t_plural(ru, MsgKey::LangUnitHost, 1, &[]), "1 хост");
        assert_eq!(t_plural(ru, MsgKey::LangUnitHost, 2, &[]), "2 хоста");
        assert_eq!(t_plural(ru, MsgKey::LangUnitHost, 5, &[]), "5 хостов");
        assert!(t(ru, MsgKey::ChromeTakeoverShort).contains("Перехватить"));
        assert!(t(ru, MsgKey::HostCurtainTitle).contains("Шторка приватности"));

        // Ukrainian 4-form CLDR: 1/21/101 -> one, 2..4/22..24 -> few, 0/5..20/11/111 -> many.
        let uk = ResolvedLanguage::new(Locale::Uk);
        assert_eq!(t_plural(uk, MsgKey::LangUnitSecond, 0, &[]), "0 секунд");
        assert_eq!(t_plural(uk, MsgKey::LangUnitSecond, 1, &[]), "1 секунда");
        assert_eq!(t_plural(uk, MsgKey::LangUnitSecond, 2, &[]), "2 секунди");
        assert_eq!(t_plural(uk, MsgKey::LangUnitSecond, 4, &[]), "4 секунди");
        assert_eq!(t_plural(uk, MsgKey::LangUnitSecond, 5, &[]), "5 секунд");
        assert_eq!(t_plural(uk, MsgKey::LangUnitSecond, 11, &[]), "11 секунд");
        assert_eq!(t_plural(uk, MsgKey::LangUnitSecond, 21, &[]), "21 секунда");
        assert_eq!(t_plural(uk, MsgKey::LangUnitSecond, 22, &[]), "22 секунди");
        assert_eq!(t_plural(uk, MsgKey::LangUnitSecond, 101, &[]), "101 секунда");
        assert_eq!(t_plural(uk, MsgKey::LangUnitSecond, 111, &[]), "111 секунд");
        // Verify Ukrainian nominative plural (`2 хости`), distinct from Russian genitive singular (`2 хоста`).
        assert_eq!(t_plural(uk, MsgKey::LangUnitHost, 1, &[]), "1 хост");
        assert_eq!(t_plural(uk, MsgKey::LangUnitHost, 2, &[]), "2 хости");
        assert_eq!(t_plural(uk, MsgKey::LangUnitHost, 5, &[]), "5 хостів");
        assert!(t(uk, MsgKey::ChromeTakeoverShort).contains("Перехопити"));
        assert!(t(uk, MsgKey::HostCurtainTitle).contains("Шторка приватності"));
    }

    #[test]
    fn east_asian_cjk_catalogs_pass_full_validation_and_plural_checks() {
        assert_translated_locale_complete(Locale::Ja, JA_CATALOG_JSON);
        assert_translated_locale_complete(Locale::ZhCn, ZH_CN_CATALOG_JSON);
        assert_translated_locale_complete(Locale::Ko, KO_CATALOG_JSON);

        // Japanese 1-form CLDR (`other`): invariant counters across 0, 1, 2, 5, 21.
        let ja = ResolvedLanguage::new(Locale::Ja);
        for (n, expected_sec, expected_host) in [
            (0, "0秒", "0台のホスト"),
            (1, "1秒", "1台のホスト"),
            (2, "2秒", "2台のホスト"),
            (5, "5秒", "5台のホスト"),
            (21, "21秒", "21台のホスト"),
        ] {
            assert_eq!(t_plural(ja, MsgKey::LangUnitSecond, n, &[]), expected_sec);
            assert_eq!(t_plural(ja, MsgKey::LangUnitHost, n, &[]), expected_host);
        }
        assert!(t(ja, MsgKey::ChromeTakeoverShort).contains("引き継ぐ"));
        assert!(t(ja, MsgKey::HostCurtainTitle).contains("プライバシーカーテン"));

        // Standard Chinese (zh-CN) 1-form CLDR (`other`): Simplified Han counters across 0, 1, 2, 5, 21.
        let zh = ResolvedLanguage::new(Locale::ZhCn);
        for (n, expected_sec, expected_host) in [
            (0, "0 秒", "0 台主机"),
            (1, "1 秒", "1 台主机"),
            (2, "2 秒", "2 台主机"),
            (5, "5 秒", "5 台主机"),
            (21, "21 秒", "21 台主机"),
        ] {
            assert_eq!(t_plural(zh, MsgKey::LangUnitSecond, n, &[]), expected_sec);
            assert_eq!(t_plural(zh, MsgKey::LangUnitHost, n, &[]), expected_host);
        }
        assert!(t(zh, MsgKey::ChromeTakeoverShort).contains("接管控制"));
        assert!(t(zh, MsgKey::HostCurtainTitle).contains("隐私幕布"));

        // Korean 1-form CLDR (`other`): Hangul counters across 0, 1, 2, 5, 21.
        let ko = ResolvedLanguage::new(Locale::Ko);
        for (n, expected_sec, expected_host) in [
            (0, "0초", "호스트 0대"),
            (1, "1초", "호스트 1대"),
            (2, "2초", "호스트 2대"),
            (5, "5초", "호스트 5대"),
            (21, "21초", "호스트 21대"),
        ] {
            assert_eq!(t_plural(ko, MsgKey::LangUnitSecond, n, &[]), expected_sec);
            assert_eq!(t_plural(ko, MsgKey::LangUnitHost, n, &[]), expected_host);
        }
        assert!(t(ko, MsgKey::ChromeTakeoverShort).contains("제어 인수"));
        assert!(t(ko, MsgKey::HostCurtainTitle).contains("프라이버시 커튼"));
    }

    #[test]
    fn locale_quality_validator_catches_script_leaks_shortcuts_pseudo_and_untranslated_blocks() {
        let mut mini_en = std::collections::BTreeMap::new();
        mini_en.insert(
            "curtain.sub".to_string(),
            CatalogEntry::Text("Press Ctrl+Alt+Del or Ctrl+Alt+Esc to unlock".to_string()),
        );
        mini_en.insert(
            "prose".to_string(),
            CatalogEntry::Text("Connect directly to your Windows host cleanly".to_string()),
        );
        mini_en.insert(
            "items".to_string(),
            CatalogEntry::Plural(catalog::PluralForms {
                one: Some("{count} item".to_string()),
                few: Some("{count} items".to_string()),
                many: Some("{count} items".to_string()),
                other: Some("{count} items".to_string()),
            }),
        );

        // 1. Missing critical safety shortcut fails.
        let no_esc = r#"{
            "curtain.sub": "Натисніть Ctrl+Alt+Del для виходу",
            "prose": "Підключайтеся напряму до вашого хоста Windows",
            "items": {"one": "{count} елемент", "few": "{count} елементи", "many": "{count} елементів", "other": "{count} елементів"}
        }"#;
        let err = validate_locale_quality(&mini_en, Locale::Uk, no_esc).unwrap_err();
        assert!(err.contains("Ctrl+Alt+Esc"), "got: {err}");

        // 2. Russian-only glyph (`ы`) inside Ukrainian catalog fails.
        let ru_in_uk = r#"{
            "curtain.sub": "Натисніть Ctrl+Alt+Del або Ctrl+Alt+Esc для выхода",
            "prose": "Підключайтеся напряму до вашого хоста Windows",
            "items": {"one": "{count} елемент", "few": "{count} елементи", "many": "{count} елементів", "other": "{count} елементів"}
        }"#;
        let err = validate_locale_quality(&mini_en, Locale::Uk, ru_in_uk).unwrap_err();
        assert!(err.contains("Russian-only Cyrillic"), "got: {err}");

        // 3. Ukrainian-only glyph (`і`) inside Russian catalog fails.
        let uk_in_ru = r#"{
            "curtain.sub": "Нажмите Ctrl+Alt+Del или Ctrl+Alt+Esc для виходу і розблокування",
            "prose": "Подключайтесь напрямую к вашему хосту Windows",
            "items": {"one": "{count} элемент", "few": "{count} элемента", "many": "{count} элементов", "other": "{count} элементов"}
        }"#;
        let err = validate_locale_quality(&mini_en, Locale::Ru, uk_in_ru).unwrap_err();
        assert!(err.contains("Ukrainian-only Cyrillic"), "got: {err}");

        // 4. European Portuguese term (`ficheiro`) inside pt-BR fails.
        let pt_pt = r#"{
            "curtain.sub": "Pressione Ctrl+Alt+Del ou Ctrl+Alt+Esc para desbloquear",
            "prose": "Abra o ficheiro diretamente no seu host Windows",
            "items": {"one": "{count} item", "other": "{count} itens"}
        }"#;
        let err = validate_locale_quality(&mini_en, Locale::PtBr, pt_pt).unwrap_err();
        assert!(err.contains("European Portuguese"), "got: {err}");

        // 5. Plain ASCII space before French `?`, `:`, or inside guillemets fails; NBSP passes.
        let bad_fr = r#"{
            "curtain.sub": "Appuyez sur Ctrl+Alt+Del ou Ctrl+Alt+Esc ?",
            "prose": "Connectez-vous directement à votre hôte Windows",
            "items": {"one": "{count} élément", "other": "{count} éléments"}
        }"#;
        let err = validate_locale_quality(&mini_en, Locale::Fr, bad_fr).unwrap_err();
        assert!(err.contains("French punctuation"), "got: {err}");

        let bad_fr_colon = r#"{
            "curtain.sub": "Raccourcis : Ctrl+Alt+Del ou Ctrl+Alt+Esc",
            "prose": "Connectez-vous directement à votre hôte Windows",
            "items": {"one": "{count} élément", "other": "{count} éléments"}
        }"#;
        let err = validate_locale_quality(&mini_en, Locale::Fr, bad_fr_colon).unwrap_err();
        assert!(err.contains("French punctuation"), "got: {err}");

        let good_fr = "{\n\
            \"curtain.sub\": \"Raccourcis\u{00A0}: Ctrl+Alt+Del ou Ctrl+Alt+Esc\",\n\
            \"prose\": \"Accès rapide à «\u{00A0}l’hôte\u{00A0}» français prêt\",\n\
            \"items\": {\"one\": \"{count} élément\", \"other\": \"{count} éléments\"}\n\
        }";
        validate_locale_quality(&mini_en, Locale::Fr, good_fr)
            .expect("valid French catalog with NBSP and required diacritics must pass");

        // 6. Accidental pseudo-locale artifact fails.
        let bad_pseudo = r#"{
            "curtain.sub": "[Préšš Ctrl+Alt+Del ór Ctrl+Alt+Esc ~·áé]",
            "prose": "Verbinden Sie sich direkt mit Ihrem Windows-Host",
            "items": {"one": "{count} Element", "other": "{count} Elemente"}
        }"#;
        let err = validate_locale_quality(&mini_en, Locale::De, bad_pseudo).unwrap_err();
        assert!(err.contains("pseudo-locale artifact"), "got: {err}");

        // 7. Missing locale diacritics fail (German missing umlauts/ß).
        let no_umlauts_de = r#"{
            "curtain.sub": "Druecken Sie Ctrl+Alt+Del oder Ctrl+Alt+Esc zum Entsperren",
            "prose": "Direkt mit Ihrem Windows-Host verbinden",
            "items": {"one": "{count} Element", "other": "{count} Elemente"}
        }"#;
        let err = validate_locale_quality(&mini_en, Locale::De, no_umlauts_de).unwrap_err();
        assert!(err.contains("German umlauts/ß"), "got: {err}");

        // 8. Slavic 4-form plural differentiation gate: fails below 60% and passes at >= 60%.
        let mut slavic_en = std::collections::BTreeMap::new();
        for i in 0..5 {
            slavic_en.insert(
                format!("p{i}"),
                CatalogEntry::Plural(catalog::PluralForms {
                    one: Some("{count} file".to_string()),
                    few: Some("{count} files".to_string()),
                    many: Some("{count} files".to_string()),
                    other: Some("{count} files".to_string()),
                }),
            );
        }
        let naive_pl = r#"{
            "p0": {"one": "{count} plik", "few": "{count} pliki", "many": "{count} plików", "other": "{count} pliku"},
            "p1": {"one": "{count} plik", "few": "{count} plik", "many": "{count} plik", "other": "{count} plik"},
            "p2": {"one": "{count} plik", "few": "{count} plik", "many": "{count} plik", "other": "{count} plik"},
            "p3": {"one": "{count} plik", "few": "{count} plik", "many": "{count} plik", "other": "{count} plik"},
            "p4": {"one": "{count} plik", "few": "{count} plik", "many": "{count} plik", "other": "{count} plik"}
        }"#;
        let err = validate_locale_quality(&slavic_en, Locale::Pl, naive_pl).unwrap_err();
        assert!(err.contains("Slavic plural keys"), "got: {err}");

        // Includes all 9 Polish diacritics (ą ć ę ł ń ó ś ź ż) and 5/5 distinct one/few/many forms -> Ok(()).
        let valid_pl = r#"{
            "p0": {"one": "{count} plik", "few": "{count} pliki", "many": "{count} plików", "other": "{count} pliku"},
            "p1": {"one": "{count} połączenie", "few": "{count} połączenia", "many": "{count} połączeń", "other": "{count} połączenia"},
            "p2": {"one": "{count} ścieżka", "few": "{count} ścieżki", "many": "{count} ścieżek", "other": "{count} ścieżki"},
            "p3": {"one": "{count} żądanie (połączyć)", "few": "{count} żądania (połączyć)", "many": "{count} żądań (połączyć)", "other": "{count} żądania (połączyć)"},
            "p4": {"one": "{count} źródło błędu", "few": "{count} źródła błędu", "many": "{count} źródeł błędu", "other": "{count} źródła błędu"}
        }"#;
        validate_locale_quality(&slavic_en, Locale::Pl, valid_pl)
            .expect("valid 4-form Polish catalog with full diacritics must pass");

        // 9. CJK cross-script separation, Unicode boundaries & script presence guards (`ja`, `zh-CN`, `ko`).
        let ja_with_hangul = r#"{
            "curtain.sub": "Ctrl+Alt+Del または Ctrl+Alt+Esc で解除します (한국어)",
            "prose": "Windows ホストに直接接続します",
            "items": {"other": "{count} 件の項目"}
        }"#;
        let err = validate_locale_quality(&mini_en, Locale::Ja, ja_with_hangul).unwrap_err();
        assert!(err.contains("Korean Hangul"), "got: {err}");

        let ja_with_jamo = r#"{
            "curtain.sub": "Ctrl+Alt+Del または Ctrl+Alt+Esc で解除します ㄱ",
            "prose": "Windows ホストに直接接続します",
            "items": {"other": "{count} 件の項目"}
        }"#;
        let err = validate_locale_quality(&mini_en, Locale::Ja, ja_with_jamo).unwrap_err();
        assert!(err.contains("Korean Hangul"), "got: {err}");

        let ja_missing_kanji = r#"{
            "curtain.sub": "Ctrl+Alt+Del または Ctrl+Alt+Esc でかいじょします",
            "prose": "Windows ホストにちょくせつせつぞくします",
            "items": {"other": "{count} こ"}
        }"#;
        let err = validate_locale_quality(&mini_en, Locale::Ja, ja_missing_kanji).unwrap_err();
        assert!(err.contains("Kana and Kanji"), "got: {err}");

        // Pure Han + `・` (U+30FB) / `ー` (U+30FC) without actual Kana letters must fail `ja` presence.
        let ja_missing_kana = r#"{
            "curtain.sub": "Ctrl+Alt+Del・Ctrl+Alt+Esc 解除ー",
            "prose": "直接接続 Windows",
            "items": {"other": "{count} 件"}
        }"#;
        let err = validate_locale_quality(&mini_en, Locale::Ja, ja_missing_kana).unwrap_err();
        assert!(err.contains("Kana and Kanji"), "got: {err}");

        let valid_ja = r#"{
            "curtain.sub": "Ctrl+Alt+Del または Ctrl+Alt+Esc で解除します",
            "prose": "Windows ホストに直接接続します",
            "items": {"other": "{count} 件の項目"}
        }"#;
        validate_locale_quality(&mini_en, Locale::Ja, valid_ja)
            .expect("valid Japanese catalog with Kana + Kanji and 1-form CLDR other must pass");

        let zh_with_kana = r#"{
            "curtain.sub": "按 Ctrl+Alt+Del 或 Ctrl+Alt+Esc 解锁の",
            "prose": "直接连接到您的 Windows 主机",
            "items": {"other": "{count} 项"}
        }"#;
        let err = validate_locale_quality(&mini_en, Locale::ZhCn, zh_with_kana).unwrap_err();
        assert!(err.contains("Japanese Kana or Korean Hangul"), "got: {err}");

        let zh_with_prolonged = r#"{
            "curtain.sub": "按 Ctrl+Alt+Del 或 Ctrl+Alt+Esc 解锁ー",
            "prose": "直接连接到您的 Windows 主机",
            "items": {"other": "{count} 项"}
        }"#;
        let err = validate_locale_quality(&mini_en, Locale::ZhCn, zh_with_prolonged).unwrap_err();
        assert!(err.contains("Japanese Kana or Korean Hangul"), "got: {err}");

        let zh_with_hangul = r#"{
            "curtain.sub": "按 Ctrl+Alt+Del 或 Ctrl+Alt+Esc 解锁 (한글)",
            "prose": "直接连接到您的 Windows 主机",
            "items": {"other": "{count} 项"}
        }"#;
        let err = validate_locale_quality(&mini_en, Locale::ZhCn, zh_with_hangul).unwrap_err();
        assert!(err.contains("Japanese Kana or Korean Hangul"), "got: {err}");

        let zh_missing_han = r#"{
            "curtain.sub": "Ctrl+Alt+Del / Ctrl+Alt+Esc",
            "prose": "Windows Host Direct",
            "items": {"other": "{count} items"}
        }"#;
        let err = validate_locale_quality(&mini_en, Locale::ZhCn, zh_missing_han).unwrap_err();
        assert!(err.contains("Simplified Chinese Han"), "got: {err}");

        // Shared CJK middle dot `・` (U+30FB) must NOT trigger Japanese Kana false positive in `zh-CN`.
        let valid_zh = r#"{
            "curtain.sub": "按 Ctrl+Alt+Del 或 Ctrl+Alt+Esc 解锁・退出",
            "prose": "直接连接到您的 Windows 主机",
            "items": {"other": "{count} 项"}
        }"#;
        validate_locale_quality(&mini_en, Locale::ZhCn, valid_zh)
            .expect("valid Simplified Chinese catalog (including U+30FB middle dot) must pass");

        let ko_with_kana = r#"{
            "curtain.sub": "Ctrl+Alt+Del 또는 Ctrl+Alt+Esc 키로 해제します",
            "prose": "Windows 호스트에 직접 연결합니다",
            "items": {"other": "{count}개 항목"}
        }"#;
        let err = validate_locale_quality(&mini_en, Locale::Ko, ko_with_kana).unwrap_err();
        assert!(err.contains("Japanese Kana"), "got: {err}");

        let ko_with_halfwidth_kana = r#"{
            "curtain.sub": "Ctrl+Alt+Del 또는 Ctrl+Alt+Esc 키로 해제ｱ",
            "prose": "Windows 호스트에 직접 연결합니다",
            "items": {"other": "{count}개 항목"}
        }"#;
        let err =
            validate_locale_quality(&mini_en, Locale::Ko, ko_with_halfwidth_kana).unwrap_err();
        assert!(err.contains("Japanese Kana"), "got: {err}");

        let ko_missing_hangul = r#"{
            "curtain.sub": "Ctrl+Alt+Del / Ctrl+Alt+Esc",
            "prose": "Windows Host Direct",
            "items": {"other": "{count} items"}
        }"#;
        let err = validate_locale_quality(&mini_en, Locale::Ko, ko_missing_hangul).unwrap_err();
        assert!(err.contains("Korean Hangul"), "got: {err}");

        // Shared CJK middle dot `・` (U+30FB) must NOT trigger Japanese Kana false positive in `ko`.
        let valid_ko = r#"{
            "curtain.sub": "Ctrl+Alt+Del・Ctrl+Alt+Esc 키로 해제합니다",
            "prose": "Windows 호스트에 직접 연결합니다",
            "items": {"other": "{count}개 항목"}
        }"#;
        validate_locale_quality(&mini_en, Locale::Ko, valid_ko)
            .expect("valid Korean catalog (including U+30FB middle dot) must pass");

        // 10. Untranslated multi-word English catalog fails the >=92% threshold.
        let en = validate_canonical_english_catalog(EN_CATALOG_JSON).unwrap();
        let err = validate_locale_quality(&en, Locale::De, EN_CATALOG_JSON).unwrap_err();
        assert!(err.contains("translated only"), "got: {err}");
    }

    #[test]
    fn windows_mui_and_unix_env_locale_detection_helpers() {
        // Unsupported first language ("sv-SE") falls through to second preferred language ("de-DE").
        let mut wide: Vec<u16> = "sv-SE\0de-DE\0\0".encode_utf16().collect();
        assert_eq!(resolve_locale_from_windows_mui_list(&wide), Some(Locale::De));

        // Primary English display language wins even if another language follows.
        wide = "en-US\0de-DE\0\0".encode_utf16().collect();
        assert_eq!(resolve_locale_from_windows_mui_list(&wide), Some(Locale::En));

        // All unsupported returns None.
        wide = "sv-SE\0fi-FI\0\0".encode_utf16().collect();
        assert_eq!(resolve_locale_from_windows_mui_list(&wide), None);

        // POSIX `C.UTF-8` and `POSIX.UTF-8` skip cleanly to `LANG`.
        assert_eq!(
            resolve_locale_from_unix_env(&[Some("C.UTF-8"), Some("POSIX"), Some("uk_UA.UTF-8")]),
            Locale::Uk
        );
        assert_eq!(
            resolve_locale_from_unix_env(&[Some("C.UTF-8"), None, None]),
            Locale::En
        );
    }

    #[test]
    fn plural_forms_reject_unknown_keys_and_invalid_optional_variants() {
        let bad_plural_key = r#"{"k": {"one": "{count} x", "otehr": "{count} xs"}}"#;
        let err = parse_catalog_json(bad_plural_key).expect_err("unknown plural field must fail");
        assert!(err.contains("unknown field"), "got: {err}");

        let en = validate_canonical_english_catalog(EN_CATALOG_JSON).unwrap();
        // Extra optional `few` field in `de.json` with a placeholder typo must still fail parity.
        let bad_optional = EN_CATALOG_JSON.replace(
            r#""few": "{count} hosts","#,
            r#""few": "{bad_var} Hosts","#,
        );
        let err = validate_locale_parity(&en, Locale::De, &bad_optional).unwrap_err();
        assert!(err.contains("placeholder mismatch"), "got: {err}");

        // Empty `few` variant must also fail parity.
        let empty_optional = EN_CATALOG_JSON.replace(r#""few": "{count} hosts","#, r#""few": "","#);
        let err = validate_locale_parity(&en, Locale::De, &empty_optional).unwrap_err();
        assert!(err.contains("must not be empty"), "got: {err}");
    }

    #[test]
    fn format_decimal_boundary_values_and_date_time_helpers() {
        assert_eq!(format_decimal(Locale::En, f64::NAN, 2), "NaN");
        assert_eq!(format_decimal(Locale::En, -f64::NAN, 2), "NaN");
        assert_eq!(format_decimal(Locale::En, f64::INFINITY, 2), "inf");
        assert_eq!(format_decimal(Locale::En, f64::NEG_INFINITY, 2), "-inf");
        assert_eq!(format_decimal(Locale::En, -0.0, 2), "0.00");
        assert_eq!(format_decimal(Locale::En, -0.001, 2), "0.00");
        assert_eq!(format_decimal(Locale::De, -0.4, 0), "0");
        assert_eq!(format_decimal(Locale::De, -12.34, 2), "-12,34");

        let date = NaiveDate::from_ymd_opt(2026, 12, 28).unwrap();
        let time = NaiveTime::from_hms_opt(14, 5, 0).unwrap();
        let dt = NaiveDateTime::new(date, time);
        assert_eq!(format_date_short(Locale::En, date), "12/28/2026");
        assert_eq!(format_date_short(Locale::De, date), "28.12.2026");
        assert_eq!(format_date_short(Locale::Fr, date), "28/12/2026");
        assert_eq!(format_date_short(Locale::Ja, date), "2026/12/28");
        assert_eq!(format_date_short(Locale::Ko, date), "2026.12.28");
        assert_eq!(format_time_hm(Locale::En, time), "2:05 PM");
        assert_eq!(
            format_time_hm(Locale::En, NaiveTime::from_hms_opt(0, 30, 0).unwrap()),
            "12:30 AM"
        );
        assert_eq!(format_time_hm(Locale::De, time), "14:05");
        assert_eq!(format_datetime_short(Locale::En, dt), "12/28/2026, 2:05 PM");
        assert_eq!(format_datetime_short(Locale::Ja, dt), "2026/12/28 14:05");
    }

    #[test]
    fn interpolation_pseudo_localize_and_placeholder_edge_cases() {
        // Interpolation edge cases: unclosed brace, unmatched closing, triple brace, unknown key.
        assert_eq!(interpolate_single_pass("a {b", &[("b", "X")]), "a {b");
        assert_eq!(interpolate_single_pass("a } b", &[]), "a } b");
        assert_eq!(interpolate_single_pass("{{{x}}}", &[("x", "V")]), "{V}");
        assert_eq!(interpolate_single_pass("hi {unknown}", &[]), "hi {unknown}");

        // Pseudo-localize edge cases: empty, 2-char, 6-8 char (no trailing space before `]`), CJK,
        // escaped braces, and unclosed braces.
        assert_eq!(pseudo_localize(""), "");
        let qa = pseudo_localize("QA");
        assert!(qa.starts_with('[') && qa.ends_with(']') && !qa.ends_with(" ]"));
        let lang = pseudo_localize("Language");
        assert!(
            lang.starts_with('[') && lang.ends_with(']') && !lang.ends_with(" ]"),
            "must not leave dangling trailing space: {lang:?}"
        );
        let cjk = pseudo_localize("日本語");
        assert!(cjk.contains("日本語"));
        let esc = pseudo_localize("{{ok}}");
        assert!(esc.contains("{{") && esc.contains("}}"));
        let unclosed = pseudo_localize("open {br");
        assert!(unclosed.starts_with('[') && unclosed.ends_with(']'));

        // extract_placeholders error paths
        assert!(extract_placeholders("unclosed {x").is_err());
        assert!(extract_placeholders("unmatched }").is_err());
        assert!(extract_placeholders("nested {a{b}}").is_err());
        assert!(extract_placeholders("empty {}").is_err());
        assert!(extract_placeholders("bad {a-b}").is_err());

        // LanguagePreference strict serde + portable sanitization + system default label across all 12.
        for loc in Locale::ALL {
            let pref = LanguagePreference::Locale(loc);
            let json = serde_json::to_string(&pref).unwrap();
            let back: LanguagePreference = serde_json::from_str(&json).unwrap();
            assert_eq!(back, pref);
            assert_eq!(pref.sanitized_for_portable_storage(), pref);

            let sys_lbl = format_system_default_label(loc, ResolvedLanguage::new(loc));
            assert!(
                !sys_lbl.contains("))"),
                "system default label must avoid nested parens: {sys_lbl}"
            );
        }
        assert_eq!(
            LanguagePreference::Pseudo.sanitized_for_portable_storage(),
            LanguagePreference::System
        );
        assert!(serde_json::from_str::<LanguagePreference>(r#""bad-tag""#).is_err());
    }

    #[test]
    fn canonical_english_catalog_passes_full_cldr_and_pseudo_locale_stress_checks() {
        let parsed = validate_canonical_english_catalog(EN_CATALOG_JSON)
            .expect("en.json must pass strict bijection and syntax validation");
        assert_eq!(parsed.len(), MsgKey::ALL.len());

        // en.json already satisfies every target locale's CLDR parity contract (including 4-form Slavic).
        for loc in Locale::ALL {
            validate_locale_parity(&parsed, loc, EN_CATALOG_JSON)
                .unwrap_or_else(|e| panic!("en.json failed CLDR parity check for {loc:?}: {e}"));
        }

        let pseudo = ResolvedLanguage::pseudo();
        let all_cats = [
            PluralCategory::One,
            PluralCategory::Few,
            PluralCategory::Many,
            PluralCategory::Other,
        ];

        for &key in MsgKey::ALL {
            let entry = EN_CATALOG
                .get(key)
                .unwrap_or_else(|| panic!("MsgKey::{key:?} missing from EN_CATALOG"));
            match entry {
                CatalogEntry::Text(tpl) => {
                    let phs = extract_placeholders(tpl).unwrap();
                    let pseudo_tpl = pseudo_localize(tpl);
                    assert!(
                        pseudo_tpl.starts_with('[') && pseudo_tpl.ends_with(']'),
                        "pseudo_localize({key:?}) missing brackets: {pseudo_tpl:?}"
                    );
                    assert!(
                        !pseudo_tpl.ends_with(" ]"),
                        "pseudo_localize({key:?}) left trailing space before ']': {pseudo_tpl:?}"
                    );
                    assert_eq!(
                        extract_placeholders(&pseudo_tpl).unwrap(),
                        phs,
                        "pseudo_localize({key:?}) altered placeholders"
                    );
                    if phs.is_empty() {
                        let rendered = t(pseudo, key);
                        assert!(
                            !rendered.trim().is_empty(),
                            "pseudo t({key:?}) rendered empty"
                        );
                    } else {
                        let args: Vec<(&str, &str)> =
                            phs.iter().map(|p| (p.as_str(), "VAL")).collect();
                        let rendered = t_fmt(pseudo, key, &args);
                        assert!(
                            !phs.iter().any(|p| rendered.contains(&format!("{{{p}}}"))),
                            "unresolved placeholder in t_fmt({key:?}): {rendered:?}"
                        );
                    }
                }
                CatalogEntry::Plural(forms) => {
                    let baseline = extract_placeholders(
                        forms
                            .exact(PluralCategory::Other)
                            .expect("other form must exist"),
                    )
                    .unwrap();
                    let extra_args: Vec<(&str, &str)> = baseline
                        .iter()
                        .filter(|p| p.as_str() != "count")
                        .map(|p| (p.as_str(), "VAL"))
                        .collect();
                    let mut all_args = Vec::with_capacity(extra_args.len() + 1);
                    all_args.push(("count", "5"));
                    all_args.extend_from_slice(&extra_args);
                    for cat in all_cats {
                        let variant = forms.exact(cat).unwrap_or_else(|| {
                            panic!(
                                "en.json plural key \"{}\" missing CLDR form {cat:?}",
                                key.key()
                            )
                        });
                        let v_phs = extract_placeholders(variant).unwrap();
                        assert_eq!(
                            v_phs,
                            baseline,
                            "plural key \"{}\" form {cat:?} placeholder mismatch",
                            key.key()
                        );
                        let pseudo_var = pseudo_localize(variant);
                        assert!(
                            pseudo_var.starts_with('[') && pseudo_var.ends_with(']'),
                            "pseudo_localize plural({key:?}, {cat:?}) missing brackets: {pseudo_var:?}"
                        );
                        assert!(
                            !pseudo_var.ends_with(" ]"),
                            "pseudo_localize plural({key:?}, {cat:?}) left trailing space before ']': {pseudo_var:?}"
                        );
                        assert_eq!(
                            extract_placeholders(&pseudo_var).unwrap(),
                            baseline,
                            "pseudo_localize altered plural placeholders on \"{}\" ({cat:?})",
                            key.key()
                        );
                        let rendered_var = interpolate_single_pass(&pseudo_var, &all_args);
                        assert!(
                            !baseline
                                .iter()
                                .any(|p| rendered_var.contains(&format!("{{{p}}}"))),
                            "unresolved placeholder in plural({key:?}, {cat:?}): {rendered_var:?}"
                        );
                    }
                    for n in [0u64, 1, 2, 5, 21] {
                        let rendered = t_plural(pseudo, key, n, &extra_args);
                        assert!(
                            !baseline
                                .iter()
                                .any(|p| rendered.contains(&format!("{{{p}}}"))),
                            "unresolved placeholder in t_plural({key:?}, {n}): {rendered:?}"
                        );
                    }
                }
            }
        }
    }
}
