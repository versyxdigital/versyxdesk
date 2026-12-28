//! Strict JSON translation catalog loader and parity validators.
//!
//! Enforces duplicate-key rejection, placeholder-set parity, and required CLDR plural-form
//! completeness across all locale JSON files (`crates/versyxdesk-core/locales/*.json`).

use crate::i18n::{Locale, MsgKey, PluralCategory, required_plural_categories};
use serde::Deserialize;
use serde::de::{self, MapAccess, Visitor};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// Plural message variants mapped to CLDR cardinal categories.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluralForms {
    #[serde(default)]
    pub one: Option<String>,
    #[serde(default)]
    pub few: Option<String>,
    #[serde(default)]
    pub many: Option<String>,
    #[serde(default)]
    pub other: Option<String>,
}

impl PluralForms {
    /// Resolves the best non-empty template string for `category` with deterministic fallback to
    /// `other`, then any present non-empty variant so runtime lookups never panic.
    pub fn select(&self, category: PluralCategory) -> Option<&str> {
        let primary = self.exact(category);
        primary
            .or_else(|| self.exact(PluralCategory::Other))
            .or_else(|| self.exact(PluralCategory::Many))
            .or_else(|| self.exact(PluralCategory::Few))
            .or_else(|| self.exact(PluralCategory::One))
    }

    /// Returns the non-empty variant for an exact CLDR category.
    pub fn exact(&self, category: PluralCategory) -> Option<&str> {
        match category {
            PluralCategory::One => self.one.as_deref(),
            PluralCategory::Few => self.few.as_deref(),
            PluralCategory::Many => self.many.as_deref(),
            PluralCategory::Other => self.other.as_deref(),
        }
        .filter(|s| !s.is_empty())
    }

    pub fn iter_present(&self) -> impl Iterator<Item = (PluralCategory, &str)> {
        [
            (PluralCategory::One, self.one.as_deref()),
            (PluralCategory::Few, self.few.as_deref()),
            (PluralCategory::Many, self.many.as_deref()),
            (PluralCategory::Other, self.other.as_deref()),
        ]
        .into_iter()
        .filter_map(|(cat, v)| v.map(|s| (cat, s)))
    }
}

/// Single entry inside a JSON message catalog: either a plain string or a CLDR plural map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogEntry {
    Text(String),
    Plural(PluralForms),
}

impl<'de> Deserialize<'de> for CatalogEntry {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct EntryVisitor;

        impl<'de> Visitor<'de> for EntryVisitor {
            type Value = CatalogEntry;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a translation string or a CLDR plural object (one/few/many/other)")
            }

            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(CatalogEntry::Text(v.to_string()))
            }

            fn visit_string<E>(self, v: String) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(CatalogEntry::Text(v))
            }

            fn visit_map<M>(self, mut access: M) -> Result<Self::Value, M::Error>
            where
                M: MapAccess<'de>,
            {
                let mut forms = PluralForms::default();
                while let Some((k, v)) = access.next_entry::<String, String>()? {
                    let slot = match k.as_str() {
                        "one" => &mut forms.one,
                        "few" => &mut forms.few,
                        "many" => &mut forms.many,
                        "other" => &mut forms.other,
                        other => {
                            return Err(de::Error::unknown_field(
                                other,
                                &["one", "few", "many", "other"],
                            ));
                        }
                    };
                    if slot.is_some() {
                        return Err(de::Error::custom(format!(
                            "duplicate plural form key \"{k}\""
                        )));
                    }
                    *slot = Some(v);
                }
                Ok(CatalogEntry::Plural(forms))
            }
        }

        deserializer.deserialize_any(EntryVisitor)
    }
}

/// Wrapper enforcing strictly unique top-level keys during JSON deserialization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UniqueJsonCatalog(pub BTreeMap<String, CatalogEntry>);

impl<'de> Deserialize<'de> for UniqueJsonCatalog {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct UniqueMapVisitor;

        impl<'de> Visitor<'de> for UniqueMapVisitor {
            type Value = UniqueJsonCatalog;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a JSON object mapping unique translation keys to strings or plural maps")
            }

            fn visit_map<M>(self, mut access: M) -> Result<Self::Value, M::Error>
            where
                M: MapAccess<'de>,
            {
                let mut map = BTreeMap::new();
                while let Some((key, value)) = access.next_entry::<String, CatalogEntry>()? {
                    if map.contains_key(&key) {
                        return Err(de::Error::custom(format!(
                            "duplicate translation key \"{key}\""
                        )));
                    }
                    map.insert(key, value);
                }
                Ok(UniqueJsonCatalog(map))
            }
        }

        deserializer.deserialize_map(UniqueMapVisitor)
    }
}

