//! `JSON.stringify` for any value, and what both of its ways write with.
use super::plain::{plain, Left, Reading};
use super::{enumerable, push, register, too_deep, Keys, Level, Open, CHUNK, MAX_LENGTH, NEAR, RAW_JSON, STRINGIFY_DEPTH, UNITS_PER_CHARGE};
use crate::message::{in_our_words, maker_name, refuse, unworded};
use crate::{element, kept, length_of, Out};
use sg_vm::{intrinsic, names, with_number_text, Args, Attrs, Class, ErrorKind, Halt, Key, Kind, Local, Scope, Store, Word};
use std::collections::HashSet;
use std::rc::Rc;

pub(super) fn stringify<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    write::<true, S>(cx, args.get(0), args.get(1), args.get(2), MAX_LENGTH)
}

pub(super) fn is_raw_json<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(cx.boolean(is_object_of(cx, args.get(0), Class::RawJson)))
}

/// `JSON.stringify`. `FAST` is how it is always called; without it the general way is taken at once. A text longer than
/// `limit` is an error; only a test gives another limit than [`MAX_LENGTH`].
pub(super) fn write<'s, const FAST: bool, S: Store>(cx: &'s Scope<'_, S>, value: Local, replacer: Local, space: Local, limit: usize) -> Out<'s> {
    let call = cx.is_callable(replacer);
    let list = if !call && cx.is_array(replacer)? { Some(property_list(cx, replacer)?) } else { None };
    let gap = gap(cx, space)?;
    let to_json = cx.key("toJSON")?;
    if FAST && !call && list.is_none() && gap.is_none() {
        match plain(&Reading::new(cx), cx.peek(value), to_json, limit) {
            Ok(Some(text)) => return cx.string_units(&text),
            Ok(None) => return Ok(cx.undefined()),
            Err(Left::Halted(halt)) => return Err(halt),
            Err(Left::NotPlain) => {}
        }
    }
    let holder = cx.object()?;
    cx.define(holder, names::EMPTY, value, Attrs::DATA)?;
    let replacer = call.then_some(replacer);
    let (register, open, raw) = (register(cx)?, Open::new(NEAR), cx.key(RAW_JSON)?);
    let writer = Writer { cx, holder, value: register, open, replacer, list, gap, to_json, raw, limit, levels: Vec::new(), out: Vec::new(), overflow: false };
    match writer.write()? {
        Some(text) => cx.string_units(&text),
        None => Ok(cx.undefined()),
    }
}

/// Whether `value` is an object of `class`.
fn is_object_of<S: Store>(cx: &Scope<'_, S>, value: Local, class: Class) -> bool {
    cx.is_object(value) && cx.class(value) == class
}

/// The names a replacer that is a list lets through.
fn property_list<S: Store>(cx: &Scope<'_, S>, list: Local) -> Result<Rc<[Key]>, Halt> {
    let (mut keys, mut have) = (Vec::new(), HashSet::new());
    for i in 0..length_of(cx, list)? {
        cx.charge(1)?;
        let each = cx.child();
        let name = each.get(list, element(&each, i)?)?;
        let counts = match each.kind(name) {
            Kind::String | Kind::Int32 | Kind::Double => true,
            Kind::Object => matches!(each.class(name), Class::Number | Class::String),
            _ => false,
        };
        if counts {
            let key = each.to_key(each.to_string(name)?)?;
            if have.insert(key) {
                keys.push(key);
            }
        }
    }
    Ok(keys.into())
}

/// The indent one level adds, or `None` for a text on one line. In V8 a number between 0 and 1 is an indent of
/// nothing, and the lines break.
fn gap<S: Store>(outer: &Scope<'_, S>, space: Local) -> Result<Option<Vec<u16>>, Halt> {
    let cx = outer.child();
    let number = is_object_of(&cx, space, Class::Number) || matches!(cx.kind(space), Kind::Int32 | Kind::Double);
    if number {
        let n = cx.to_number(space)?;
        return Ok((n > 0.0).then(|| vec![u16::from(b' '); n.min(10.0) as usize]));
    }
    if cx.is_string(space) || is_object_of(&cx, space, Class::String) {
        let mut units = cx.to_units(space)?;
        units.truncate(10);
        return Ok(Some(units).filter(|units| !units.is_empty()));
    }
    Ok(None)
}

