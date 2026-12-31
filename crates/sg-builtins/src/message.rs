//! What the library's errors say: V8's messages, which name a value of the program in a way of their own.
use crate::string::text::{length, work, MAX_LENGTH};
use crate::{absent, kept, Out};
use sg_vm::typed::slots::BYTES;
use sg_vm::{intrinsic, names, Attrs, Class, ErrorKind, Halt, Key, Kind, Local, Scope, Store};

/// Whether a string can hold `name: message` of these lengths, or the one of them that is not empty.
fn fits(name: usize, message: usize) -> bool {
    let between = if name == 0 || message == 0 { 0 } else { 2 };
    name + message + between <= MAX_LENGTH
}

/// The text of a string of the program, which may be long.
fn text_of<S: Store>(cx: &Scope<'_, S>, string: Local) -> Result<Vec<u16>, Halt> {
    cx.charge(work(length(cx, string)))?;
    Ok(cx.units(string))
}

/// Throws an error of `kind`. A message longer than a string can be is `<error>`, as in V8.
pub(crate) fn refuse<S: Store>(cx: &Scope<'_, S>, kind: ErrorKind, message: &[u16]) -> Halt {
    fail(cx, kind, Some(message))
}

/// Throws an error of `kind` whose message in V8 is not known here. In a browser it says `ours`. Elsewhere the program goes
/// on, and stops if it reads the message, so that no answer is taken for V8's.
pub(crate) fn unworded<S: Store>(cx: &Scope<'_, S>, kind: ErrorKind, ours: &str) -> Halt {
    let ours: Vec<u16> = ours.encode_utf16().collect();
    fail(cx, kind, in_our_words(cx).then_some(&ours[..]))
}

/// Whether a message that is not known to be V8's is given all the same.
pub(crate) fn in_our_words<S: Store>(cx: &Scope<'_, S>) -> bool {
    cx.vm().allow_unworded_messages()
}

fn fail<S: Store>(cx: &Scope<'_, S>, kind: ErrorKind, message: Option<&[u16]>) -> Halt {
    let scope = cx.child();
    let made = (|| {
        let proto = ErrorKind::ALL.iter().position(|k| *k == kind).unwrap_or(0);
        let error = scope.error_object(scope.at(intrinsic::ERROR_PROTO + proto))?;
        match message {
            Some(units) if !fits(0, units.len()) => crate::error::set_message(&scope, error, scope.string("<error>")?)?,
            Some(units) => {
                scope.charge(work(units.len()))?;
                crate::error::set_message(&scope, error, scope.string_units(units)?)?;
            }
            None => absent(&scope, error, &["message"])?,
        }
        Ok(error)
    })();
    match made {
        Ok(error) => {
            // A new one: its place is not that of an exception that was caught before.
            scope.vm().clear_throw_site();
            scope.throw(error)
        }
        Err(halt) => halt,
    }
}

