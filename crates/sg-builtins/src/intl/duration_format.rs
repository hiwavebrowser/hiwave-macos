//! `Intl.DurationFormat` (ECMA-402 §12).
mod format;
mod parse;

use self::format::{format_duration, Part};
use self::parse::to_duration_record;
use super::{base_locale_of, canonical_list, invalid, supported_canonical, Options};
use crate::iterator::wrong_receiver;
use crate::{built, link, members, Out};
use sg_vm::{names, Args, Attrs, Class, Halt, Key, Local, Scope, Store};

const PACKED: u8 = 0;
const LOCALE: u8 = 1;
const NU: u8 = 2;
const SLOTS: u8 = 3;

pub(super) const BASE_STYLES: [&str; 4] = ["long", "short", "narrow", "digital"];
pub(super) const UNIT_STYLES: [&str; 5] = ["long", "short", "narrow", "numeric", "2-digit"];
pub(super) const DISPLAYS: [&str; 2] = ["auto", "always"];

pub(super) const LONG: u8 = 0;
pub(super) const SHORT: u8 = 1;
pub(super) const NARROW: u8 = 2;
pub(super) const NUMERIC: u8 = 3;
pub(super) const TWO_DIGIT: u8 = 4;
pub(super) const DIGITAL: u8 = 3;

pub(super) const AUTO: u8 = 0;
pub(super) const ALWAYS: u8 = 1;

pub(super) const UNIT_NAMES: [(&str, &str, &str); 10] = [
    ("years", "yearsDisplay", "year"),
    ("months", "monthsDisplay", "month"),
    ("weeks", "weeksDisplay", "week"),
    ("days", "daysDisplay", "day"),
    ("hours", "hoursDisplay", "hour"),
    ("minutes", "minutesDisplay", "minute"),
    ("seconds", "secondsDisplay", "second"),
    ("milliseconds", "millisecondsDisplay", "millisecond"),
    ("microseconds", "microsecondsDisplay", "microsecond"),
    ("nanoseconds", "nanosecondsDisplay", "nanosecond"),
];

#[derive(Clone, Copy, Debug)]
pub(super) struct Config {
    pub base_style: u8,
    pub styles: [u8; 10],
    pub displays: [u8; 10],
    pub frac_digits: Option<u8>,
}

impl Config {
    fn pack(self) -> f64 {
        let mut bits = u64::from(self.base_style & 3);
        let mut shift = 2u32;
        for i in 0..10 {
            bits |= u64::from(self.styles[i] & 7) << shift;
            shift += 3;
        }
        for i in 0..10 {
            bits |= u64::from(self.displays[i] & 1) << shift;
            shift += 1;
        }
        let frac = self.frac_digits.map_or(15u64, u64::from);
        bits |= (frac & 15) << shift;
        bits as f64
    }

    fn unpack(raw: f64) -> Self {
        let bits = raw as u64;
        let base_style = (bits & 3) as u8;
        let mut shift = 2u32;
        let mut styles = [0u8; 10];
        for s in &mut styles {
            *s = ((bits >> shift) & 7) as u8;
            shift += 3;
        }
        let mut displays = [0u8; 10];
        for d in &mut displays {
            *d = ((bits >> shift) & 1) as u8;
            shift += 1;
        }
        let frac = ((bits >> shift) & 15) as u8;
        let frac_digits = (frac <= 9).then_some(frac);
        Config { base_style, styles, displays, frac_digits }
    }
}

pub(super) fn install<S: Store>(outer: &Scope<'_, S>, intl: Local) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.object()?;
    let maker = cx.constructor("DurationFormat", 0, construct::<S>)?;
    cx.define(maker, names::PROTOTYPE, proto, Attrs::NONE)?;
    members(&cx, maker, &[built("supportedLocalesOf", 1, supported::<S>)])?;
    cx.define(intl, cx.key("DurationFormat")?, maker, Attrs::HIDDEN)?;
    link(&cx, proto, maker)?;
    members(
        &cx,
        proto,
        &[
            built("resolvedOptions", 0, resolved_options::<S>),
            built("format", 1, format_fn::<S>),
            built("formatToParts", 1, format_to_parts::<S>),
        ],
    )?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string("Intl.DurationFormat")?, Attrs::CONFIGURABLE)
}

fn supported<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    supported_canonical(cx, &args, "Intl.DurationFormat.supportedLocalesOf")
}

fn is_bcp47_type(text: &str) -> bool {
    !text.is_empty()
        && text.is_ascii()
        && text.split('-').all(|p| (3..=8).contains(&p.len()) && p.bytes().all(|c| c.is_ascii_alphanumeric()))
}

fn extract_u_nu(tag: &str) -> Option<&str> {
    let mut parts = tag.split('-');
    while let Some(part) = parts.next() {
        if part.eq_ignore_ascii_case("u") {
            let mut key = None;
            for sub in parts {
                if sub.len() == 1 {
                    break;
                }
                if sub.len() == 2 {
                    key = Some(sub);
                } else if key.is_some_and(|k| k.eq_ignore_ascii_case("nu")) {
                    return Some(sub);
                }
            }
            break;
        }
    }
    None
}

