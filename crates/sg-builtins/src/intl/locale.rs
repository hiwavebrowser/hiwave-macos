//! `Intl.Locale` with full Unicode Locale Identifier (`-u-` extensions) and locale info support.
use super::{base_locale_of, is_language, is_region, is_script, retag, Options};
use crate::iterator::wrong_receiver;
use crate::string::text::{length, work};
use crate::{built, create_from, kept, link, members, Out};
use sg_vm::{names, Args, Attrs, Class, Halt, Key, Local, NativeFn, Scope, Store, TagForm};

const PROTO: usize = kept::LOCALE;
/// The slot of an object of the class: its tag, in its canonical form.
const TAG: u8 = 0;
const SLOTS: u8 = 1;

pub(super) fn install<S: Store>(cx: &Scope<'_, S>, intl: Local) -> Result<(), Halt> {
    let cx = cx.child();
    let proto = cx.object()?;
    cx.keep(PROTO, proto);
    let maker = cx.constructor("Locale", 1, construct::<S>)?;
    cx.define(maker, names::PROTOTYPE, proto, Attrs::NONE)?;
    cx.define(intl, cx.key("Locale")?, maker, Attrs::HIDDEN)?;
    link(&cx, proto, maker)?;
    let methods = [
        built("toString", 0, to_string::<S>),
        built("maximize", 0, maximize::<S>),
        built("minimize", 0, minimize::<S>),
    ];
    members(&cx, proto, &methods)?;
    let getters: [(&str, NativeFn<S>); 11] = [
        ("language", language::<S>),
        ("script", script::<S>),
        ("region", region::<S>),
        ("baseName", base_name::<S>),
        ("calendar", calendar::<S>),
        ("caseFirst", case_first::<S>),
        ("collation", collation::<S>),
        ("firstDayOfWeek", first_day_of_week::<S>),
        ("hourCycle", hour_cycle::<S>),
        ("numeric", numeric::<S>),
        ("numberingSystem", numbering_system::<S>),
    ];
    for (name, getter) in getters {
        let each = cx.child();
        let getter = each.function(&format!("get {name}"), 0, getter)?;
        each.define_accessor(proto, each.key(name)?, getter, each.undefined(), Attrs::CONFIGURABLE)?;
    }
    let info = [
        built("getCalendars", 0, info::<S, 0>),
        built("getCollations", 0, info::<S, 1>),
        built("getHourCycles", 0, info::<S, 2>),
        built("getNumberingSystems", 0, info::<S, 3>),
        built("getTimeZones", 0, info::<S, 4>),
        built("getTextInfo", 0, info::<S, 5>),
        built("getWeekInfo", 0, info::<S, 6>),
    ];
    members(&cx, proto, &info)?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string("Intl.Locale")?, Attrs::CONFIGURABLE)
}

/// The tag of `value` if it is an object of the class.
pub(super) fn tag_of<'s, S: Store>(cx: &'s Scope<'_, S>, value: Local) -> Result<Option<Local<'s>>, Halt> {
    if cx.is_object(value) && cx.class(value) == Class::Locale {
        cx.slot(value, TAG).map(Some)
    } else {
        Ok(None)
    }
}

fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    const MISSING: &str = "First argument to Intl.Locale constructor can't be empty or missing";
    const WRONG: &str = "Incorrect locale information provided";
    if args.new_target().is_none() {
        return Err(cx.type_error("Constructor Intl.Locale requires 'new'"));
    }
    let made = create_from(cx, &args, PROTO, Class::Locale, SLOTS)?;
    cx.set_slot(made, TAG, cx.undefined());
    let given = args.get(0);
    if !cx.is_string(given) && !cx.is_object(given) {
        return Err(cx.type_error(MISSING));
    }
    let given = match tag_of(cx, given)? {
        Some(tag) => tag,
        None => cx.to_string(given)?,
    };
    let options = Options::new(cx, args.get(1), "Intl.Locale")?;
    cx.charge(work(length(cx, given)))?;
    let units = cx.units(given);
    if units.is_empty() {
        return Err(cx.range_error(MISSING));
    }
    if units.iter().any(|&u| u > 0x7f) {
        return Err(cx.range_error(WRONG));
    }
    let raw: String = units.iter().map(|&u| u as u8 as char).collect();
    let tag = cx.retag(TagForm::Canonical, &raw).ok_or_else(|| cx.range_error(WRONG))?;
    let part = |name: &str, is: fn(&str) -> bool| -> Result<Option<String>, Halt> {
        let value = options.get(name)?;
        if cx.is_undefined(value) {
            return Ok(None);
        }
        let text = String::from_utf16_lossy(&cx.to_units(value)?);
        if is(&text) {
            Ok(Some(text))
        } else {
            Err(cx.range_error(WRONG))
        }
    };
    let new = [part("language", is_language)?, part("script", is_script)?, part("region", is_region)?];
    let u_opts = read_u_options(cx, &options, WRONG)?;
    let tag = if new.iter().all(Option::is_none) && u_opts.is_empty() {
        tag
    } else {
        let rebuilt = rebuild_tag(&tag, &new, &u_opts);
        retag(cx, TagForm::Canonical, &rebuilt)?
    };
    cx.set_slot(made, TAG, cx.string(&tag)?);
    Ok(made)
}

fn is_type_value(text: &str) -> bool {
    !text.is_empty()
        && text.is_ascii()
        && text
            .split('-')
            .all(|p| (3..=8).contains(&p.len()) && p.bytes().all(|c| c.is_ascii_alphanumeric()))
}

fn read_u_options<S: Store>(
    cx: &Scope<'_, S>,
    options: &Options<'_, '_, S>,
    wrong: &str,
) -> Result<Vec<(&'static str, String)>, Halt> {
    let mut out = Vec::new();
    let opt_str = |name: &str| -> Result<Option<String>, Halt> {
        let v = options.get(name)?;
        if cx.is_undefined(v) {
            return Ok(None);
        }
        let units = cx.to_units(v)?;
        if units.iter().any(|&u| u > 0x7f) {
            return Err(cx.range_error(wrong));
        }
        Ok(Some(units.iter().map(|&u| u as u8 as char).collect()))
    };
    if let Some(v) = opt_str("calendar")? {
        if !is_type_value(&v) { return Err(cx.range_error(wrong)); }
        out.push(("ca", v.to_ascii_lowercase()));
    }
    if let Some(v) = opt_str("collation")? {
        if !is_type_value(&v) { return Err(cx.range_error(wrong)); }
        out.push(("co", v.to_ascii_lowercase()));
    }
    if let Some(v) = opt_str("firstDayOfWeek")? {
        let low = v.to_ascii_lowercase();
        let mapped = match low.as_str() {
            "0" | "7" | "sun" => "sun",
            "1" | "mon" => "mon",
            "2" | "tue" => "tue",
            "3" | "wed" => "wed",
            "4" | "thu" => "thu",
            "5" | "fri" => "fri",
            "6" | "sat" => "sat",
            _ => return Err(cx.range_error(wrong)),
        };
        out.push(("fw", mapped.to_owned()));
    }
    if let Some(v) = opt_str("hourCycle")? {
        let low = v.to_ascii_lowercase();
        if !matches!(low.as_str(), "h11" | "h12" | "h23" | "h24") {
            return Err(cx.range_error(wrong));
        }
        out.push(("hc", low));
    }
    if let Some(v) = opt_str("caseFirst")? {
        let low = v.to_ascii_lowercase();
        if !matches!(low.as_str(), "upper" | "lower" | "false") {
            return Err(cx.range_error(wrong));
        }
        out.push(("kf", low));
    }
    let num_val = options.get("numeric")?;
    if !cx.is_undefined(num_val) {
        let b = cx.to_boolean(num_val);
        out.push(("kn", if b { "true".to_owned() } else { "false".to_owned() }));
    }
    if let Some(v) = opt_str("numberingSystem")? {
        if !is_type_value(&v) { return Err(cx.range_error(wrong)); }
        out.push(("nu", v.to_ascii_lowercase()));
    }
    Ok(out)
}