/// A part of a message: text, what the program wrote, or a value to be named as [`shown`] does.
#[derive(Clone, Copy)]
pub(crate) enum Part<'a, 's> {
    Text(&'a str),
    Units(&'a [u16]),
    Value(Local<'s>),
}

/// Throws an error of `kind` whose message is these parts in a row.
pub(crate) fn tell<S: Store>(cx: &Scope<'_, S>, kind: ErrorKind, parts: &[Part]) -> Halt {
    let mut text = Vec::new();
    for part in parts {
        match part {
            Part::Text(s) => text.extend(s.encode_utf16()),
            Part::Units(units) => text.extend_from_slice(units),
            Part::Value(value) => match shown(cx, *value) {
                Ok(Some(units)) => text.extend(units),
                Ok(None) => return unworded(cx, kind, "The value is not what is wanted here"),
                Err(halt) => return halt,
            },
        }
    }
    refuse(cx, kind, &text)
}

/// Throws the `TypeError` for `method`, which `object` has under `key` where a function is wanted.
pub(crate) fn wrong_method<S: Store>(cx: &Scope<'_, S>, method: Local, key: Key, object: Local) -> Halt {
    match key_text(cx, key) {
        Ok(key) => {
            let returned = Part::Text("' returned for property '");
            let parts = [Part::Text("'"), Part::Value(method), returned, Part::Units(&key), Part::Text("' of object '"), Part::Value(object)];
            tell(cx, ErrorKind::Type, &[&parts[..], &[Part::Text("' is not a function")]].concat())
        }
        Err(halt) => halt,
    }
}

/// Throws a `TypeError` that names `value` between `before` and `after`.
pub(crate) fn complain<S: Store>(cx: &Scope<'_, S>, before: &str, value: Local, after: &str) -> Halt {
    tell(cx, ErrorKind::Type, &[Part::Text(before), Part::Value(value), Part::Text(after)])
}

/// As [`complain`], after text that may hold what the program wrote.
pub(crate) fn complain_after<S: Store>(cx: &Scope<'_, S>, before: &[u16], value: Local, after: &str) -> Halt {
    tell(cx, ErrorKind::Type, &[Part::Units(before), Part::Value(value), Part::Text(after)])
}

/// `Symbol(description)`, or the text of any other key.
pub(crate) fn key_text<S: Store>(cx: &Scope<'_, S>, key: Key) -> Result<Vec<u16>, Halt> {
    let scope = cx.child();
    let value = scope.key_value(key)?;
    if matches!(key, Key::Symbol(_)) {
        symbol_text(&scope, value)
    } else {
        text_of(&scope, value)
    }
}

/// `Symbol(description)`, where a description of more than 128 units has lost its middle, as in V8's messages.
pub(crate) fn symbol_text<S: Store>(cx: &Scope<'_, S>, symbol: Local) -> Result<Vec<u16>, Halt> {
    let scope = cx.child();
    let description = scope.symbol_description(symbol)?;
    let mut text: Vec<u16> = "Symbol(".encode_utf16().collect();
    if !scope.is_undefined(description) {
        let units = text_of(&scope, description)?;
        if units.len() > 128 {
            text.extend(&units[..56]);
            text.extend("...<omitted>...".encode_utf16());
            text.extend(&units[units.len() - 56..]);
        } else {
            text.extend(units);
        }
    }
    text.push(u16::from(b')'));
    Ok(text)
}

/// How V8 names a value in a message, found without running any of the program's code. `None` where it cannot be told
/// here, and never in a browser.
pub(crate) fn shown<S: Store>(cx: &Scope<'_, S>, value: Local) -> Result<Option<Vec<u16>>, Halt> {
    let scope = cx.child();
    let value = if scope.is_object(value) && scope.class(value) == Class::Proxy {
        scope.unwrap_proxy(value)?
    } else {
        value
    };
    if scope.kind(value) == Kind::Symbol {
        return symbol_text(&scope, value).map(Some);
    }
    if scope.is_string(value) {
        return text_of(&scope, value).map(Some);
    }
    if !scope.is_object(value) {
        return scope.to_units(value).map(Some);
    }
    let units = |text: String| text.encode_utf16().collect::<Vec<u16>>();
    if scope.is_callable(value) {
        let native = scope.native_name(value).map(|name| units(format!("function {name}() {{ [native code] }}")));
        return Ok(native.or_else(|| in_our_words(cx).then(|| units(scope.function_source(value).unwrap_or("function").to_owned()))));
    }
    if scope.class(value) == Class::Global && !in_our_words(cx) {
        // A host's own global object has a name of its own.
        return Ok(None);
    }
    // A marker for a `toString` that is not built stands for one that is neither of these two.
    let to_string = match nearest(&scope, value, names::TO_STRING)? {
        Some((attrs, f, _)) if !attrs.accessor() => f,
        _ => scope.undefined(),
    };
    if scope.class(value) == Class::Error || scope.same(to_string, scope.at(kept::ERROR_TO_STRING)) {
        return Ok(Some(joined(plain_text(&scope, value, names::NAME)?, plain_text(&scope, value, names::MESSAGE)?)));
    }
    if scope.same(to_string, scope.at(kept::OBJECT_TO_STRING)) {
        let maker = plain(&scope, value, names::CONSTRUCTOR)?;
        if scope.is_callable(maker) {
            match scope.made_name(maker) {
                Ok(Some(name)) => {
                    let mut text = units("#<".to_owned());
                    text.extend(text_of(&scope, name)?);
                    text.push(u16::from(b'>'));
                    return Ok(Some(text));
                }
                // Named as an object without a constructor.
                Ok(None) => {}
                Err(Halt::Unsupported(_)) if in_our_words(cx) => {}
                // Only the message is unknown.
                Err(Halt::Unsupported(_)) => return Ok(None),
                Err(halt) => return Err(halt),
            }
        }
    }
    let tag = plain(&scope, value, Key::TO_STRING_TAG)?;
    let class = scope.class(value);
    // A typed array on a resizable buffer is only an object here.
    let resizable = class.element_size().is_some() && scope.bytes_info(scope.slot(value, BYTES)?).maximum.is_some();
    let name = class_name(if resizable { Class::Ordinary } else { class });
    let tag = if scope.is_string(tag) { text_of(&scope, tag)? } else { units(name.to_owned()) };
    let mut text = units("[object ".to_owned());
    text.extend(tag);
    text.push(u16::from(b']'));
    Ok(Some(text))
}

/// What V8 calls an object with neither a constructor nor a tag to name it by.
fn class_name(class: Class) -> &'static str {
    match class {
        Class::Array => "Array",
        Class::Boolean => "Boolean",
        Class::Number => "Number",
        Class::String => "String",
        Class::Symbol => "Symbol",
        Class::BigInt => "BigInt",
        Class::Arguments => "Arguments",
        Class::Date => "Date",
        Class::RegExp => "RegExp",
        Class::Map => "Map",
        Class::Set => "Set",
        Class::WeakMap => "WeakMap",
        Class::WeakSet => "WeakSet",
        Class::MapIterator => "Map Iterator",
        Class::SetIterator => "Set Iterator",
        Class::ArrayBuffer => "ArrayBuffer",
        Class::SharedArrayBuffer => "SharedArrayBuffer",
        Class::Uint8Array => "Uint8Array",
        Class::Int8Array => "Int8Array",
        Class::Uint16Array => "Uint16Array",
        Class::Int16Array => "Int16Array",
        Class::Uint32Array => "Uint32Array",
        Class::Int32Array => "Int32Array",
        Class::Uint8ClampedArray => "Uint8ClampedArray",
        Class::Float32Array => "Float32Array",
        Class::Float64Array => "Float64Array",
        Class::Float16Array => "Float16Array",
        Class::BigInt64Array => "BigInt64Array",
        Class::BigUint64Array => "BigUint64Array",
        Class::ArrayIterator => "Array Iterator",
        Class::AsyncGenerator => "AsyncGenerator",
        _ => "Object",
    }
}

/// The value of the nearest property `key`, or `undefined` when there is none or it is an accessor.
fn plain<'s, S: Store>(cx: &'s Scope<'_, S>, object: Local, key: Key) -> Out<'s> {
    let at = register(cx, object)?;
    if nearest_in(cx, at, key)?.is_none() {
        return Ok(cx.undefined());
    }
    // These two are not built, but V8 has accessors there, so the answer is known.
    let known = matches!(key, names::CONSTRUCTOR | Key::TO_STRING_TAG) && cx.same(at, cx.at(kept::ITERATOR_PROTO));
    match cx.own(at, key)? {
        Some((attrs, value, _)) if !attrs.accessor() => Ok(value),
        Some((_, getter, _)) if !known && !in_our_words(cx) && cx.same(getter, cx.at(intrinsic::NOT_BUILT)) => Err(Halt::Unsupported("a message about a built-in that is not there yet")),
        _ => Ok(cx.undefined()),
    }
}

/// The name that V8 most likely gives the constructor of `object`, found without running any of the program's code: its
/// tag, or the name of the constructor that it inherits. V8 also knows what made an object, which this engine does not.
pub(crate) fn maker_name<S: Store>(cx: &Scope<'_, S>, object: Local) -> Result<Vec<u16>, Halt> {
    let scope = cx.child();
    let class = scope.class(object);
    let proto = scope.proto(object)?;
    let usual_array = class == Class::Array && scope.same(proto, scope.at(intrinsic::ARRAY_PROTO));
    let maker = if usual_array {
        scope.at(kept::ARRAY)
    } else {
        let tag = plain(&scope, object, Key::TO_STRING_TAG)?;
        if scope.is_string(tag) {
            return text_of(&scope, tag);
        }
        if scope.is_object(proto) { plain(&scope, proto, names::CONSTRUCTOR)? } else { scope.undefined() }
    };
    if scope.is_callable(maker) && scope.class(maker) != Class::Proxy {
        // Its own `name`, if that is a string, and else the one it was made with.
        if let Some((attrs, name, _)) = scope.own(maker, names::NAME)? {
            if !attrs.accessor() && scope.is_string(name) && length(&scope, name) > 0 {
                return text_of(&scope, name);
            }
        }
        match scope.made_name(maker) {
            Ok(Some(name)) => return text_of(&scope, name),
            Ok(None) | Err(Halt::Unsupported(_)) => {}
            Err(halt) => return Err(halt),
        }
    }
    Ok(class_name(class).encode_utf16().collect())
}

/// As [`plain`], when it is a string, and no text otherwise.
fn plain_text<S: Store>(cx: &Scope<'_, S>, object: Local, key: Key) -> Result<Vec<u16>, Halt> {
    let scope = cx.child();
    let value = plain(&scope, object, key)?;
    if !scope.is_string(value) {
        return Ok(Vec::new());
    }
    text_of(&scope, value)
}

/// Throws the `TypeError` for a value that something else was expected of, as V8 words it where a built-in function
/// asks: the value's type, and the value when it is a primitive that is not the only one of its type. Of a string it
/// gives the first 100 units.
pub(crate) fn wrong_value<S: Store>(cx: &Scope<'_, S>, value: Local, what: &str) -> Halt {
    let mut text: Vec<u16> = cx.type_of(value).encode_utf16().collect();
    match cx.kind(value) {
        Kind::String => {
            text.extend(" \"".encode_utf16());
            cx.store().with_string(cx.peek(value), |units| {
                text.extend(&units[..units.len().min(100)]);
                if units.len() > 100 {
                    text.extend("<...>".encode_utf16());
                }
            });
            text.push(u16::from(b'"'));
        }
        Kind::Null | Kind::Bool | Kind::Int32 | Kind::Double => {
            text.push(u16::from(b' '));
            match cx.to_units(value) {
                Ok(units) => text.extend(units),
                Err(halt) => return halt,
            }
        }
        _ => {}
    }
    text.extend(what.encode_utf16());
    refuse(cx, ErrorKind::Type, &text)
}

/// [`joined`] as a string of the program, which has to be able to hold it.
pub(crate) fn joined_string<S: Store>(cx: &Scope<'_, S>, name: Vec<u16>, message: Vec<u16>) -> Result<Vec<u16>, Halt> {
    cx.charge(work(name.len() + message.len()))?;
    if !fits(name.len(), message.len()) {
        return Err(cx.range_error("Invalid string length"));
    }
    Ok(joined(name, message))
}

/// `name: message`, or the one of them that is not empty.
fn joined(name: Vec<u16>, message: Vec<u16>) -> Vec<u16> {
    if name.is_empty() {
        message
    } else if message.is_empty() {
        name
    } else {
        let mut text = name;
        text.extend(": ".encode_utf16());
        text.extend(message);
        text
    }
}

/// A register that starts with `object` in it, for a walk that puts one object after another there.
pub(crate) fn register<'s, S: Store>(cx: &'s Scope<'_, S>, object: Local) -> Out<'s> {
    cx.fresh(object)
}

/// Leaves in the register `at` the object with a property `key`: the one that is there, or the first it inherits
/// from. The property's attributes, or `None` when there is no such object. No code of the program runs.
pub(crate) fn nearest_in<S: Store>(cx: &Scope<'_, S>, at: Local, key: Key) -> Result<Option<Attrs>, Halt> {
    loop {
        let each = cx.child();
        each.charge(1)?;
        if each.class(at) == Class::Proxy {
            return Ok(None);
        }
        if let Some((attrs, ..)) = each.own(at, key)? {
            return Ok(Some(attrs));
        }
        let proto = each.proto(at)?;
        if !each.is_object(proto) {
            return Ok(None);
        }
        cx.assign(at, proto);
    }
}

/// The property `key` of `object` or of the first object it inherits from that has one, as [`Scope::own`] gives it.
pub(crate) fn nearest<'s, S: Store>(cx: &'s Scope<'_, S>, object: Local, key: Key) -> Result<Option<(Attrs, Local<'s>, Local<'s>)>, Halt> {
    let at = register(cx, object)?;
    match nearest_in(cx, at, key)? {
        Some(_) => cx.own(at, key),
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::{fits, MAX_LENGTH};

    /// The lengths at which Chrome 148 changes from the text to `Invalid string length` or `<error>`.
    #[test]
    fn a_text_fits_up_to_the_longest_string() {
        assert!(fits(MAX_LENGTH, 0) && fits(0, MAX_LENGTH));
        assert!(!fits(MAX_LENGTH + 1, 0) && !fits(0, MAX_LENGTH + 1));
        assert!(fits(MAX_LENGTH - 3, 1) && fits(1, MAX_LENGTH - 3));
        assert!(!fits(MAX_LENGTH - 2, 1) && !fits(1, MAX_LENGTH - 2));
        assert!(!fits(MAX_LENGTH - 1, 1));
    }
}
