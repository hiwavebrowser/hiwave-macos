//! `Intl`, as far as it is built, and what its parts have in common: which locale a program asks for, and how it says
//! what else it wants.
//!
//! **Per-service locale lists.** The answers for `en` and `en-US` were compared with Chrome's. An unlisted language stops
//! the program, because English in its place would be a wrong answer. Without a language a program gets the host's
//! ([`sg_vm::Host::locale`]); it is never read from the system.
pub(crate) mod collator;
mod currency_names;
pub(crate) mod date_time_format;
mod decimal;
mod display_names;
pub(crate) mod duration_format;
mod list_format;
mod locale;
pub(crate) mod number_format;
mod plural_rules;
mod relative_time;
mod segmenter;
mod style;
mod values;

use crate::message::{tell, Part};
use crate::string::text::{length, work};
use crate::{absent, built, element, global, length_of, members, Out};
use sg_vm::{Args, Attrs, ErrorKind, Halt, Key, Local, Scope, Store, TagForm};

/// Its names in Chrome's order.
const NAMES: [&str; 13] = [
    "getCanonicalLocales",
    "supportedValuesOf",
    "DateTimeFormat",
    "NumberFormat",
    "Collator",
    "v8BreakIterator",
    "PluralRules",
    "RelativeTimeFormat",
    "ListFormat",
    "Locale",
    "DisplayNames",
    "Segmenter",
    "DurationFormat",
];

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let intl = cx.object()?;
    for name in NAMES {
        match name {
            "getCanonicalLocales" => members(&cx, intl, &[built(name, 1, get_canonical_locales::<S>)])?,
            "supportedValuesOf" => members(&cx, intl, &[built(name, 1, values::supported_values_of::<S>)])?,
            "DateTimeFormat" => date_time_format::install(&cx, intl)?,
            "DurationFormat" => duration_format::install(&cx, intl)?,
            "Collator" => collator::install(&cx, intl)?,
            "DisplayNames" => display_names::install(&cx, intl)?,
            "ListFormat" => list_format::install(&cx, intl)?,
            "Locale" => locale::install(&cx, intl)?,
            "NumberFormat" => number_format::install(&cx, intl)?,
            "Segmenter" => segmenter::install(&cx, intl)?,
            "RelativeTimeFormat" => relative_time::install(&cx, intl)?,
            "PluralRules" => plural_rules::install(&cx, intl)?,
            _ => absent(&cx, intl, &[name])?,
        }
    }
    cx.define(intl, Key::TO_STRING_TAG, cx.string("Intl")?, Attrs::CONFIGURABLE)?;
    global(&cx, "Intl", intl)
}

