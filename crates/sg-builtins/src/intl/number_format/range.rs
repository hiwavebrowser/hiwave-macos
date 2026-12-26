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

    fn has(&self, kind: &str) -> bool {
        self.fields.iter().any(|field| field.0 == kind)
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
    let same_sign = a.negative == b.negative;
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
    let (mut left, mut right) = (a.fields.len(), b.fields.len());
    let (mut from, mut to) = (0, 0);
    let mut label = None;
    let mut spaced = a.first_digit() != 0 || a.has("compact") || a.has("exponentSeparator");
    let percent = matches!(settings.style, Style::Percent | Style::Unit { .. } if a.text.ends_with('%'));
    if settings.notation == COMPACT_LONG {
        return Err(Halt::Unsupported("long compact number ranges"));
    }
    if percent {
        if a.first_digit() != 0 && a.value(0) == b.value(0) && !a.has("compact") && !a.has("exponentSeparator") {
            from = 1;
            to = 1;
            left -= 1;
            right -= 1;
            spaced = false;
        } else {
            spaced = true;
        }
    } else {
        match settings.style {
            Style::Currency { code, display: CURRENCY_NAME, .. } => {
                label = Some(("currency", std::borrow::Cow::Owned(format!(" {}", currency_names::name(&code, false)))));
            }
            Style::Unit { unit, display } => label = Some(("unit", unit_text(unit, display, false))),
            Style::Currency { code, display, .. } => {
                let prefix = symbol(&code, display);
                let same = a.value(0) == b.value(0) && a.first_digit() > 0 && b.first_digit() > 0;
                if same && (prefix.chars().count() > 1 || a.value(0) != prefix) {
                    from = a.first_digit();
                    to = b.first_digit();
                    if a.text.ends_with(')') && b.text.ends_with(')') {
                        left -= 1;
                        right -= 1;
                    }
                    spaced = a.has("compact") || a.has("exponentSeparator");
                }
            }
            _ => {}
        }
    }
    if label.is_some() {
        left -= 1;
        right -= 1;
        if left > 0 && a.value(left - 1) == " " {
            left -= 1;
        }
        if right > 0 && b.value(right - 1) == " " {
            right -= 1;
        }
    }
    // Chrome counts a non-breaking space after a shared currency code in the start span.
    // Both spans then end one unit early. A field crossing the end is marked shared.
    let shift = from > 0 && a.value(from - 1) == "\u{a0}";
    for i in 0..left {
        let source = if i < from - usize::from(shift) || (shift && i + 1 == left) { SHARED } else { START };
        put(a.fields[i].0, a.value(i), source)?;
    }
    put("literal", if spaced { " – " } else { "–" }, if shift { END } else { SHARED })?;
    for i in to..right {
        put(b.fields[i].0, b.value(i), if shift && i + 1 == right { SHARED } else { END })?;
    }
    if let Some((kind, label)) = label {
        if label.starts_with(' ') {
            put("literal", " ", SHARED)?;
        }
        put(kind, label.trim_start(), SHARED)?;
    } else {
        for i in right..b.fields.len() {
            put(b.fields[i].0, b.value(i), SHARED)?;
        }
    }
    Ok(())
}
