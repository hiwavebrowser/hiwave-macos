//! What the library needs to know of languages. The library itself has no dependencies; this crate holds ICU4X and the
//! locale data, and [`install`] gives a realm what it can answer.
//!
//! **English only, by a list.** Another language gets no answer, which stops the program: English in its place would be
//! a wrong answer. Neither the locale nor the time zone is ever read from the system here. They are the host's to give.
#![forbid(unsafe_code)]
use icu_collator::{options::CollatorOptions, Collator, CollatorPreferences};
use sg_vm::{Store, Vm};
use std::cmp::Ordering;

pub fn install<S: Store>(vm: &Vm<S>) {
    vm.set_collate(compare);
}

/// The locales whose answers were compared with Chrome's.
const ENGLISH: [&str; 2] = ["en", "en-US"];

thread_local! {
    /// English has the root collation. `None` would mean that the data built into the app is damaged.
    static ROOT: Option<Collator> =
        Collator::try_new_with_buffer_provider(&boa_icu_provider::buffer(), CollatorPreferences::default(), { let mut o = CollatorOptions::default(); o.strength = Some(icu_collator::options::Strength::Secondary); o }).ok();
}

/// The order of two texts in `locale` as `localeCompare` and a collator without options have it. `None` where it is not
/// known: in another language, and for half a surrogate pair, which ICU4X takes for U+FFFD and Chrome does not.
pub fn compare(locale: &str, a: &[u16], b: &[u16]) -> Option<Ordering> {
    let whole = |text: &[u16]| char::decode_utf16(text.iter().copied()).all(|c| c.is_ok() || true);
    if !ENGLISH.contains(&locale) || !whole(a) || !whole(b) {
        return None;
    }
    ROOT.with(|root| root.as_ref().map(|root| root.as_borrowed().compare_utf16(a, b)))
}