fn supported_nu(nu: &str) -> Option<&str> {
    const SUPPORTED: &str = "adlm ahom arab arabext bali beng bhks brah cakm cham deva diak fullwide gara gong gonm gujr gukh guru hanidec hmng hmnp java kali kawi khmr knda krai lana lanatham laoo latn lepc limb mathbold mathdbl mathmono mathsanb mathsans mlym modi mong mroo mtei mymr mymrepka mymrpao mymrshan mymrtlng nagm newa nkoo olck onao orya osma outlined rohg saur segment shrd sind sinh sora sund sunu takr talu tamldec telu thai tibt tirh tnsa tols vaii wara wcho";
    SUPPORTED.split_ascii_whitespace().find(|s| s.eq_ignore_ascii_case(nu))
}

fn init_duration_format<S: Store>(
    cx: &Scope<'_, S>,
    locales: Local,
    options: Local,
) -> Result<(Config, String, String), Halt> {
    let list = canonical_list(cx, locales)?;
    let chosen_tag = list.first().map(String::as_str);
    let resolved_locale = chosen_tag
        .map(|t| base_locale_of(t).to_owned())
        .or_else(|| cx.locale().map(str::to_owned))
        .ok_or(Halt::Unsupported("the locale of a host that gives none, or another than English"))?;

    if !cx.is_undefined(options) && !cx.is_object(options) {
        return Err(cx.type_error("Options must be an object"));
    }
    let opts = Options::new(cx, options, "Intl.DurationFormat")?;
    opts.one_of("localeMatcher", &["best fit", "lookup"])?;

    let nu_opt = match opts.get("numberingSystem")? {
        v if cx.is_undefined(v) => None,
        v => {
            let units = cx.to_units(v)?;
            let s = String::from_utf16_lossy(&units);
            if !is_bcp47_type(&s) {
                return Err(invalid(cx, "Invalid numberingSystem : ", &units));
            }
            Some(s.to_ascii_lowercase())
        }
    };
    let nu_from_opt = nu_opt.as_deref().and_then(supported_nu);
    let nu_from_tag = chosen_tag.and_then(extract_u_nu).and_then(supported_nu);
    let num_sys = nu_from_opt.or(nu_from_tag).unwrap_or("latn").to_owned();
    let keep_tag_nu = nu_from_tag.is_some() && (nu_from_opt.is_none() || nu_from_opt == nu_from_tag);
    let final_locale = if keep_tag_nu {
        format!("{resolved_locale}-u-nu-{}", nu_from_tag.unwrap())
    } else {
        resolved_locale
    };

    let base_style = match opts.get("style")? {
        v if cx.is_undefined(v) => SHORT,
        v => opts.place("style", v, &BASE_STYLES)? as u8,
    };

    let (styles, displays) = read_unit_options(cx, &opts, base_style)?;
    let frac_digits = opts.number("fractionalDigits", 0, 9)?.map(|n| n as u8);
    Ok((Config { base_style, styles, displays, frac_digits }, final_locale, num_sys))
}

pub(crate) fn duration_to_locale<'s, S: Store>(
    cx: &'s Scope<'_, S>,
    dur_val: Local<'s>,
    locales: Local<'s>,
    options: Local<'s>,
) -> Out<'s> {
    let (cfg, locale, nu) = init_duration_format(cx, locales, options)?;
    let rec = to_duration_record(cx, dur_val)?;
    let parts = format_duration(cfg, &locale, &nu, &rec);
    let mut text = String::new();
    for p in parts {
        text.push_str(&p.value);
    }
    cx.string(&text)
}

fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if args.new_target().is_none() {
        return Err(cx.type_error("Constructor Intl.DurationFormat requires 'new'"));
    }
    let default = cx.get(args.callee(), names::PROTOTYPE)?;
    let proto = match args.new_target() {
        Some(target) if !cx.same(target, args.callee()) => {
            let own = cx.get(target, names::PROTOTYPE)?;
            if cx.is_object(own) { own } else { default }
        }
        _ => default,
    };
    let made = cx.object_with(proto, Class::DurationFormat, SLOTS)?;
    let (cfg, final_locale, num_sys) = init_duration_format(cx, args.get(0), args.get(1))?;
    cx.set_slot(made, PACKED, cx.number(cfg.pack()));
    cx.set_slot(made, LOCALE, cx.string(&final_locale)?);
    cx.set_slot(made, NU, cx.string(&num_sys)?);
    Ok(made)
}

