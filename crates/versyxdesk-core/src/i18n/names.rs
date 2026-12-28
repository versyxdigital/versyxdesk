//! Complete `12 × 12` native (endonym) and localized (exonym) language-name matrix
//! plus Language Picker dropdown formatting helpers.
//!
//! Dropdown labels follow the canonical VersyxDesk format:
//! `<Native Name> (<Name in Enabled Language>)` — e.g. `"Deutsch (German)"` when English is
//! active — omitting the parenthetical when the target language is already active (or when
//! native and localized names are identical, e.g. `"Italiano"` in Spanish/Portuguese) and
//! avoiding double-nested parentheses on regional variants.

use crate::i18n::{Locale, MsgKey, ResolvedLanguage, t_fmt};

/// Native endonym for `locale` as displayed to speakers of that language.
pub const fn native_name(locale: Locale) -> &'static str {
    match locale {
        Locale::En => "English",
        Locale::Fr => "Français",
        Locale::It => "Italiano",
        Locale::De => "Deutsch",
        Locale::Pl => "Polski",
        Locale::Es => "Español",
        Locale::PtBr => "Português (Brasil)",
        Locale::Ru => "Русский",
        Locale::Uk => "Українська",
        Locale::Ja => "日本語",
        Locale::ZhCn => "简体中文",
        Locale::Ko => "한국어",
    }
}

/// Canonical English exonym used as a universal search keyword (e.g. in `Ctrl+K` Command Palette).
pub const fn english_name(locale: Locale) -> &'static str {
    localized_name(locale, Locale::En)
}

