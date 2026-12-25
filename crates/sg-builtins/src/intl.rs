//! `Intl`, as far as it is built, and what its parts have in common: which locale a program asks for, and how it says
//! what else it wants.
//!
//! **English only, by a list.** The answers for `en` and `en-US` were compared with Chrome's. Any other language stops
//! the program, because English in its place would be a wrong answer. Without a language a program gets the host's
//! ([`sg_vm::Host::locale`]); it is never read from the system.
mod decimal;
pub(crate) mod number_format;
mod plural_rules;

use crate::message::{tell, Part};
use crate::string::text::{length, work};
use crate::{absent, element, global, length_of};
use sg_vm::{Attrs, ErrorKind, Halt, Key, Local, Scope, Store};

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
            "NumberFormat" => number_format::install(&cx, intl)?,
            "PluralRules" => plural_rules::install(&cx, intl)?,
            _ => absent(&cx, intl, &[name])?,
        }
    }
    cx.define(intl, Key::TO_STRING_TAG, cx.string("Intl")?, Attrs::CONFIGURABLE)?;
    global(&cx, "Intl", intl)
}

/// The locales there are answers for.
const ENGLISH: [&str; 2] = ["en", "en-US"];
const OTHER_LANGUAGE: Halt = Halt::Unsupported("a language other than English");

/// The locale for the `locales` a program gave, as its place in [`ENGLISH`]. Every tag is looked at, as a wrong one is an
/// error wherever it stands; the first decides.
fn locale<S: Store>(cx: &Scope<'_, S>, locales: Local) -> Result<usize, Halt> {
    let scope = cx.child();
    if scope.is_string(locales) {
        return language(&scope, locales)?.ok_or(OTHER_LANGUAGE);
    }
    if !scope.is_undefined(locales) {
        if scope.is_nullish(locales) {
            return Err(scope.type_error("Cannot convert undefined or null to object"));
        }
        let list = scope.to_object(locales)?;
        let mut first = None;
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
            let found = language(&each, each.to_string(tag)?)?;
            first.get_or_insert(found);
        }
        if let Some(first) = first {
            return first.ok_or(OTHER_LANGUAGE);
        }
    }
    let hosts = scope.locale().and_then(|locale| ENGLISH.iter().position(|name| *name == locale));
    hosts.ok_or(Halt::Unsupported("the locale of a host that gives none, or another than English"))
}

/// The place in [`ENGLISH`] of the locale `tag` names, or `None` for another language. Throws for what is no language at
/// all. A tag with more to it than a language and a region is not judged here.
fn language<S: Store>(cx: &Scope<'_, S>, tag: Local) -> Result<Option<usize>, Halt> {
    cx.charge(work(length(cx, tag)))?;
    let units = cx.units(tag);
    let is = |name: &&str| {
        name.len() == units.len()
            && name.bytes().zip(&units).all(|(c, unit)| u8::try_from(*unit).is_ok_and(|u| u.eq_ignore_ascii_case(&c)))
    };
    if let Some(at) = ENGLISH.iter().position(is) {
        return Ok(Some(at));
    }
    let mut parts = units.split(|unit| *unit == u16::from(b'-'));
    let letters = |part: &[u16]| part.iter().all(|unit| u8::try_from(*unit).is_ok_and(|c| c.is_ascii_alphabetic()));
    if !parts.next().is_some_and(|part| matches!(part.len(), 2 | 3 | 5..=8) && letters(part)) {
        return Err(invalid(cx, "Invalid language tag: ", &units));
    }
    match (parts.next(), parts.next()) {
        (None, _) => Ok(None),
        (Some(region), None) if region.len() == 2 && letters(region) => Ok(None),
        _ => Err(OTHER_LANGUAGE),
    }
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