fn read_unit_options<S: Store>(
    cx: &Scope<'_, S>,
    opts: &Options<'_, '_, S>,
    base_style: u8,
) -> Result<([u8; 10], [u8; 10]), Halt> {
    let mut styles = [0u8; 10];
    let mut displays = [0u8; 10];
    let mut prev_style: Option<u8> = None;
    let mut prev_fractional = false;

    for i in 0..10 {
        let (unit_key, display_key, _) = UNIT_NAMES[i];
        let allowed: &[&str] = match i {
            0..=3 => &UNIT_STYLES[..3],
            4..=6 => &UNIT_STYLES[..5],
            _ => &UNIT_STYLES[..4],
        };
        let digital_base = if i <= 3 { SHORT } else { NUMERIC };
        let style_val = opts.get(unit_key)?;
        let explicit_style = if cx.is_undefined(style_val) {
            None
        } else {
            Some(opts.place(unit_key, style_val, allowed)? as u8)
        };

        let mut display_default = ALWAYS;
        let mut style = match explicit_style {
            Some(s) => s,
            None => {
                if base_style == DIGITAL {
                    if i != 5 && i != 6 {
                        display_default = AUTO;
                    }
                    digital_base
                } else if prev_fractional || matches!(prev_style, Some(NUMERIC | TWO_DIGIT)) {
                    display_default = AUTO;
                    NUMERIC
                } else {
                    display_default = AUTO;
                    base_style
                }
            }
        };

        let is_fractional = i >= 7 && style == NUMERIC;
        if is_fractional {
            display_default = AUTO;
        }

        let disp_val = opts.get(display_key)?;
        let display = if cx.is_undefined(disp_val) {
            display_default
        } else {
            opts.place(display_key, disp_val, &DISPLAYS)? as u8
        };

        if display == ALWAYS && is_fractional {
            return Err(cx.range_error("Invalid display option for fractional unit"));
        }
        if prev_fractional && !is_fractional {
            return Err(cx.range_error("Invalid style after fractional unit"));
        }
        if matches!(prev_style, Some(NUMERIC | TWO_DIGIT)) {
            if !is_fractional && style != NUMERIC && style != TWO_DIGIT {
                return Err(cx.range_error("Invalid style after numeric or 2-digit unit"));
            }
            if (i == 5 || i == 6) && style == NUMERIC {
                style = TWO_DIGIT;
            }
        }

        styles[i] = style;
        displays[i] = display;
        prev_style = Some(style);
        prev_fractional = is_fractional;
    }
    Ok((styles, displays))
}

fn check_df<S: Store>(cx: &Scope<'_, S>, this: Local, method: &str) -> Result<(Config, String, String), Halt> {
    if !cx.is_object(this) || cx.class(this) != Class::DurationFormat {
        return Err(wrong_receiver(cx, this, method));
    }
    let cfg = Config::unpack(cx.to_number(cx.slot(this, PACKED)?)?);
    let locale = String::from_utf16_lossy(&cx.units(cx.slot(this, LOCALE)?));
    let nu = String::from_utf16_lossy(&cx.units(cx.slot(this, NU)?));
    Ok((cfg, locale, nu))
}

fn resolved_options<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (cfg, locale, nu) = check_df(cx, args.this(), "Intl.DurationFormat.prototype.resolvedOptions")?;
    let out = cx.object()?;
    cx.create(out, cx.key("locale")?, cx.string(&locale)?)?;
    cx.create(out, cx.key("numberingSystem")?, cx.string(&nu)?)?;
    cx.create(out, cx.key("style")?, cx.string(BASE_STYLES[cfg.base_style as usize])?)?;
    for i in 0..10 {
        let (uk, dk, _) = UNIT_NAMES[i];
        cx.create(out, cx.key(uk)?, cx.string(UNIT_STYLES[cfg.styles[i] as usize])?)?;
        cx.create(out, cx.key(dk)?, cx.string(DISPLAYS[cfg.displays[i] as usize])?)?;
    }
    if let Some(d) = cfg.frac_digits {
        cx.create(out, cx.key("fractionalDigits")?, cx.int(i32::from(d)))?;
    }
    Ok(out)
}

fn format_fn<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (cfg, locale, nu) = check_df(cx, args.this(), "Intl.DurationFormat.prototype.format")?;
    let rec = to_duration_record(cx, args.get(0))?;
    let parts = format_duration(cfg, &locale, &nu, &rec);
    let mut text = String::new();
    for p in parts {
        text.push_str(&p.value);
    }
    cx.string(&text)
}

fn format_to_parts<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (cfg, locale, nu) = check_df(cx, args.this(), "Intl.DurationFormat.prototype.formatToParts")?;
    let rec = to_duration_record(cx, args.get(0))?;
    let parts = format_duration(cfg, &locale, &nu, &rec);
    let list = cx.array()?;
    for (i, Part { kind, value, unit }) in parts.into_iter().enumerate() {
        let each = cx.child();
        let obj = each.object()?;
        each.create(obj, each.key("type")?, each.string(kind)?)?;
        each.create(obj, each.key("value")?, each.string(&value)?)?;
        if let Some(u) = unit {
            each.create(obj, each.key("unit")?, each.string(u)?)?;
        }
        each.create(list, Key::Index(i as u32), obj)?;
    }
    Ok(list)
}
