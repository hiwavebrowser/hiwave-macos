//! What the library needs to know of languages. The library itself has no dependencies; this crate holds ICU4X and the
//! locale data, and [`install`] gives a realm what it can answer.
//!
//! **English only, by a list.** A text in another language gets no answer, which stops the program: English in its place
//! would be a wrong answer. What languages are called is known for all of them. Neither the locale nor the time zone is ever read from the system here. They are the host's to give.
#![forbid(unsafe_code)]
mod tags;

pub use tags::retag;

use icu_collator::{options::CollatorOptions, Collator, CollatorPreferences};
use icu_normalizer::properties::{CanonicalCombiningClassMap, CanonicalCombiningClassMapBorrowed};
use sg_vm::{Store, Vm};
use std::cmp::Ordering;

pub fn install<S: Store>(vm: &Vm<S>) {
    vm.set_collate(compare);
    vm.set_retag(retag);
}

/// The locales whose answers were compared with Chrome's.
const ENGLISH: [&str; 2] = ["en", "en-US"];

/// What a comparison needs of Unicode's data.
struct Root {
    /// English has the root collation.
    collator: Collator,
    classes: CanonicalCombiningClassMap,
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

/// The order of two texts in `locale` as `localeCompare` and a collator without options have it. `None` where it is not
/// known: in another language, for a run of more than [`MARKS`] combining marks, and for half a surrogate pair, which
/// ICU4X takes for U+FFFD and Chrome does not.
pub fn compare(locale: &str, a: &[u16], b: &[u16]) -> Option<Ordering> {
    if !ENGLISH.contains(&locale) {
        return None;
    }
    ROOT.with(|root| {
        let root = root.as_ref()?;
        let classes = root.classes.as_borrowed();
        (fits(a, &classes) && fits(b, &classes)).then(|| root.collator.as_borrowed().compare_utf16(a, b))
    })
}