/// Writes `units` as a JSON string. A surrogate without its other half is written as an escape. `charge` takes the
/// cost of what was passed over. Once `out` is longer than `limit` the rest is left out: the caller looks at the length
/// before it uses the text.
pub(super) fn quote(out: &mut Vec<u16>, units: &[u16], limit: usize, charge: impl Fn(u32) -> Result<(), Halt>) -> Result<(), Halt> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out.push(u16::from(b'"'));
    if out.len().saturating_add(units.len()).saturating_add(1) > limit {
        // Reserve one extra slot past `limit` so the caller detects overflow without allocating `units`.
        out.resize(limit + 1, b'"' as u16);
        return Ok(());
    }
    let mut at = 0;
    while at < units.len() && out.len() <= limit {
        let part = &units[at..units.len().min(at + CHUNK)];
        let run = part.iter().position(|u| *u < 32 || *u == 34 || *u == 92 || (0xD800..0xE000).contains(u)).unwrap_or(part.len());
        out.extend_from_slice(&part[..run]);
        at += run;
        charge((run / UNITS_PER_CHARGE) as u32 + 1)?;
        if run == part.len() {
            continue;
        }
        let unit = units[at];
        at += 1;
        let short = match unit {
            8 => b'b',
            9 => b't',
            10 => b'n',
            12 => b'f',
            13 => b'r',
            34 => b'"',
            92 => b'\\',
            0xD800..=0xDBFF if units.get(at).is_some_and(|low| (0xDC00..0xE000).contains(low)) => {
                out.extend([unit, units[at]]);
                at += 1;
                continue;
            }
            _ => {
                let u = unit as usize;
                out.extend([
                    b'\\' as u16,
                    b'u' as u16,
                    u16::from(HEX[(u >> 12) & 0xF]),
                    u16::from(HEX[(u >> 8) & 0xF]),
                    u16::from(HEX[(u >> 4) & 0xF]),
                    u16::from(HEX[u & 0xF]),
                ]);
                continue;
            }
        };
        out.extend([92, u16::from(short)]);
    }
    out.push(u16::from(b'"'));
    Ok(())
}

/// Writes a number: what is not finite is `null`.
pub(super) fn write_number(out: &mut Vec<u16>, d: f64) {
    if d.is_finite() {
        with_number_text(d, |text| out.extend(text.iter().map(|c| u16::from(*c))));
    } else {
        push(out, "null");
    }
}

/// Writes a property's name.
pub(super) fn write_key<S: Store>(out: &mut Vec<u16>, store: &S, key: Key, limit: usize, charge: impl Fn(u32) -> Result<(), Halt>) -> Result<(), Halt> {
    match key {
        Key::Index(i) => {
            push(out, &format!("\"{i}\""));
            Ok(())
        }
        Key::Name(atom) => store.with_string(store.atom(atom), |units| quote(out, units, limit, charge)),
        Key::Symbol(_) | Key::Private(_) => Err(Halt::Unsupported("a key that is not a string")),
    }
}

/// `SerializeJSONProperty` and what it calls, for any value: every getter, `toJSON` and replacer runs where the
/// language says.
struct Writer<'a, 'v, S: Store> {
    cx: &'a Scope<'v, S>,
    /// What has the property at hand, and the property's value.
    holder: Local<'a>,
    value: Local<'a>,
    /// The holders of the containers under way: the first is the object round the whole value.
    open: Open<'a>,
    replacer: Option<Local<'a>>,
    list: Option<Rc<[Key]>>,
    gap: Option<Vec<u16>>,
    to_json: Key,
    raw: Key,
    limit: usize,
    /// The containers under way, and whether anything was written into each.
    levels: Vec<(Level, bool)>,
    out: Vec<u16>,
    overflow: bool,
}

impl<S: Store> Writer<'_, '_, S> {
    fn note_overflow(&mut self) {
        if self.out.len() > self.limit {
            self.overflow = true;
            self.out.clear();
        }
    }

    fn write(mut self) -> Result<Option<Vec<u16>>, Halt> {
        if !self.property(names::EMPTY)? {
            return Ok(None);
        }
        self.note_overflow();
        while let Some((level, wrote)) = self.levels.last_mut() {
            if let Some(key) = level.next(self.cx)? {
                let array = matches!(level.keys, Keys::Below(_));
                if !self.property(key)? && array {
                    self.begin(key)?;
                    if !self.overflow {
                        push(&mut self.out, "null");
                    }
                }
                self.note_overflow();
                continue;
            }
            let (wrote, array) = (*wrote, matches!(level.keys, Keys::Below(_)));
            self.levels.pop();
            if !self.overflow {
                if wrote {
                    self.line();
                }
                self.out.push(u16::from(if array { b']' } else { b'}' }));
                self.note_overflow();
            }
            self.open.take(self.cx, self.levels.len(), self.holder)?;
        }
        if self.overflow || self.out.len() > self.limit {
            return Err(self.cx.range_error("Invalid string length"));
        }
        Ok(Some(self.out))
    }