/// Parsed, slice-indexed message catalog for fast `O(1)` lookup by `MsgKey::index()`.
#[derive(Debug)]
pub struct IndexedCatalog {
    entries: Vec<Option<CatalogEntry>>,
}

impl IndexedCatalog {
    /// Parses a JSON catalog string into a dense `MsgKey::ALL`-indexed slice.
    ///
    /// Unknown keys are ignored at runtime (caught by unit-test validation), and missing keys
    /// fall back cleanly to the English baseline catalog.
    pub fn from_json_str(json: &str) -> Result<Self, String> {
        let parsed = parse_catalog_json(json)?;
        let mut entries = vec![None; MsgKey::ALL.len()];
        for &key in MsgKey::ALL {
            if let Some(entry) = parsed.get(key.key()) {
                entries[key.index()] = Some(entry.clone());
            }
        }
        Ok(Self { entries })
    }

    pub fn empty() -> Self {
        Self {
            entries: vec![None; MsgKey::ALL.len()],
        }
    }

    #[inline]
    pub fn get(&self, key: MsgKey) -> Option<&CatalogEntry> {
        self.entries.get(key.index()).and_then(Option::as_ref)
    }
}

/// Parses a locale JSON string while rejecting malformed JSON and duplicate keys.
pub fn parse_catalog_json(json: &str) -> Result<BTreeMap<String, CatalogEntry>, String> {
    serde_json::from_str::<UniqueJsonCatalog>(json)
        .map(|c| c.0)
        .map_err(|e| format!("Invalid locale catalog JSON: {e}"))
}

/// Extracts all named `{placeholder}` identifiers from a message template, respecting escaped
/// `{{` and `}}` braces. Returns `Err` if braces are unbalanced or a placeholder name is empty
/// or invalid (`[A-Za-z0-9_]+`).
pub fn extract_placeholders(template: &str) -> Result<BTreeSet<String>, String> {
    let mut names = BTreeSet::new();
    let bytes = template.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => {
                if i + 1 < bytes.len() && bytes[i + 1] == b'{' {
                    i += 2;
                    continue;
                }
                let start = i + 1;
                let mut end = start;
                while end < bytes.len() && bytes[end] != b'}' {
                    if bytes[end] == b'{' {
                        return Err(format!(
                            "nested unescaped '{{' inside placeholder in template \"{template}\""
                        ));
                    }
                    end += 1;
                }
                if end >= bytes.len() {
                    return Err(format!(
                        "unclosed '{{' placeholder in template \"{template}\""
                    ));
                }
                let name = &template[start..end];
                if name.is_empty()
                    || !name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                {
                    return Err(format!(
                        "invalid placeholder \"{{{name}}}\" in template \"{template}\""
                    ));
                }
                names.insert(name.to_string());
                i = end + 1;
            }
            b'}' => {
                if i + 1 < bytes.len() && bytes[i + 1] == b'}' {
                    i += 2;
                    continue;
                }
                return Err(format!("unmatched '}}' in template \"{template}\""));
            }
            _ => i += 1,
        }
    }
    Ok(names)
}

