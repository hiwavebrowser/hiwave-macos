//! `RegExp` and `RegExp.prototype`: the constructor, what an object says of itself, `exec` and `test`. The matching is in
//! [`run`], and the symbol methods (`match`, `matchAll`, `replace`, `search`, `split`) are in [`symbol`].
mod last;
mod plain;
mod run;
mod symbol;

use crate::iterator::wrong_receiver;
use crate::map::species;
use crate::message::{tell, Part};
use crate::object::refused_assignment;
use crate::string::text::work;
use crate::{built, constructor, kept, link, members, proto_from, Out};
pub(crate) use symbol::by_pattern;
use sg_regexp::{Flags, Refused};
use sg_vm::{is_space, names, Args, Attrs, Class, ErrorKind, Halt, Key, Local, NativeFn, Scope, Store};

/// The slots of the object.
const SOURCE: u8 = 0;
const FLAGS: u8 = 1;
/// The number of its compiled program among those that are kept, `undefined` before the first match.
const PROGRAM: u8 = 2;

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    cx.attach(run::Programs::default())?;
    let proto = cx.object()?;
    cx.keep(kept::REGEXP, proto);
    let regexp = constructor(&cx, "RegExp", 2, construct::<S>, proto, &[])?;
    cx.keep(kept::REGEXP_CONSTRUCTOR, regexp);
    last::install(&cx, regexp)?;
    members(&cx, regexp, &[built("escape", 1, escape::<S>)])?;
    species(&cx, regexp)?;
    link(&cx, proto, regexp)?;
    members(&cx, proto, &[built("exec", 1, run::exec::<S>)])?;
    cx.keep(kept::REGEXP_EXEC, cx.get(proto, names::EXEC)?);
    let getters: [(&str, NativeFn<S>); 10] = [
        ("dotAll", flag::<S, b's'>),
        ("flags", flags::<S>),
        ("global", flag::<S, b'g'>),
        ("hasIndices", flag::<S, b'd'>),
        ("ignoreCase", flag::<S, b'i'>),
        ("multiline", flag::<S, b'm'>),
        ("source", source::<S>),
        ("sticky", flag::<S, b'y'>),
        ("unicode", flag::<S, b'u'>),
        ("unicodeSets", flag::<S, b'v'>),
    ];
    for (name, getter) in getters {
        let each = cx.child();
        let getter = each.function(&format!("get {name}"), 0, getter)?;
        each.define_accessor(proto, each.key(name)?, getter, each.undefined(), Attrs::CONFIGURABLE)?;
    }
    let methods = [built("compile", 2, compile::<S>), built("toString", 0, to_string::<S>), built("test", 1, run::test::<S>)];
    members(&cx, proto, &methods)?;
    symbol::install(&cx, proto)?;
    plain::install(&cx, proto, regexp)
}

fn is_ours<S: Store>(cx: &Scope<'_, S>, value: Local) -> bool {
    cx.is_object(value) && cx.class(value) == Class::RegExp
}

/// `IsRegExp`.
pub(crate) fn is_regexp<S: Store>(cx: &Scope<'_, S>, value: Local) -> Result<bool, Halt> {
    let scope = cx.child();
    if !scope.is_object(value) {
        return Ok(false);
    }
    let says = scope.get(value, Key::MATCH)?;
    Ok(if scope.is_undefined(says) { is_ours(&scope, value) } else { scope.to_boolean(says) })
}

fn flags_of<S: Store>(cx: &Scope<'_, S>, regexp: Local) -> Result<Flags, Halt> {
    let scope = cx.child();
    let bits = scope.to_int32(scope.slot(regexp, FLAGS)?)?;
    u8::try_from(bits).ok().and_then(Flags::from_bits).ok_or(Halt::Unsupported("these flags of a regular expression"))
}

// ---- making one ----

fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (pattern, flags) = (args.get(0), args.get(1));
    let says = is_regexp(cx, pattern)?;
    if args.new_target().is_none() && says && cx.is_undefined(flags) {
        let maker = cx.get(pattern, names::CONSTRUCTOR)?;
        if cx.same(maker, args.callee()) {
            return Ok(pattern);
        }
    }
    let mut given = flags;
    let text = if is_ours(cx, pattern) {
        if cx.is_undefined(flags) {
            given = letters(cx, flags_of(cx, pattern)?)?;
        }
        cx.slot(pattern, SOURCE)?
    } else if says {
        let text = cx.get(pattern, names::SOURCE)?;
        if cx.is_undefined(flags) {
            given = cx.get(pattern, names::FLAGS)?;
        }
        text
    } else {
        pattern
    };
    let proto = proto_from(cx, &args, kept::REGEXP)?;
    let (text, flags) = checked(cx, text, given)?;
    cx.regexp(proto, text, flags.bits())
}

