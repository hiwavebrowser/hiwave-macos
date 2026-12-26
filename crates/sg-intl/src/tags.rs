//! The forms of a language tag.
use icu_locale::subtags::{language, script};
use icu_locale::{LanguageIdentifier, Locale, LocaleCanonicalizer, LocaleExpander};
use sg_vm::TagForm;

thread_local! {
    /// `None` would mean that the data built into the app is damaged.
    static TOOLS: Option<(LocaleCanonicalizer, LocaleExpander)> = tools();
}

fn tools() -> Option<(LocaleCanonicalizer, LocaleExpander)> {
    let data = boa_icu_provider::buffer();
    let expander = || LocaleExpander::try_new_extended_with_buffer_provider(&data).ok();
    let canonicalizer = LocaleCanonicalizer::try_new_with_expander_with_buffer_provider(&data, expander()?).ok()?;
    Some((canonicalizer, expander()?))
}

/// `tag` in the form `form`, of any language. `None` for what is no tag, and for a tag that has more to it than a
/// language, a script and a region: those were not compared with Chrome.
pub fn retag(form: TagForm, tag: &str) -> Option<String> {
    let language = tag.split('-').next()?;
    // ICU4X stores two or three letters. Longer language subtags have no likely-subtag data.
    // Use an unassigned language for canonicalizing the script and region only.
    if (5..=8).contains(&language.len()) && language.bytes().all(|c| c.is_ascii_alphabetic()) {
        let suffix = tag.get(language.len()..)?;
        let canonical = retag(TagForm::Canonical, &format!("xx{suffix}"))?;
        let mut result = language.to_ascii_lowercase();
        result.push_str(canonical.strip_prefix("xx")?);
        return Some(result);
    }
    let mut locale = Locale::try_from_str(tag).ok()?;
    if !locale.extensions.is_empty() || !locale.id.variants.is_empty() {
        return None;
    }
    TOOLS.with(|tools| {
        let (canonicalizer, expander) = tools.as_ref()?;
        // Chrome recognizes this older code for Javanese as well as jav and jw.
        if locale.id.language == language!("jaw") {
            locale.id.language = language!("jv");
        }
        canonicalizer.canonicalize(&mut locale);
        let id = &mut locale.id;
        match form {
            TagForm::Canonical => {}
            // Chrome leaves a complete tag alone, even with a placeholder script or region.
            TagForm::Likely if !id.language.is_unknown() && id.script.is_some() && id.region.is_some() => {}
            TagForm::Likely | TagForm::Short => {
                let mut full = id.clone();
                maximize(expander, &mut full);
                // When the language has no data, keep the original placeholders.
                if full.script.is_some() && full.region.is_some() {
                    if form == TagForm::Short {
                        expander.minimize(&mut full);
                    }
                    *id = full;
                }
            }
        }
        Some(locale.to_string())
    })
}

fn maximize(expander: &LocaleExpander, id: &mut LanguageIdentifier) {
    let latin = id.language.is_unknown() && id.script == Some(script!("Latn")) && id.region.is_some();
    expander.maximize(id);
    // ICU4X falls back to English for Latin script before trying the region alone.
    // Prefer that region's language if it also uses Latin, preserving specific script-region matches.
    if latin && id.language == language!("en") {
        let mut regional = LanguageIdentifier::UNKNOWN;
        regional.region = id.region;
        expander.maximize(&mut regional);
        // In these regions Chrome also uses the regional language transliterated into Latin.
        // The region is already canonical, so numeric and historical codes follow the same path.
        let transliterated = matches!(
            id.region.as_ref().map(|r| r.as_str()),
            Some("BH" | "BY" | "EH" | "GE" | "JP" | "KG" | "KH" | "KP" | "KR" | "KW" | "LA" | "LY" | "MN"
                | "OM" | "PS" | "QA" | "RS" | "SA" | "TJ")
        );
        if regional.script == id.script || transliterated {
            id.language = regional.language;
        }
    }
    // Supply the missing fields from the default likely tag for und.
    if id.language.is_unknown() {
        id.language = language!("en");
        id.script.get_or_insert(script!("Latn"));
        id.region.get_or_insert(icu_locale::subtags::region!("US"));
    }
}
