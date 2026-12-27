//! `Intl.Locale` for tags of a language, a script and a region. A calendar, a numbering system and the other extensions
//! stop the program, so an object of the class never has any, and what tells of them is always `undefined`.
use super::{is_language, is_region, is_script, retag, Options, Tag, OTHER_TAG};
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
    let tag = match Tag::read(&units) {
        Tag::Simple(tag) => tag,
        Tag::Wrong => return Err(cx.range_error(WRONG)),
        Tag::Other => return Err(OTHER_TAG),
    };
    let tag = retag(cx, TagForm::Canonical, &tag)?;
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
    for name in ["calendar", "collation", "firstDayOfWeek", "hourCycle", "caseFirst", "numeric", "numberingSystem"] {
        if !cx.is_undefined(options.get(name)?) {
            return Err(Halt::Unsupported("a locale with a calendar, an hour cycle or the like"));
        }
    }
    let tag = if new.iter().all(Option::is_none) {
        tag
    } else {
        let parts = Parts::of(&tag);
        let old = [Some(parts.language), parts.script, parts.region];
        let mut all = String::with_capacity(17);
        for part in new.iter().zip(old).filter_map(|(new, old)| new.as_deref().or(old)) {
            if !all.is_empty() {
                all.push('-');
            }
            all.push_str(part);
        }
        retag(cx, TagForm::Canonical, &all)?
    };
    cx.set_slot(made, TAG, cx.string(&tag)?);
    Ok(made)
}

/// The parts of a canonical tag.
struct Parts<'a> {
    language: &'a str,
    script: Option<&'a str>,
    region: Option<&'a str>,
}

impl<'a> Parts<'a> {
    fn of(tag: &'a str) -> Parts<'a> {
        let mut parts = tag.split('-').peekable();
        let language = parts.next().unwrap_or(tag);
        let script = parts.next_if(|part| is_script(part));
        Parts { language, script, region: parts.next() }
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
    own_tag(cx, &args, "baseName")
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

/// The getters for what only an extension of the tag could give.
macro_rules! without {
    ($($name:ident: $asked:literal;)*) => {$(
        fn $name<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
            own_tag(cx, &args, $asked).map(|_| cx.undefined())
        }
    )*};
}

without! {
    calendar: "calendar";
    case_first: "caseFirst";
    collation: "collation";
    first_day_of_week: "firstDayOfWeek";
    hour_cycle: "hourCycle";
    numbering_system: "numberingSystem";
}

fn numeric<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    own_tag(cx, &args, "numeric").map(|_| cx.boolean(false))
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
    let tag = cx.units(own_tag(cx, &args, name)?);
    let us = if tag.iter().copied().eq("en-US".encode_utf16()) || tag.iter().copied().eq("en-Latn-US".encode_utf16()) {
        true
    } else if tag.iter().copied().eq("en".encode_utf16()) || tag.iter().copied().eq("en-Latn".encode_utf16()) {
        false
    } else {
        return Err(Halt::Unsupported("locale information outside US English"));
    };
    match I {
        0 => super::array_of(cx, ["gregory"]),
        1 => super::array_of(cx, ["emoji", "eor"]),
        2 => super::array_of(cx, ["h12"]),
        3 => super::array_of(cx, ["latn"]),
        4 if us => super::array_of(cx, US_ZONES),
        4 => Ok(cx.undefined()),
        5 => {
            let result = cx.object()?;
            cx.create(result, cx.key("direction")?, cx.string("ltr")?)?;
            Ok(result)
        }
        _ => {
            let result = cx.object()?;
            let weekend = cx.array()?;
            cx.create(weekend, Key::Index(0), cx.int(6))?;
            cx.create(weekend, Key::Index(1), cx.int(7))?;
            cx.create(result, cx.key("firstDay")?, cx.int(7))?;
            cx.create(result, cx.key("weekend")?, weekend)?;
            Ok(result)
        }
    }
}