/// A pattern and flags as a program gives them, made strings and found to be a regular expression.
pub(super) fn checked<'s, S: Store>(cx: &'s Scope<'_, S>, pattern: Local<'s>, flags: Local<'s>) -> Result<(Local<'s>, Flags), Halt> {
    let or_empty = |value: Local<'s>| if cx.is_undefined(value) { cx.key_value(names::EMPTY) } else { cx.to_string(value) };
    let (source, flags) = (or_empty(pattern)?, or_empty(flags)?);
    let given = cx.units(flags);
    let Some(flags) = Flags::parse(&given) else {
        let parts = [Part::Text("Invalid flags supplied to RegExp constructor '"), Part::Units(&given), Part::Text("'")];
        return Err(tell(cx, ErrorKind::Syntax, &parts));
    };
    match run::check(cx, source, flags)? {
        Ok(()) => Ok((source, flags)),
        Err(Refused::NotBuilt) => Err(Halt::Unsupported("this regular expression")),
        Err(Refused::Syntax(wrong)) => {
            let letters: String = flags.letters().collect();
            let after = format!("/{letters}: {wrong}");
            let units = cx.units(source);
            let parts = [Part::Text("Invalid regular expression: /"), Part::Units(&units), Part::Text(&after)];
            Err(tell(cx, ErrorKind::Syntax, &parts))
        }
    }
}

/// `compile`: the same object, another regular expression.
fn compile<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (this, pattern, flags) = (args.this(), args.get(0), args.get(1));
    if !is_ours(cx, this) {
        return Err(wrong_receiver(cx, this, "RegExp.prototype.compile"));
    }
    let (source, flags) = if is_ours(cx, pattern) {
        if !cx.is_undefined(flags) {
            return Err(cx.type_error("Cannot supply flags when constructing one RegExp from another"));
        }
        (cx.slot(pattern, SOURCE)?, flags_of(cx, pattern)?)
    } else {
        checked(cx, pattern, flags)?
    };
    cx.set_slot(this, SOURCE, source);
    cx.set_slot(this, FLAGS, cx.int(flags.bits().into()));
    cx.set_slot(this, PROGRAM, cx.undefined());
    set_last(cx, this, 0)?;
    Ok(this)
}

/// `Set(regexp, "lastIndex", value, true)`.
pub(super) fn set_last_value<S: Store>(cx: &Scope<'_, S>, regexp: Local, value: Local) -> Result<(), Halt> {
    let scope = cx.child();
    if scope.set_as(regexp, names::LAST_INDEX, value, regexp)? {
        Ok(())
    } else {
        Err(refused_assignment(&scope, regexp, names::LAST_INDEX, false))
    }
}

/// `Set(regexp, "lastIndex", to, true)`.
pub(super) fn set_last<S: Store>(cx: &Scope<'_, S>, regexp: Local, to: u64) -> Result<(), Halt> {
    let scope = cx.child();
    set_last_value(&scope, regexp, scope.number(to as f64))
}

// ---- what it says of itself ----

fn not_a_regexp<S: Store>(cx: &Scope<'_, S>, name: &str) -> Halt {
    cx.type_error(&format!("RegExp.prototype.{name} getter called on non-RegExp object"))
}

fn flag<'s, S: Store, const LETTER: u8>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let this = args.this();
    if is_ours(cx, this) {
        return Ok(cx.boolean(flags_of(cx, this)?.has(LETTER)));
    }
    if cx.same(this, cx.at(kept::REGEXP)) {
        return Ok(cx.undefined());
    }
    Err(not_a_regexp(cx, ASKED.iter().find(|(letter, _)| *letter == LETTER).map_or("", |(_, name)| name)))
}

/// The flags with their names, in the order `flags` asks for them: Chrome's, where the specification has `unicodeSets`
/// before `sticky`.
const ASKED: [(u8, &str); 8] = [
    (b'd', "hasIndices"),
    (b'g', "global"),
    (b'i', "ignoreCase"),
    (b'm', "multiline"),
    (b's', "dotAll"),
    (b'u', "unicode"),
    (b'y', "sticky"),
    (b'v', "unicodeSets"),
];

fn flags<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let this = args.this();
    if !cx.is_object(this) {
        let parts = [Part::Text("RegExp.prototype.flags getter called on non-object "), Part::Value(this)];
        return Err(tell(cx, ErrorKind::Type, &parts));
    }
    let mut there = [0u8; 8];
    let mut len = 0usize;
    for (letter, name) in ASKED {
        let each = cx.child();
        if each.to_boolean(each.get_named(this, name)?) {
            there[len] = letter;
            len += 1;
        }
    }
    // They are shown by the alphabet.
    there[..len].sort_unstable();
    let s = std::str::from_utf8(&there[..len]).expect("ASCII regexp flags");
    cx.string(s)
}