/// Localized name of `target` written in the `active` display language.
///
/// Every entry intentionally avoids embedded parentheses so `format_language_picker_label`
/// never produces double-nested `))` brackets.
pub const fn localized_name(target: Locale, active: Locale) -> &'static str {
    match active {
        Locale::En => match target {
            Locale::En => "English",
            Locale::Fr => "French",
            Locale::It => "Italian",
            Locale::De => "German",
            Locale::Pl => "Polish",
            Locale::Es => "Spanish",
            Locale::PtBr => "Brazilian Portuguese",
            Locale::Ru => "Russian",
            Locale::Uk => "Ukrainian",
            Locale::Ja => "Japanese",
            Locale::ZhCn => "Standard Chinese",
            Locale::Ko => "Korean",
        },
        Locale::Fr => match target {
            Locale::En => "Anglais",
            Locale::Fr => "Français",
            Locale::It => "Italien",
            Locale::De => "Allemand",
            Locale::Pl => "Polonais",
            Locale::Es => "Espagnol",
            Locale::PtBr => "Portugais brésilien",
            Locale::Ru => "Russe",
            Locale::Uk => "Ukrainien",
            Locale::Ja => "Japonais",
            Locale::ZhCn => "Chinois standard",
            Locale::Ko => "Coréen",
        },
        Locale::It => match target {
            Locale::En => "Inglese",
            Locale::Fr => "Francese",
            Locale::It => "Italiano",
            Locale::De => "Tedesco",
            Locale::Pl => "Polacco",
            Locale::Es => "Spagnolo",
            Locale::PtBr => "Portoghese brasiliano",
            Locale::Ru => "Russo",
            Locale::Uk => "Ucraino",
            Locale::Ja => "Giapponese",
            Locale::ZhCn => "Cinese standard",
            Locale::Ko => "Coreano",
        },
        Locale::De => match target {
            Locale::En => "Englisch",
            Locale::Fr => "Französisch",
            Locale::It => "Italienisch",
            Locale::De => "Deutsch",
            Locale::Pl => "Polnisch",
            Locale::Es => "Spanisch",
            Locale::PtBr => "Brasilianisches Portugiesisch",
            Locale::Ru => "Russisch",
            Locale::Uk => "Ukrainisch",
            Locale::Ja => "Japanisch",
            Locale::ZhCn => "Standardchinesisch",
            Locale::Ko => "Koreanisch",
        },
        Locale::Pl => match target {
            Locale::En => "Angielski",
            Locale::Fr => "Francuski",
            Locale::It => "Włoski",
            Locale::De => "Niemiecki",
            Locale::Pl => "Polski",
            Locale::Es => "Hiszpański",
            Locale::PtBr => "Portugalski brazylijski",
            Locale::Ru => "Rosyjski",
            Locale::Uk => "Ukraiński",
            Locale::Ja => "Japoński",
            Locale::ZhCn => "Chiński standardowy",
            Locale::Ko => "Koreański",
        },
        Locale::Es => match target {
            Locale::En => "Inglés",
            Locale::Fr => "Francés",
            Locale::It => "Italiano",
            Locale::De => "Alemán",
            Locale::Pl => "Polaco",
            Locale::Es => "Español",
            Locale::PtBr => "Portugués brasileño",
            Locale::Ru => "Ruso",
            Locale::Uk => "Ucraniano",
            Locale::Ja => "Japonés",
            Locale::ZhCn => "Chino estándar",
            Locale::Ko => "Coreano",
        },
        Locale::PtBr => match target {
            Locale::En => "Inglês",
            Locale::Fr => "Francês",
            Locale::It => "Italiano",
            Locale::De => "Alemão",
            Locale::Pl => "Polonês",
            Locale::Es => "Espanhol",
            Locale::PtBr => "Português do Brasil",
            Locale::Ru => "Russo",
            Locale::Uk => "Ucraniano",
            Locale::Ja => "Japonês",
            Locale::ZhCn => "Chinês padrão",
            Locale::Ko => "Coreano",
        },
        Locale::Ru => match target {
            Locale::En => "Английский",
            Locale::Fr => "Французский",
            Locale::It => "Итальянский",
            Locale::De => "Немецкий",
            Locale::Pl => "Польский",
            Locale::Es => "Испанский",
            Locale::PtBr => "Бразильский португальский",
            Locale::Ru => "Русский",
            Locale::Uk => "Украинский",
            Locale::Ja => "Японский",
            Locale::ZhCn => "Стандартный китайский",
            Locale::Ko => "Корейский",
        },
        Locale::Uk => match target {
            Locale::En => "Англійська",
            Locale::Fr => "Французька",
            Locale::It => "Італійська",
            Locale::De => "Німецька",
            Locale::Pl => "Польська",
            Locale::Es => "Іспанська",
            Locale::PtBr => "Бразильська португальська",
            Locale::Ru => "Російська",
            Locale::Uk => "Українська",
            Locale::Ja => "Японська",
            Locale::ZhCn => "Стандартна китайська",
            Locale::Ko => "Корейська",
        },
        Locale::Ja => match target {
            Locale::En => "英語",
            Locale::Fr => "フランス語",
            Locale::It => "イタリア語",
            Locale::De => "ドイツ語",
            Locale::Pl => "ポーランド語",
            Locale::Es => "スペイン語",
            Locale::PtBr => "ブラジルポルトガル語",
            Locale::Ru => "ロシア語",
            Locale::Uk => "ウクライナ語",
            Locale::Ja => "日本語",
            Locale::ZhCn => "標準中国語",
            Locale::Ko => "韓国語",
        },
        Locale::ZhCn => match target {
            Locale::En => "英语",
            Locale::Fr => "法语",
            Locale::It => "意大利语",
            Locale::De => "德语",
            Locale::Pl => "波兰语",
            Locale::Es => "西班牙语",
            Locale::PtBr => "巴西葡萄牙语",
            Locale::Ru => "俄语",
            Locale::Uk => "乌克兰语",
            Locale::Ja => "日语",
            Locale::ZhCn => "简体中文",
            Locale::Ko => "韩语",
        },
        Locale::Ko => match target {
            Locale::En => "영어",
            Locale::Fr => "프랑스어",
            Locale::It => "이탈리아어",
            Locale::De => "독일어",
            Locale::Pl => "폴란드어",
            Locale::Es => "스페인어",
            Locale::PtBr => "브라질 포르투갈어",
            Locale::Ru => "러시아어",
            Locale::Uk => "우크라이나어",
            Locale::Ja => "일본어",
            Locale::ZhCn => "표준 중국어",
            Locale::Ko => "한국어",
        },
    }
}

/// Formats a Language Picker dropdown entry as `<Native Name> (<Name in Enabled Language>)`.
///
/// Omits the redundant parenthetical when `target == active` or when `native == localized`.
/// Examples:
/// - `format_language_picker_label(Locale::De, Locale::En)` -> `"Deutsch (German)"`
/// - `format_language_picker_label(Locale::De, Locale::De)` -> `"Deutsch"`
/// - `format_language_picker_label(Locale::PtBr, Locale::En)` -> `"Português (Brasil) (Brazilian Portuguese)"`
/// - `format_language_picker_label(Locale::ZhCn, Locale::En)` -> `"简体中文 (Standard Chinese)"`
pub fn format_language_picker_label(target: Locale, active: Locale) -> String {
    let native = native_name(target);
    let localized = localized_name(target, active);
    if target == active || native == localized {
        native.to_string()
    } else {
        format!("{native} ({localized})")
    }
}

/// Formats the `System Default (<Resolved Language>)` dropdown entry in `active`.
pub fn format_system_default_label(resolved_os_locale: Locale, active: ResolvedLanguage) -> String {
    let os_label = localized_name(resolved_os_locale, active.locale);
    t_fmt(active, MsgKey::LangPickerSystemDefault, &[("language", os_label)])
}
