//! What the library needs to know of languages. The library itself has no dependencies; this crate holds ICU4X and the
//! locale data, and [`install`] gives a realm what it can answer.
//!
//! **Service-specific locale lists.** A text in another language gets no answer, which stops the program: English in its place
//! would be a wrong answer. What languages are called is known for all of them. Neither the locale nor the time zone is ever read from the system here. They are the host's to give.
#![forbid(unsafe_code)]
mod segment;
mod tags;

pub use tags::retag;

use icu_collator::{options::CollatorOptions, Collator, CollatorPreferences};
use icu_normalizer::properties::{CanonicalCombiningClassMap, CanonicalCombiningClassMapBorrowed};
use icu_normalizer::{ComposingNormalizer, DecomposingNormalizer};
use sg_vm::{Store, Vm};
use std::cmp::Ordering;

pub fn install<S: Store>(vm: &Vm<S>) {
    vm.set_collate(compare);
    vm.set_sort_compare(sort_compare);
    vm.set_retag(retag);
    vm.set_segment(segment::boundaries);
    vm.set_normalize(normalize);
}

/// The locales whose answers were compared with Chrome's.
const ENGLISH: [&str; 2] = ["en", "en-US"];

/// What a comparison needs of Unicode's data.
struct Root {
    /// English has the root collation.
    collator: Collator,
    classes: CanonicalCombiningClassMap,
    nfc: ComposingNormalizer,
    nfkc: ComposingNormalizer,
    nfd: DecomposingNormalizer,
    nfkd: DecomposingNormalizer,
}

thread_local! {
    /// `None` would mean that the data built into the app is damaged.
    static ROOT: Option<Root> = root();
}

fn root() -> Option<Root> {
    let data = boa_icu_provider::buffer();
    let options = CollatorOptions::default();
    Some(Root {
        collator: Collator::try_new_with_buffer_provider(&data, CollatorPreferences::default(), options).ok()?,
        classes: CanonicalCombiningClassMap::try_new_with_buffer_provider(&data).ok()?,
        nfc: ComposingNormalizer::try_new_nfc_with_buffer_provider(&data).ok()?,
        nfkc: ComposingNormalizer::try_new_nfkc_with_buffer_provider(&data).ok()?,
        nfd: DecomposingNormalizer::try_new_nfd_with_buffer_provider(&data).ok()?,
        nfkd: DecomposingNormalizer::try_new_nfkd_with_buffer_provider(&data).ok()?,
    })
}

/// Result of bounded Unicode normalization.
pub enum NormalizeResult {
    Ok(Vec<u16>),
    BadForm,
    TooLong,
}

/// Unicode normalization (`NFC`, `NFD`, `NFKC`, `NFKD`) over UTF-16 code units, stopping early past `max_len`.
pub fn normalize_bounded(form: &str, units: &[u16], max_len: usize) -> NormalizeResult {
    ROOT.with(|root| {
        let Some(root) = root.as_ref() else { return NormalizeResult::BadForm };
        if !matches!(form, "NFC" | "NFD" | "NFKC" | "NFKD") {
            return NormalizeResult::BadForm;
        }
        let mut out = Vec::with_capacity(units.len().min(max_len));
        let push_chunk = |chunk: &[u16], out: &mut Vec<u16>| -> bool {
            let chars = char::decode_utf16(chunk.iter().copied()).filter_map(Result::ok);
            let mut push = |iter: &mut dyn Iterator<Item = char>| -> bool {
                let mut buf = [0u16; 2];
                for ch in iter {
                    let slice = ch.encode_utf16(&mut buf);
                    if out.len() + slice.len() > max_len {
                        return false;
                    }
                    out.extend_from_slice(slice);
                }
                true
            };
            match form {
                "NFC" => push(&mut root.nfc.as_borrowed().normalize_iter(chars)),
                "NFD" => push(&mut root.nfd.as_borrowed().normalize_iter(chars)),
                "NFKC" => push(&mut root.nfkc.as_borrowed().normalize_iter(chars)),
                "NFKD" => push(&mut root.nfkd.as_borrowed().normalize_iter(chars)),
                _ => false,
            }
        };
        let mut start = 0;
        let mut i = 0;
        while i < units.len() {
            let u = units[i];
            if (0xD800..=0xDBFF).contains(&u) {
                if i + 1 < units.len() && (0xDC00..=0xDFFF).contains(&units[i + 1]) {
                    i += 2;
                    continue;
                }
            } else if !(0xDC00..=0xDFFF).contains(&u) {
                i += 1;
                continue;
            }
            if start < i && !push_chunk(&units[start..i], &mut out) {
                return NormalizeResult::TooLong;
            }
            if out.len() >= max_len {
                return NormalizeResult::TooLong;
            }
            out.push(u);
            i += 1;
            start = i;
        }
        if start < units.len() && !push_chunk(&units[start..], &mut out) {
            return NormalizeResult::TooLong;
        }
        NormalizeResult::Ok(out)
    })
}