// These services use base language data for German and Japanese regions.
fn resolved_lang(names: &[&'static str], index: usize) -> &'static str {
    match names[index] {
        "de-DE" => "de",
        "ja-JP" => "ja",
        name => name,
    }
}

/// Default locale list for services with English data.
const ENGLISH: [&str; 2] = ["en", "en-US"];

/// Strips any singleton extensions (`-u-...`, `-t-...`, `-x-...`, etc.) from a canonical BCP-47 tag.
pub(super) fn base_locale_of(tag: &str) -> &str {
    let bytes = tag.as_bytes();
    let mut i = 0;
    while i + 2 < bytes.len() {
        if bytes[i] == b'-' && bytes[i + 2] == b'-' && bytes[i + 1].is_ascii_alphanumeric() {
            return &tag[..i];
        }
        i += 1;
    }
    tag
}

/// BCP-47 `BestAvailableLocale` lookup: strips subtags from right to left (and script subtags if
/// `<lang>-<region>` is available) to find the best match in `names`.
pub(super) fn best_available(base: &str, names: &[&str]) -> Option<usize> {
    let mut candidate = base;
    loop {
        if let Some(idx) = names.iter().position(|name| name.eq_ignore_ascii_case(candidate)) {
            return Some(idx);
        }
        let Some((head, _)) = candidate.rsplit_once('-') else {
            break;
        };
        candidate = head;
    }
    // Also check `<lang>-<region>` when a script subtag sits between them (e.g. `en-Latn-US` -> `en-US`).
    let mut parts = base.split('-');
    if let (Some(lang), Some(script), Some(region)) = (parts.next(), parts.next(), parts.next()) {
        if is_script(script) && is_region(region) {
            let short = format!("{lang}-{region}");
            if let Some(idx) = names.iter().position(|name| name.eq_ignore_ascii_case(&short)) {
                return Some(idx);
            }
        }
    }
    None
}

/// The locale for the `locales` a program gave, as its place in [`ENGLISH`]. Every tag is validated;
/// the first matching tag wins, otherwise falls back to the host locale.
fn locale<S: Store>(cx: &Scope<'_, S>, locales: Local) -> Result<usize, Halt> {
    service_locale(cx, locales, &ENGLISH)
}

fn service_locale<S: Store>(cx: &Scope<'_, S>, locales: Local, names: &[&str]) -> Result<usize, Halt> {
    let mut matched = None;
    each_tag(cx, locales, |cx, tag| {
        let canon = canonicalize_tag(cx, tag)?;
        if matched.is_none() {
            matched = best_available(base_locale_of(&canon), names);
        }
        Ok(())
    })?;
    if let Some(idx) = matched {
        return Ok(idx);
    }
    if let Some(host) = cx.locale() {
        return Ok(best_available(base_locale_of(host), names).unwrap_or(0));
    }
    Err(Halt::Unsupported("the locale of a host that gives none, or another than English"))
}

/// Hands `visit` the text of every tag in what a program gave as `locales`: nothing, a tag, or a list of them.
fn each_tag<S: Store>(
    cx: &Scope<'_, S>,
    locales: Local,
    mut visit: impl FnMut(&Scope<'_, S>, Local) -> Result<(), Halt>,
) -> Result<(), Halt> {
    let scope = cx.child();
    if scope.is_undefined(locales) {
        return Ok(());
    }
    if scope.is_string(locales) {
        return visit(&scope, locales);
    }
    if let Some(tag) = locale::tag_of(&scope, locales)? {
        return visit(&scope, tag);
    }
    if scope.is_nullish(locales) {
        return Err(scope.type_error("Cannot convert undefined or null to object"));
    }
    let list = scope.to_object(locales)?;
    for i in 0..length_of(&scope, list)? {
        scope.charge(1)?;
        let each = scope.child();
        let key = element(&each, i)?;
        if !each.has(list, key)? {
            continue;
        }
        let tag = each.get(list, key)?;
        if !each.is_string(tag) && !each.is_object(tag) {
            return Err(each.type_error("Language ID should be string or object."));
        }
        let tag = match locale::tag_of(&each, tag)? {
            Some(tag) => tag,
            None => each.to_string(tag)?,
        };
        visit(&each, tag)?;
    }
    Ok(())
}

pub(super) fn is_language(text: &str) -> bool {
    matches!(text.len(), 2 | 3 | 5..=8) && text.bytes().all(|c| c.is_ascii_alphabetic())
}

pub(super) fn is_script(text: &str) -> bool {
    text.len() == 4 && text.bytes().all(|c| c.is_ascii_alphabetic())
}

pub(super) fn is_region(text: &str) -> bool {
    let all = |is: fn(&u8) -> bool| text.as_bytes().iter().all(is);
    text.len() == 2 && all(u8::is_ascii_alphabetic) || text.len() == 3 && all(u8::is_ascii_digit)
}

/// Canonicalizes a single language tag string using the installed ICU4X tag canonicalizer.
/// Throws `RangeError` for structurally invalid tags.
pub(super) fn canonicalize_tag<S: Store>(cx: &Scope<'_, S>, tag: Local) -> Result<String, Halt> {
    cx.charge(work(length(cx, tag)))?;
    let units = cx.units(tag);
    if units.is_empty() || units.iter().any(|&u| u > 0x7f) {
        return Err(invalid(cx, "Invalid language tag: ", &units));
    }
    let text: String = units.iter().map(|&u| u as u8 as char).collect();
    cx.retag(TagForm::Canonical, &text).ok_or_else(|| invalid(cx, "Invalid language tag: ", &units))
}

/// `tag` in one of its forms, from the one who knows them all.
fn retag<S: Store>(cx: &Scope<'_, S>, form: TagForm, tag: &str) -> Result<String, Halt> {
    cx.retag(form, tag).ok_or(Halt::Unsupported("the forms of a language tag"))
}

/// `CanonicalizeLocaleList`.
pub(crate) fn canonical_list<S: Store>(cx: &Scope<'_, S>, locales: Local) -> Result<Vec<String>, Halt> {
    let mut list = Vec::new();
    each_tag(cx, locales, |cx, tag| {
        let tag = canonicalize_tag(cx, tag)?;
        cx.charge(work(list.len()))?;
        if !list.contains(&tag) {
            list.push(tag);
        }
        Ok(())
    })?;
    Ok(list)
}

fn array_of<'s, S: Store>(cx: &'s Scope<'_, S>, texts: impl IntoIterator<Item = impl AsRef<str>>) -> Out<'s> {
    let list = cx.array()?;
    for (i, text) in (0..).zip(texts) {
        let each = cx.child();
        each.create(list, Key::Index(i), each.string(text.as_ref())?)?;
    }
    Ok(list)
}

fn get_canonical_locales<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    array_of(cx, &canonical_list(cx, args.get(0))?)
}

/// `supportedLocalesOf` of the constructor whose function `asker` names. Chrome has many languages, so one that is not
/// English is not left out: it stops the program.
fn supported_locales_of<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, asker: &'static str) -> Out<'s> {
    supported_for(cx, args, asker, &ENGLISH)
}

fn supported_for<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, asker: &'static str, names: &[&str]) -> Out<'s> {
    let list = canonical_list(cx, args.get(0))?;
    Options::new(cx, args.get(1), asker)?.one_of("localeMatcher", &["best fit", "lookup"])?;
    let supported: Vec<String> = list
        .into_iter()
        .filter(|tag| best_available(base_locale_of(tag), names).is_some())
        .collect();
    array_of(cx, &supported)
}

fn supported_canonical<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, asker: &'static str) -> Out<'s> {
    let list = canonical_list(cx, args.get(0))?;
    Options::new(cx, args.get(1), asker)?.one_of("localeMatcher", &["best fit", "lookup"])?;
    let supported: Vec<String> = list
        .into_iter()
        .filter(|tag| {
            let lang = base_locale_of(tag).split('-').next().unwrap_or("");
            !lang.eq_ignore_ascii_case("und") && !lang.eq_ignore_ascii_case("zxx")
        })
        .collect();
    array_of(cx, &supported)
}

/// The `RangeError` for a text that cannot be what it has to be. Chrome puts it into the message in a way that changes a
/// zero and half a surrogate pair, so with one of those the program stops.
fn invalid<S: Store>(cx: &Scope<'_, S>, before: &str, units: &[u16]) -> Halt {
    if units.contains(&0) || String::from_utf16(units).is_err() {
        return Halt::Unsupported("the message for such a text");
    }
    tell(cx, ErrorKind::Range, &[Part::Text(before), Part::Units(units)])
}

/// What a program wants besides the locale: the properties of an object, or nothing.
struct Options<'a, 'v, S: Store> {
    cx: &'a Scope<'v, S>,
    from: Option<Local<'a>>,
    /// Who asks, for the errors.
    asker: &'static str,
}

impl<'a, 'v, S: Store> Options<'a, 'v, S> {
    fn new(cx: &'a Scope<'v, S>, given: Local<'a>, asker: &'static str) -> Result<Self, Halt> {
        let from = if cx.is_undefined(given) {
            None
        } else if cx.is_nullish(given) {
            return Err(cx.type_error(&format!("{asker} called on null or undefined")));
        } else {
            Some(cx.to_object(given)?)
        };
        Ok(Options { cx, from, asker })
    }

    fn get(&self, name: &str) -> Result<Local<'a>, Halt> {
        match self.from {
            Some(object) => self.cx.get_named(object, name),
            None => Ok(self.cx.undefined()),
        }
    }

    /// The place in `allowed` of the option's text; the first where it is not given.
    fn one_of(&self, name: &str, allowed: &[&str]) -> Result<usize, Halt> {
        let value = self.get(name)?;
        if self.cx.is_undefined(value) {
            return Ok(0);
        }
        self.place(name, value, allowed)
    }

    fn place(&self, name: &str, value: Local, allowed: &[&str]) -> Result<usize, Halt> {
        let units = self.cx.to_units(value)?;
        let refused = || {
            let parts =
                [Part::Text("Value "), Part::Units(&units), Part::Text(" out of range for "), Part::Text(self.asker)];
            tell(
                self.cx,
                ErrorKind::Range,
                &[&parts[..], &[Part::Text(" options property "), Part::Text(name)]].concat(),
            )
        };
        allowed.iter().position(|text| text.encode_utf16().eq(units.iter().copied())).ok_or_else(refused)
    }

    fn number(&self, name: &str, least: u32, most: u32) -> Result<Option<u32>, Halt> {
        within(self.cx, name, self.get(name)?, least, most)
    }
}

/// `DefaultNumberOption`: the value of the option `name` as a whole number, or `None` where it is not given.
fn within<S: Store>(cx: &Scope<'_, S>, name: &str, value: Local, least: u32, most: u32) -> Result<Option<u32>, Halt> {
    if cx.is_undefined(value) {
        return Ok(None);
    }
    let number = cx.to_number(value)?;
    if !(f64::from(least)..=f64::from(most)).contains(&number) {
        return Err(cx.range_error(&format!("{name} value is out of range.")));
    }
    Ok(Some(number as u32))
}