    /// A new line at the depth of what is open, when there is an indent.
    fn line(&mut self) {
        if let Some(gap) = &self.gap {
            self.out.push(10);
            for _ in 0..self.levels.len() {
                self.out.extend_from_slice(gap);
            }
        }
    }

    /// What comes before the value of `key`: the comma, the line and an object's name.
    fn begin(&mut self, key: Key) -> Result<(), Halt> {
        let Some((level, wrote)) = self.levels.last_mut() else { return Ok(()) };
        let array = matches!(level.keys, Keys::Below(_));
        if std::mem::replace(wrote, true) {
            self.out.push(u16::from(b','));
        }
        self.line();
        if !array {
            write_key(&mut self.out, self.cx.store(), key, self.limit, |n| self.cx.charge(n))?;
            push(&mut self.out, if self.gap.is_none() { ":" } else { ": " });
        }
        // An indent is written again on every line.
        self.cx.charge((self.levels.len() * self.gap.as_ref().map_or(0, Vec::len) / UNITS_PER_CHARGE) as u32)
    }

    /// Writes the property `key` of the holder, or opens it when it is a container. `false` when its value has no
    /// text, and nothing was written.
    fn property(&mut self, key: Key) -> Result<bool, Halt> {
        self.cx.charge(1)?;
        let each = self.cx.child();
        let value = self.value;
        self.cx.assign(value, each.get(self.holder, key)?);
        if matches!(each.kind(value), Kind::Object | Kind::BigInt) {
            let to_json = each.get(value, self.to_json)?;
            if each.is_callable(to_json) {
                self.cx.assign(value, each.call(to_json, value, &[each.key_value(key)?])?);
            }
        }
        if let Some(replacer) = self.replacer {
            self.cx.assign(value, each.call(replacer, self.holder, &[each.key_value(key)?, value])?);
        }
        if each.is_object(value) {
            match each.class(value) {
                Class::Number => self.cx.assign(value, each.number(each.to_number(value)?)),
                Class::String => self.cx.assign(value, each.to_string(value)?),
                Class::Boolean | Class::BigInt => self.cx.assign(value, each.slot(value, 0)?),
                _ => {}
            }
        }
        let kind = each.kind(value);
        if matches!(kind, Kind::Undefined | Kind::Hole | Kind::Symbol) || each.is_callable(value) {
            return Ok(false);
        }
        if kind == Kind::BigInt {
            return Err(each.type_error("Do not know how to serialize a BigInt"));
        }
        self.begin(key)?;
        match kind {
            // Its text, as it is. The property is frozen, so it is still the one it was made with.
            Kind::Object if each.class(value) == Class::RawJson => {
                if !self.overflow {
                    let store = self.cx.store();
                    let text = store.own(each.peek(value), self.raw).ok_or(Halt::Unsupported("raw JSON without a text"))?;
                    store.with_string(text.value, |units| {
                        self.out.extend_from_slice(units);
                        self.cx.charge((units.len() / UNITS_PER_CHARGE) as u32)
                    })?;
                }
            }
            Kind::Object => {
                drop(each);
                self.enter(key)?;
            }
            Kind::String => {
                if !self.overflow {
                    let store = self.cx.store();
                    store.with_string(each.peek(value), |units| quote(&mut self.out, units, self.limit, |n| self.cx.charge(n)))?;
                }
            }
            Kind::Bool => {
                if !self.overflow {
                    push(&mut self.out, if each.to_boolean(value) { "true" } else { "false" });
                }
            }
            Kind::Null => {
                if !self.overflow {
                    push(&mut self.out, "null");
                }
            }
            _ => {
                let n = each.to_number(value)?;
                if !self.overflow {
                    write_number(&mut self.out, n);
                }
            }
        }
        Ok(true)
    }

    /// Opens the container that is the value of `key`.
    fn enter(&mut self, key: Key) -> Result<(), Halt> {
        let cx = self.cx;
        if self.levels.len() == STRINGIFY_DEPTH {
            return Err(too_deep(cx));
        }
        cx.charge((self.levels.len() / UNITS_PER_CHARGE) as u32)?;
        if let Some(first) = (1..=self.levels.len()).find(|i| self.container(*i).bits() == cx.peek(self.value).bits()) {
            return Err(self.circle(first, key)?);
        }
        let each = cx.child();
        let array = each.is_array(self.value)?;
        let keys = if array {
            let len = length_of(&each, self.value)?;
            if len > (self.limit as u64) / 2 {
                return Err(each.range_error("Invalid string length"));
            }
            Keys::Below(len)
        } else {
            Keys::These(match &self.list {
                Some(list) => list.clone(),
                None => enumerable(&each, self.value)?,
            })
        };
        drop(each);
        self.open.put(cx, self.levels.len(), self.holder)?;
        cx.assign(self.holder, self.value);
        self.levels.push((Level { key, keys, at: 0 }, false));
        self.out.push(u16::from(if array { b'[' } else { b'{' }));
        Ok(())
    }