/// Parses the `-u-` extension (attributes + keyword map) and other extensions from a canonical tag.
fn split_extensions(tag: &str) -> (&str, Vec<&str>, Vec<(String, String)>, Vec<String>) {
    let base = base_locale_of(tag);
    let rest = tag.strip_prefix(base).and_then(|s| s.strip_prefix('-')).unwrap_or("");
    let mut u_attrs: Vec<&str> = Vec::new();
    let mut u_kws: Vec<(String, String)> = Vec::new();
    let mut other_exts: Vec<String> = Vec::new();
    if rest.is_empty() {
        return (base, u_attrs, u_kws, other_exts);
    }
    let parts: Vec<&str> = rest.split('-').collect();
    let mut i = 0;
    while i < parts.len() {
        let s = parts[i];
        i += 1;
        if s == "x" {
            let mut ext = String::from("x");
            while i < parts.len() {
                ext.push('-');
                ext.push_str(parts[i]);
                i += 1;
            }
            other_exts.push(ext);
            break;
        } else if s == "u" {
            while i < parts.len() && parts[i].len() >= 3 {
                u_attrs.push(parts[i]);
                i += 1;
            }
            while i < parts.len() && parts[i].len() == 2 {
                let k = parts[i].to_owned();
                i += 1;
                let mut vals = Vec::new();
                while i < parts.len() && parts[i].len() >= 3 {
                    vals.push(parts[i]);
                    i += 1;
                }
                u_kws.push((k, vals.join("-")));
            }
        } else {
            let mut ext = String::from(s);
            while i < parts.len() && parts[i].len() > 1 {
                ext.push('-');
                ext.push_str(parts[i]);
                i += 1;
            }
            other_exts.push(ext);
        }
    }
    (base, u_attrs, u_kws, other_exts)
}

fn rebuild_tag(tag: &str, new: &[Option<String>; 3], u_opts: &[(&'static str, String)]) -> String {
    let (base, u_attrs, mut u_kws, other_exts) = split_extensions(tag);
    let parts = Parts::of(base);
    let mut out = String::new();
    let old = [Some(parts.language), parts.script, parts.region];
    for p in new.iter().zip(old).filter_map(|(n, o)| n.as_deref().or(o)) {
        if !out.is_empty() {
            out.push('-');
        }
        out.push_str(p);
    }
    for v in parts.variants {
        out.push('-');
        out.push_str(v);
    }
    for (k, v) in u_opts {
        if let Some(slot) = u_kws.iter_mut().find(|(ek, _)| ek == k) {
            slot.1 = v.clone();
        } else {
            u_kws.push(((*k).to_owned(), v.clone()));
        }
    }
    u_kws.sort_by(|a, b| a.0.cmp(&b.0));
    if !u_attrs.is_empty() || !u_kws.is_empty() {
        out.push_str("-u");
        for a in u_attrs {
            out.push('-');
            out.push_str(a);
        }
        for (k, v) in u_kws {
            out.push('-');
            out.push_str(&k);
            if !v.is_empty() && v != "true" {
                out.push('-');
                out.push_str(&v);
            }
        }
    }
    for ext in other_exts {
        out.push('-');
        out.push_str(&ext);
    }
    out
}

/// The parts of a canonical base locale name (without singleton extensions).
struct Parts<'a> {
    language: &'a str,
    script: Option<&'a str>,
    region: Option<&'a str>,
    variants: Vec<&'a str>,
}

impl<'a> Parts<'a> {
    fn of(tag: &'a str) -> Parts<'a> {
        let base = base_locale_of(tag);
        let mut parts = base.split('-').peekable();
        let language = parts.next().unwrap_or(base);
        let script = parts.next_if(|part| is_script(part));
        let region = parts.next_if(|part| is_region(part));
        let variants = parts.collect();
        Parts { language, script, region, variants }
    }
}

/// The tag of `this`, for the property or method `name`.
fn own_tag<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args, name: &str) -> Out<'s> {
    tag_of(cx, args.this())?.ok_or_else(|| wrong_receiver(cx, args.this(), &format!("Intl.Locale.prototype.{name}")))
}

fn tag_text<S: Store>(cx: &Scope<'_, S>, args: &Args, name: &str) -> Result<String, Halt> {
    let scope = cx.child();
    Ok(String::from_utf16_lossy(&scope.units(own_tag(&scope, args, name)?)))
}