/// Validates that the canonical English catalog JSON matches `MsgKey::ALL` with an exact 1:1
/// bijection, zero empty entries, valid placeholder syntax, and complete required plural forms.
pub fn validate_canonical_english_catalog(en_json: &str) -> Result<BTreeMap<String, CatalogEntry>, String> {
    let parsed = parse_catalog_json(en_json)?;
    let expected_keys: BTreeSet<&str> = MsgKey::ALL.iter().map(|k| k.key()).collect();
    if expected_keys.len() != MsgKey::ALL.len() {
        return Err("MsgKey::ALL contains duplicate key string literals".to_string());
    }

    for &key in &expected_keys {
        if !parsed.contains_key(key) {
            return Err(format!("en.json is missing MsgKey \"{key}\""));
        }
    }
    for key in parsed.keys() {
        if !expected_keys.contains(key.as_str()) {
            return Err(format!("en.json contains orphan key \"{key}\" not in MsgKey::ALL"));
        }
    }

    for (key, entry) in &parsed {
        match entry {
            CatalogEntry::Text(text) => {
                if text.trim().is_empty() {
                    return Err(format!("en.json key \"{key}\" must not be empty"));
                }
                extract_placeholders(text)
                    .map_err(|e| format!("en.json key \"{key}\": {e}"))?;
            }
            CatalogEntry::Plural(forms) => {
                for &cat in required_plural_categories(Locale::En) {
                    if forms.exact(cat).is_none() {
                        return Err(format!(
                            "en.json plural key \"{key}\" missing required form \"{cat:?}\""
                        ));
                    }
                }
                let mut baseline_placeholders: Option<BTreeSet<String>> = None;
                for (cat, variant) in forms.iter_present() {
                    if variant.trim().is_empty() {
                        return Err(format!(
                            "en.json plural key \"{key}\" form \"{cat:?}\" must not be empty"
                        ));
                    }
                    let ph = extract_placeholders(variant)
                        .map_err(|e| format!("en.json plural key \"{key}\" ({cat:?}): {e}"))?;
                    if let Some(ref expected) = baseline_placeholders {
                        if ph != *expected {
                            return Err(format!(
                                "en.json plural key \"{key}\" form \"{cat:?}\" placeholder mismatch: expected {expected:?}, got {ph:?}"
                            ));
                        }
                    } else {
                        baseline_placeholders = Some(ph);
                    }
                }
            }
        }
    }

    Ok(parsed)
}

/// Validates a non-English locale catalog JSON against the canonical English catalog:
/// - Exact key bijection (zero missing keys, zero orphan keys, zero duplicates)
/// - Entry kind parity (`Text` vs `Plural`)
/// - Exact placeholder-set parity across every text and plural variant
/// - Complete required CLDR plural categories for `locale` (`one`/`few`/`many`/`other` as applicable)
pub fn validate_locale_parity(
    en_catalog: &BTreeMap<String, CatalogEntry>,
    locale: Locale,
    locale_json: &str,
) -> Result<(), String> {
    let target = parse_catalog_json(locale_json)?;
    let tag = locale.bcp47();

    for key in en_catalog.keys() {
        if !target.contains_key(key) {
            return Err(format!("{tag}.json is missing key \"{key}\""));
        }
    }
    for key in target.keys() {
        if !en_catalog.contains_key(key) {
            return Err(format!("{tag}.json contains orphan key \"{key}\""));
        }
    }

    let required_cats = required_plural_categories(locale);

    for (key, en_entry) in en_catalog {
        let Some(loc_entry) = target.get(key) else {
            continue;
        };
        match (en_entry, loc_entry) {
            (CatalogEntry::Text(en_text), CatalogEntry::Text(loc_text)) => {
                if loc_text.trim().is_empty() {
                    return Err(format!("{tag}.json key \"{key}\" must not be empty"));
                }
                let en_ph = extract_placeholders(en_text)?;
                let loc_ph = extract_placeholders(loc_text)
                    .map_err(|e| format!("{tag}.json key \"{key}\": {e}"))?;
                if loc_ph != en_ph {
                    return Err(format!(
                        "{tag}.json key \"{key}\" placeholder mismatch: expected {en_ph:?}, got {loc_ph:?}"
                    ));
                }
            }
            (CatalogEntry::Plural(en_forms), CatalogEntry::Plural(loc_forms)) => {
                let en_other = en_forms.select(PluralCategory::Other).unwrap_or("");
                let en_ph = extract_placeholders(en_other)?;
                for &cat in required_cats {
                    if loc_forms.exact(cat).is_none() {
                        return Err(format!(
                            "{tag}.json plural key \"{key}\" missing required CLDR form \"{cat:?}\""
                        ));
                    }
                }
                for (cat, variant) in loc_forms.iter_present() {
                    if variant.trim().is_empty() {
                        return Err(format!(
                            "{tag}.json plural key \"{key}\" form \"{cat:?}\" must not be empty"
                        ));
                    }
                    let loc_ph = extract_placeholders(variant)
                        .map_err(|e| format!("{tag}.json plural key \"{key}\" ({cat:?}): {e}"))?;
                    if loc_ph != en_ph {
                        return Err(format!(
                            "{tag}.json plural key \"{key}\" form \"{cat:?}\" placeholder mismatch: expected {en_ph:?}, got {loc_ph:?}"
                        ));
                    }
                }
            }
            _ => {
                return Err(format!(
                    "{tag}.json key \"{key}\" kind mismatch with en.json (Text vs Plural)"
                ));
            }
        }
    }

    Ok(())
}