    /// Container `i` of those under way, the outermost being 1: the holders after the first, and the holder now.
    fn container(&self, i: usize) -> S::V {
        if i == self.levels.len() {
            return self.cx.peek(self.holder);
        }
        self.open.peek(self.cx, i)
    }

    /// The error for a value that is container `first` again, as the property `key` of the innermost: the way round,
    /// drawn with the names of the constructors.
    #[cold]
    fn circle(&self, first: usize, key: Key) -> Result<Halt, Halt> {
        let cx = self.cx;
        let last = self.levels.len();
        let mut out = Vec::new();
        push(&mut out, "Converting circular structure to JSON\n    --> starting at object with constructor ");
        let mut known = self.constructor(&mut out, first)?;
        // The two after the first and the last one, with the rest left out.
        for i in first + 1..=last {
            if last - first > 3 && (first + 3..last).contains(&i) {
                if i == first + 3 {
                    push(&mut out, "\n    |     ...");
                }
                continue;
            }
            push(&mut out, "\n    |     ");
            self.step(&mut out, i - 1, self.levels[i - 1].0.key)?;
            push(&mut out, " -> object with constructor ");
            known &= self.constructor(&mut out, i)?;
        }
        push(&mut out, "\n    --- ");
        self.step(&mut out, last, key)?;
        push(&mut out, " closes the circle");
        Ok(if known { refuse(cx, ErrorKind::Type, &out) } else { unworded(cx, ErrorKind::Type, "Converting circular structure to JSON") })
    }

    /// Writes how `key` is come to from container `from`.
    fn step(&self, out: &mut Vec<u16>, from: usize, key: Key) -> Result<(), Halt> {
        if matches!(self.levels[from - 1].0.keys, Keys::Below(_)) {
            push(out, "index ");
        } else if key == names::EMPTY {
            push(out, "<anonymous>");
            return Ok(());
        } else {
            push(out, "property '");
        }
        let each = self.cx.child();
        out.extend(each.units(each.key_value(key)?));
        if !matches!(self.levels[from - 1].0.keys, Keys::Below(_)) {
            push(out, "'");
        }
        Ok(())
    }

    /// Writes the name of the constructor of container `i`. `false` when it is not known: an object does not keep
    /// yet what made it. For an array and for `arguments` it is certain as long as nothing on the way to the built-in
    /// prototype says otherwise and the built-in constructor has the name it was made with.
    fn constructor(&self, out: &mut Vec<u16>, i: usize) -> Result<bool, Halt> {
        let cx = self.cx.child();
        let store = cx.store();
        let object = self.container(i);
        if store.class(object) == Class::Proxy {
            push(out, "'Object'");
            return Ok(true);
        }
        if in_our_words(&cx) {
            push(out, "'");
            match store.class(object) {
                Class::Arguments => push(out, "Arguments"),
                _ if i == self.levels.len() => out.extend(maker_name(&cx, self.holder)?),
                _ => {
                    let object = register(&cx)?;
                    self.open.take(&cx, i, object)?;
                    out.extend(maker_name(&cx, object)?);
                }
            }
            push(out, "'");
            return Ok(true);
        }
        let (proto, function, called, name) = match store.class(object) {
            Class::Array => (intrinsic::ARRAY_PROTO, kept::ARRAY, "Array", "'Array'"),
            Class::Arguments => (intrinsic::OBJECT_PROTO, kept::OBJECT, "Object", "'Arguments'"),
            _ => return Ok(false),
        };
        push(out, name);
        let (proto, function) = (cx.peek(cx.at(proto)), cx.peek(cx.at(function)));
        let is_own = |of: S::V, key: Key, right: &dyn Fn(S::V) -> bool| store.own(of, key).is_some_and(|own| !own.attrs.accessor() && right(own.value));
        let lacks = |of: S::V, key: Key| store.own(of, key).is_none();
        let over = store.proto(object);
        let usual = over.kind() == Kind::Null
            || over.bits() == proto.bits() && lacks(proto, Key::TO_STRING_TAG) && is_own(proto, names::CONSTRUCTOR, &|v| v.bits() == function.bits());
        let same_name = |v: S::V| v.kind() == Kind::String && store.with_string(v, |units| called.encode_utf16().eq(units.iter().copied()));
        Ok(usual && lacks(object, Key::TO_STRING_TAG) && lacks(object, names::CONSTRUCTOR) && is_own(function, names::NAME, &same_name))
    }
}