fn letters<'s, S: Store>(cx: &'s Scope<'_, S>, flags: Flags) -> Out<'s> {
    cx.string(&flags.letters().collect::<String>())
}

fn source<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let this = args.this();
    if cx.same(this, cx.at(kept::REGEXP)) {
        return cx.string("(?:)");
    }
    if !is_ours(cx, this) {
        return Err(not_a_regexp(cx, "source"));
    }
    let text = cx.slot(this, SOURCE)?;
    let units = cx.units(text);
    if units.is_empty() {
        return cx.string("(?:)");
    }
    cx.charge(work(units.len()))?;
    match as_literal(&units) {
        Some(units) => cx.string_units(&units),
        None => Ok(text),
    }
}

/// `EscapeRegExpPattern`: the pattern so that it can stand between two `/`. `None` if it can as it is.
fn as_literal(pattern: &[u16]) -> Option<Vec<u16>> {
    let special = |unit: u16| matches!(unit, 0x2F | 0x0A | 0x0D | 0x2028 | 0x2029);
    if !pattern.iter().any(|&unit| special(unit)) {
        return None;
    }
    let mut out = Vec::with_capacity(pattern.len() + 8);
    let (mut escaped, mut in_class) = (false, false);
    for &unit in pattern {
        let line_end = match unit {
            0x0A => "n",
            0x0D => "r",
            0x2028 => "u2028",
            0x2029 => "u2029",
            _ => "",
        };
        if !line_end.is_empty() {
            // One that a `\` stands before already has it.
            if !escaped {
                out.push(u16::from(b'\\'));
            }
            out.extend(line_end.encode_utf16());
            escaped = false;
            continue;
        }
        if escaped {
            escaped = false;
        } else {
            match u8::try_from(unit) {
                Ok(b'\\') => escaped = true,
                Ok(b'[') => in_class = true,
                Ok(b']') => in_class = false,
                Ok(b'/') if !in_class => out.push(u16::from(b'\\')),
                _ => {}
            }
        }
        out.push(unit);
    }
    Some(out)
}

fn to_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let this = args.this();
    if !cx.is_object(this) {
        return Err(wrong_receiver(cx, this, "RegExp.prototype.toString"));
    }
    let source = cx.to_string(cx.get(this, names::SOURCE)?)?;
    let flags = cx.to_string(cx.get(this, names::FLAGS)?)?;
    let mut text = vec![u16::from(b'/')];
    text.extend(cx.units(source));
    text.push(u16::from(b'/'));
    text.extend(cx.units(flags));
    cx.charge(work(text.len()))?;
    if text.len() > sg_vm::MAX_STRING_LENGTH {
        return Err(cx.range_error("Invalid string length"));
    }
    cx.string_units(&text)
}

// ---- escape ----

/// `RegExp.escape`: a text as the pattern that matches it and nothing else, wherever it is put.
fn escape<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let text = args.get(0);
    if !cx.is_string(text) {
        return Err(cx.type_error("input argument must be a string"));
    }
    let units = cx.units(text);
    cx.charge(work(units.len()))?;
    let mut out = Vec::with_capacity(units.len() + 8);
    for (at, c) in char::decode_utf16(units.iter().copied()).enumerate() {
        match c {
            // The first could go on with an escape that stands before it.
            Ok(c) if at == 0 && c.is_ascii_alphanumeric() => out.extend(numbered(c as u16)),
            Ok(c) => escape_one(c, &mut out),
            Err(lone) => out.extend(numbered(lone.unpaired_surrogate())),
        }
    }
    if out.len() > sg_vm::MAX_STRING_LENGTH {
        return Err(cx.range_error("Invalid string length"));
    }
    cx.string_units(&out)
}

fn numbered(unit: u16) -> Vec<u16> {
    let text = if unit < 0x100 { format!("\\x{unit:02x}") } else { format!("\\u{unit:04x}") };
    text.encode_utf16().collect()
}

fn escape_one(c: char, out: &mut Vec<u16>) {
    let named = match c {
        '^' | '$' | '\\' | '.' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|' | '/' => c,
        '\t' => 't',
        '\n' => 'n',
        '\u{B}' => 'v',
        '\u{C}' => 'f',
        '\r' => 'r',
        // The rest of ASCII's marks but `_`, and white space.
        _ if (c.is_ascii_punctuation() && c != '_') || is_space(c) => {
            return out.extend(numbered(c as u16));
        }
        _ => return out.extend(c.encode_utf16(&mut [0; 2]).iter()),
    };
    out.extend([u16::from(b'\\'), named as u16]);
}
