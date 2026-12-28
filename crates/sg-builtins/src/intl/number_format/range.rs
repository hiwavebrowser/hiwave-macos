//! English number ranges. Keep each endpoint in one buffer with boundaries into it, so
//! deciding which affixes to share does not need a second rounding pass or a JS parts array.
use super::*;
use crate::message::{tell, Part};
use sg_vm::ErrorKind;

const START: &str = "startRange";
const END: &str = "endRange";
const SHARED: &str = "shared";

#[derive(Default)]
struct Endpoint {
    text: String,
    fields: Vec<(&'static str, usize)>,
}

impl Endpoint {
    fn new(settings: Settings, n: Number) -> Result<Self, Halt> {
        let mut out = Self::default();
        settings.write(n, |kind, value| {
            out.fields.push((kind, out.text.len()));
            out.text.push_str(value);
            Ok(())
        })?;
        Ok(out)
    }

    fn offset(&self, i: usize) -> usize {
        self.fields.get(i).map_or(self.text.len(), |field| field.1)
    }

    fn value(&self, i: usize) -> &str {
        &self.text[self.offset(i)..self.offset(i + 1)]
    }

    fn first_digit(&self) -> usize {
        self.fields.iter().position(|f| matches!(f.0, "integer" | "infinity")).unwrap_or(self.fields.len())
    }

    /// The exponent stays with its own endpoint. Compact notation can be shared.
    fn after_digits(&self) -> usize {
        self.fields.iter().rposition(|field| matches!(field.0, "integer" | "infinity" | "fraction" | "exponentInteger"))
            .map_or(0, |i| i + 1)
    }

    fn before_label(&self, label: bool) -> usize {
        let mut end = self.fields.len();
        if label {
            end -= 1;
            if end > 0 && self.value(end - 1) == " " {
                end -= 1;
            }
        }
        end
    }

}

pub(super) fn format<'s, S: Store, const PARTS: bool>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if !is_format(cx, args.this()) {
        let method = if PARTS { "Intl.NumberFormat.prototype.formatRangeToParts" } else { "Intl.NumberFormat.prototype.formatRange" };
        return Err(wrong_receiver(cx, args.this(), method));
    }
    let settings = settings_of(cx, args.this())?;
    let (start, end) = (args.get(0), args.get(1));
    if cx.is_undefined(start) {
        return Err(cx.type_error("Invalid start : undefined"));
    }
    if cx.is_undefined(end) {
        return Err(cx.type_error("Invalid end : undefined"));
    }
    let a = Number::of(cx, start)?;
    let b = Number::of(cx, end)?;
    if matches!(a.size, Size::NotANumber) {
        return Err(tell(cx, ErrorKind::Range, &[Part::Text("Invalid start : "), Part::Value(start)]));
    }
    if matches!(b.size, Size::NotANumber) {
        return Err(tell(cx, ErrorKind::Range, &[Part::Text("Invalid end : "), Part::Value(end)]));
    }
    let zero = |n: &Number| matches!(&n.size, Size::Finite(d) if d.is_zero());
    let same_sign = a.negative == b.negative || (zero(&a) && zero(&b));
    let a = Endpoint::new(settings, a)?;
    let b = Endpoint::new(settings, b)?;
    let list = if PARTS { cx.array()? } else { cx.undefined() };
    let mut text = String::new();
    write(settings, same_sign, &a, &b, |kind, value, source| {
        if PARTS {
            let each = cx.child();
            let piece = each.object()?;
            for (key, field) in [("type", kind), ("value", value), ("source", source)] {
                each.create(piece, each.key(key)?, each.string(field)?)?;
            }
            each.create(list, Key::Index(each.array_length(list)), piece)?;
        } else {
            text.push_str(value);
        }
        Ok(())
    })?;
    if PARTS { Ok(list) } else { cx.string(&text) }
}

fn write(
    settings: Settings, same_sign: bool, a: &Endpoint, b: &Endpoint,
    mut put: impl FnMut(&str, &str, &str) -> Result<(), Halt>,
) -> Result<(), Halt> {
    if same_sign && a.text == b.text {
        if !a.text.starts_with('(') {
            put("approximatelySign", "~", SHARED)?;
        }
        for (i, field) in a.fields.iter().enumerate() {
            put(field.0, a.value(i), SHARED)?;
        }
        return Ok(());
    }
    // English plural ranges take the plural label even when the last endpoint is one.
    use std::borrow::Cow;
    let label = match settings.style {
        Style::Currency { code, display: CURRENCY_NAME, .. } => {
            Some(("currency", Cow::Owned(format!(" {}", currency_names::name(&code, false)))))
        }
        Style::Unit { unit, display } if !a.text.ends_with('%') || settings.is_compact() => {
            Some(("unit", unit_text(unit, display, false)))
        }
        Style::Percent if settings.is_compact() => Some(("unit", Cow::Borrowed("%"))),
        _ => None,
    };
    let (a_end, b_end) = (a.before_label(label.is_some()), b.before_label(label.is_some()));
    let (first, second) = (a.first_digit(), b.first_digit());
    let (after, last) = (a.after_digits(), b.after_digits());
    let prefix = a.text[..a.offset(first)].trim_end_matches('\u{a0}');
    let suffix = &a.text[a.offset(after)..a.offset(a_end)];
    // A common multi-character affix wraps the range. Single signs and single
    // currency symbols repeat. Currency spacing is inserted separately from the prefix.
    let collapse = prefix.chars().count() + suffix.chars().count() > 1
        && prefix == b.text[..b.offset(second)].trim_end_matches('\u{a0}')
        && suffix == &b.text[b.offset(last)..b.offset(b_end)];
    let (from, to, left, right) = if collapse { (first, second, after, last) } else { (0, 0, a_end, b_end) };
    let spaced = (!collapse && (first > 0 || after < a_end))
        || a.fields.iter().any(|field| field.0 == "exponentSeparator");
    // Chrome counts a non-breaking space after a shared currency code in the start span.
    // Both spans then end one unit early. A field crossing the end is marked shared.
    let shift = from > 0 && a.value(from - 1) == "\u{a0}";
    // Adjacent accounting parentheses and the separator form one literal in Chrome.
    let close = !collapse && a.text.ends_with(')');
    let open = !collapse && b.text.starts_with('(');
    let dash = match (close, open) {
        (true, true) => ") – (",
        (true, false) => ") – ",
        (false, true) => " – (",
        (false, false) if spaced => " – ",
        _ => "–",
    };
    for i in 0..left - usize::from(close) {
        let source = if i < from - usize::from(shift) || (shift && i + 1 == left) { SHARED } else { START };
        put(a.fields[i].0, a.value(i), source)?;
    }
    put("literal", dash, if shift { END } else { SHARED })?;
    for i in to + usize::from(open)..right {
        put(b.fields[i].0, b.value(i), if shift && i + 1 == right { SHARED } else { END })?;
    }
    for i in right..b_end {
        put(b.fields[i].0, b.value(i), SHARED)?;
    }
    if let Some((kind, label)) = label {
        if label.starts_with(' ') {
            put("literal", " ", SHARED)?;
        }
        put(kind, label.trim_start(), SHARED)?;
    }
    Ok(())
}