/// Unicode normalization (`NFC`, `NFD`, `NFKC`, `NFKD`) over UTF-16 code units.
pub fn normalize(form: &str, units: &[u16]) -> Option<Vec<u16>> {
    ROOT.with(|root| {
        let root = root.as_ref()?;
        let out = match form {
            "NFC" => root.nfc.as_borrowed().normalize_utf16(units),
            "NFD" => root.nfd.as_borrowed().normalize_utf16(units),
            "NFKC" => root.nfkc.as_borrowed().normalize_utf16(units),
            "NFKD" => root.nfkd.as_borrowed().normalize_utf16(units),
            _ => return None,
        };
        Some(out.into_owned())
    })
}

/// The limit on the length of runs of combining marks. Writing has a few in a row.
const MARKS: usize = 256;

/// Whether `text` is made of whole characters and has no longer run of combining marks than [`MARKS`].
fn fits(text: &[u16], classes: &CanonicalCombiningClassMapBorrowed) -> bool {
    let mut run = 0;
    char::decode_utf16(text.iter().copied()).all(|c| {
        let Ok(c) = c else { return false };
        // Three vowel signs of Tibetan have no class themselves, but are two marks written as one character.
        let mark = classes.get_u8(c) != 0 || matches!(c, '\u{F73}' | '\u{F75}' | '\u{F81}');
        run = if mark { run + 1 } else { 0 };
        run <= MARKS
    })
}

/// The order of two texts in `locale` as `localeCompare` and a collator without options have it.
/// Uses the root collator fast-path for English and caches per-locale ICU4X collators for other languages.
pub fn compare(locale: &str, a: &[u16], b: &[u16]) -> Option<Ordering> {
    ROOT.with(|root| {
        let root = root.as_ref()?;
        let classes = root.classes.as_borrowed();
        if !fits(a, &classes) || !fits(b, &classes) {
            return None;
        }
        if ENGLISH.contains(&locale) {
            return Some(root.collator.as_borrowed().compare_utf16(a, b));
        }
        thread_local! {
            static LAST_LOCALE: std::cell::RefCell<Option<(String, Collator)>> = const { std::cell::RefCell::new(None) };
        }
        LAST_LOCALE.with(|last| {
            let mut cache = last.borrow_mut();
            if cache.as_ref().map(|entry| entry.0.as_str()) != Some(locale) {
                let parsed = locale.parse::<icu_locale::Locale>().ok()?;
                let prefs = CollatorPreferences::from(&parsed);
                let col = Collator::try_new_with_buffer_provider(
                    &boa_icu_provider::buffer(),
                    prefs,
                    CollatorOptions::default(),
                )
                .ok()?;
                *cache = Some((locale.to_owned(), col));
            }
            Some(cache.as_ref()?.1.as_borrowed().compare_utf16(a, b))
        })
    })
}

/// Keep only the most recently used option set per thread. A sort can compare many
/// pairs without repeatedly loading ICU data. No JS string or realm is retained.
fn sort_compare(options: sg_vm::Collation, a: &[u16], b: &[u16]) -> Option<Ordering> {
    thread_local! {
        static LAST: std::cell::RefCell<Option<(sg_vm::Collation, Collator)>> = const { std::cell::RefCell::new(None) };
    }
    ROOT.with(|root| {
        let classes = root.as_ref()?.classes.as_borrowed();
        if !fits(a, &classes) || !fits(b, &classes) {
            return None;
        }
        LAST.with(|last| {
            let mut cache = last.borrow_mut();
            if cache.as_ref().map(|entry| entry.0) != Some(options) {
                *cache = Some((options, configured(options)?));
            }
            Some(cache.as_ref()?.1.as_borrowed().compare_utf16(a, b))
        })
    })
}

fn configured(settings: sg_vm::Collation) -> Option<Collator> {
    use icu_collator::options::{AlternateHandling, CaseLevel, MaxVariable, Strength};
    use icu_collator::preferences::{CollationCaseFirst, CollationNumericOrdering};

    let locale = settings.locale.parse::<icu_locale::Locale>().ok()?;
    let mut prefs = CollatorPreferences::from(&locale);
    prefs.numeric_ordering = Some(if settings.numeric { CollationNumericOrdering::True } else { CollationNumericOrdering::False });
    prefs.case_first = Some(match settings.case_first {
        "upper" => CollationCaseFirst::Upper,
        "lower" => CollationCaseFirst::Lower,
        "false" => CollationCaseFirst::False,
        _ => return None,
    });
    let mut options = CollatorOptions::default();
    options.strength = Some(match settings.sensitivity {
        "base" | "case" => Strength::Primary,
        "accent" => Strength::Secondary,
        "variant" => Strength::Tertiary,
        _ => return None,
    });
    if settings.sensitivity == "case" {
        options.case_level = Some(CaseLevel::On);
    }
    if settings.ignore_punctuation {
        options.alternate_handling = Some(AlternateHandling::Shifted);
        options.max_variable = Some(MaxVariable::Punctuation);
    }
    Collator::try_new_with_buffer_provider(&boa_icu_provider::buffer(), prefs, options).ok()
}