fn maybe<'s, S: Store>(cx: &'s Scope<'_, S>, text: Option<&str>) -> Out<'s> {
    text.map_or_else(|| Ok(cx.undefined()), |text| cx.string(text))
}

fn to_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    own_tag(cx, &args, "toString")
}

fn base_name<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let text = tag_text(cx, &args, "baseName")?;
    cx.string(base_locale_of(&text))
}

fn language<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    cx.string(Parts::of(&tag_text(cx, &args, "language")?).language)
}

fn script<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    maybe(cx, Parts::of(&tag_text(cx, &args, "script")?).script)
}

fn region<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    maybe(cx, Parts::of(&tag_text(cx, &args, "region")?).region)
}

fn u_keyword(tag: &str, key: &str) -> Option<String> {
    let (_, _, kws, _) = split_extensions(tag);
    kws.into_iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

fn ext_getter<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, prop: &str, key: &str) -> Out<'s> {
    let tag = tag_text(cx, args, prop)?;
    match u_keyword(&tag, key) {
        Some(v) if !v.is_empty() => cx.string(&v),
        _ => Ok(cx.undefined()),
    }
}

fn calendar<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { ext_getter(cx, &args, "calendar", "ca") }
fn case_first<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let tag = tag_text(cx, &args, "caseFirst")?;
    match u_keyword(&tag, "kf").as_deref() {
        Some(v @ ("upper" | "lower" | "false")) => cx.string(v),
        _ => Ok(cx.undefined()),
    }
}
fn collation<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { ext_getter(cx, &args, "collation", "co") }
fn first_day_of_week<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { ext_getter(cx, &args, "firstDayOfWeek", "fw") }
fn hour_cycle<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let tag = tag_text(cx, &args, "hourCycle")?;
    match u_keyword(&tag, "hc").as_deref() {
        Some(v @ ("h11" | "h12" | "h23" | "h24")) => cx.string(v),
        _ => Ok(cx.undefined()),
    }
}
fn numbering_system<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { ext_getter(cx, &args, "numberingSystem", "nu") }

fn numeric<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let tag = tag_text(cx, &args, "numeric")?;
    let val = matches!(u_keyword(&tag, "kn").as_deref(), Some("" | "true"));
    Ok(cx.boolean(val))
}

/// A new object with the tag of `this` in the form `form`.
fn changed<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, name: &str, form: TagForm) -> Out<'s> {
    let tag = retag(cx, form, &tag_text(cx, args, name)?)?;
    let made = cx.object_with(cx.at(PROTO), Class::Locale, SLOTS)?;
    cx.set_slot(made, TAG, cx.string(&tag)?);
    Ok(made)
}

fn maximize<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    changed(cx, &args, "maximize", TagForm::Likely)
}

fn minimize<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    changed(cx, &args, "minimize", TagForm::Short)
}

/// Chrome 148's region list uses legacy names for Indianapolis and Louisville.
const US_ZONES: &[&str] = &[
    "America/Adak",
    "America/Anchorage",
    "America/Boise",
    "America/Chicago",
    "America/Denver",
    "America/Detroit",
    "America/Indiana/Knox",
    "America/Indiana/Marengo",
    "America/Indiana/Petersburg",
    "America/Indiana/Tell_City",
    "America/Indiana/Vevay",
    "America/Indiana/Vincennes",
    "America/Indiana/Winamac",
    "America/Indianapolis",
    "America/Juneau",
    "America/Kentucky/Monticello",
    "America/Los_Angeles",
    "America/Louisville",
    "America/Menominee",
    "America/Metlakatla",
    "America/New_York",
    "America/Nome",
    "America/North_Dakota/Beulah",
    "America/North_Dakota/Center",
    "America/North_Dakota/New_Salem",
    "America/Phoenix",
    "America/Sitka",
    "America/Yakutat",
    "Pacific/Honolulu",
];

fn info<'s, S: Store, const I: usize>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let name = [
        "getCalendars", "getCollations", "getHourCycles", "getNumberingSystems",
        "getTimeZones", "getTextInfo", "getWeekInfo",
    ][I];
    let tag = tag_text(cx, &args, name)?;
    let parts = Parts::of(&tag);
    let region = parts.region;
    match I {
        0 => {
            if let Some(ca) = u_keyword(&tag, "ca").filter(|s| !s.is_empty()) {
                super::array_of(cx, [ca])
            } else {
                super::array_of(cx, ["gregory"])
            }
        }
        1 => {
            if let Some(co) = u_keyword(&tag, "co").filter(|s| !s.is_empty()) {
                super::array_of(cx, [co])
            } else {
                super::array_of(cx, ["emoji", "eor"])
            }
        }
        2 => {
            if let Some(hc) = u_keyword(&tag, "hc").filter(|s| matches!(s.as_str(), "h11" | "h12" | "h23" | "h24")) {
                super::array_of(cx, [hc])
            } else if matches!(region, None | Some("US" | "CA" | "AU" | "NZ" | "PH" | "CO" | "EG" | "IN" | "PK" | "SA"))
                && (region.is_some() || parts.language == "en")
            {
                super::array_of(cx, ["h12"])
            } else {
                super::array_of(cx, ["h23"])
            }
        }
        3 => {
            if let Some(nu) = u_keyword(&tag, "nu").filter(|s| !s.is_empty()) {
                super::array_of(cx, [nu])
            } else {
                super::array_of(cx, ["latn"])
            }
        }
        4 => match region {
            Some("US") => super::array_of(cx, US_ZONES),
            Some("GB") => super::array_of(cx, ["Europe/London"]),
            Some("DE") => super::array_of(cx, ["Europe/Berlin", "Europe/Busingen"]),
            Some("FR") => super::array_of(cx, ["Europe/Paris"]),
            Some("JP") => super::array_of(cx, ["Asia/Tokyo"]),
            Some("CN") => super::array_of(cx, ["Asia/Shanghai", "Asia/Urumqi"]),
            Some("CA") => super::array_of(cx, ["America/Toronto", "America/Vancouver"]),
            Some("AU") => super::array_of(cx, ["Australia/Sydney", "Australia/Melbourne", "Australia/Perth"]),
            Some(_) => super::array_of(cx, ["UTC"]),
            None => Ok(cx.undefined()),
        },
        5 => {
            let rtl = matches!(parts.script, Some("Arab" | "Hebr" | "Thaa" | "Syrc" | "Nkoo"))
                || (parts.script.is_none() && matches!(parts.language, "ar" | "he" | "fa" | "ur" | "ps" | "sd" | "ug" | "yi" | "dv"));
            let result = cx.object()?;
            cx.create(result, cx.key("direction")?, cx.string(if rtl { "rtl" } else { "ltr" })?)?;
            Ok(result)
        }
        _ => {
            let first_day = match u_keyword(&tag, "fw").as_deref() {
                Some("mon") => 1,
                Some("tue") => 2,
                Some("wed") => 3,
                Some("thu") => 4,
                Some("fri") => 5,
                Some("sat") => 6,
                Some("sun") => 7,
                _ if matches!(region, Some("EG" | "SA" | "AE" | "BH" | "IQ" | "JO" | "KW" | "LY" | "OM" | "QA" | "SY" | "YE")) => 6,
                _ if matches!(region, None | Some("US" | "CA" | "JP" | "BR" | "IL" | "MX" | "PH" | "TW" | "KR" | "ZA"))
                    && (region.is_some() || parts.language == "en") => 7,
                _ => 1,
            };
            let (w0, w1) = if matches!(region, Some("IL" | "EG" | "SA" | "AE" | "BH" | "IQ" | "JO" | "KW" | "LY" | "OM" | "QA" | "SY" | "YE")) {
                (5, 6)
            } else {
                (6, 7)
            };
            let result = cx.object()?;
            let weekend = cx.array()?;
            cx.create(weekend, Key::Index(0), cx.int(w0))?;
            cx.create(weekend, Key::Index(1), cx.int(w1))?;
            cx.create(result, cx.key("firstDay")?, cx.int(first_day))?;
            cx.create(result, cx.key("weekend")?, weekend)?;
            Ok(result)
        }
    }
}
