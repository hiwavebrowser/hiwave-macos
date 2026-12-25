//! What the library's errors say: V8's messages, which name a value of the program in a way of their own.
use crate::{absent, kept, Out};
use sg_vm::{intrinsic, names, Attrs, Class, Halt, Key, Kind, Local, Scope, Store};

/// Throws a `TypeError`. Without a message it is one whose `message` this engine cannot tell: the program goes on,
/// and stops if it reads it.
pub(crate) fn refuse<S: Store>(cx: &Scope<'_, S>, message: Option<&[u16]>) -> Halt {
    let scope = cx.child();
    let made = (|| {
        let error = scope.error_object(scope.at(intrinsic::ERROR_PROTO + 1))?;
        match message {
            Some(units) => scope.define(error, names::MESSAGE, scope.string_units(units)?, Attrs::HIDDEN)?,
            None => absent(&scope, error, &["message"])?,
        }
        Ok(error)
    })();
    match made {
        Ok(error) => scope.throw(error),
        Err(halt) => halt,
    }
}

/// Throws a `TypeError` that names `value` between `before` and `after`.
pub(crate) fn complain<S: Store>(cx: &Scope<'_, S>, before: &str, value: Local, after: &str) -> Halt {
    complain_after(cx, before.encode_utf16().collect(), value, after)
}

/// As [`complain`], after text that may hold what the program wrote.
pub(crate) fn complain_after<S: Store>(cx: &Scope<'_, S>, before: Vec<u16>, value: Local, after: &str) -> Halt {
    match shown(cx, value) {
        Ok(Some(units)) => {
            let mut text = before;
            text.extend(units);
            text.extend(after.encode_utf16());
            refuse(cx, Some(&text))
        }
        Ok(None) => refuse(cx, None),
        Err(halt) => halt,
    }
}

/// `Symbol(description)`, where a description of more than 128 units has lost its middle, as in V8's messages.
fn symbol_text<S: Store>(cx: &Scope<'_, S>, symbol: Local) -> Result<Vec<u16>, Halt> {
    let scope = cx.child();
    let description = scope.symbol_description(symbol)?;
    let mut text: Vec<u16> = "Symbol(".encode_utf16().collect();
    if !scope.is_undefined(description) {
        let units = scope.units(description);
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
/// here: a function of the program is its source text, which the engine does not keep, and an object is named after
/// its constructor by the name that function was made with, which [`Scope::made_name`] does not always know.
pub(crate) fn shown<S: Store>(cx: &Scope<'_, S>, value: Local) -> Result<Option<Vec<u16>>, Halt> {
    let scope = cx.child();
    if scope.kind(value) == Kind::Symbol {
        return symbol_text(&scope, value).map(Some);
    }
    if !scope.is_object(value) {
        return scope.to_units(value).map(Some);
    }
    let units = |text: String| text.encode_utf16().collect::<Vec<u16>>();
    if scope.is_callable(value) {
        return Ok(scope.native_name(value).map(|name| units(format!("function {name}() {{ [native code] }}"))));
    }
    if scope.class(value) == Class::Global {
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
                    text.extend(scope.units(name));
                    text.push(u16::from(b'>'));
                    return Ok(Some(text));
                }
                Ok(None) => {}
                Err(Halt::Unsupported(_)) => return Ok(None),
                Err(halt) => return Err(halt),
            }
        }
    }
    let tag = plain(&scope, value, Key::TO_STRING_TAG)?;
    let tag = if scope.is_string(tag) { scope.units(tag) } else { units(class_name(scope.class(value)).to_owned()) };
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
        _ => "Object",
    }
}

/// The value of the nearest property `key`, or `undefined` when there is none or it is an accessor.
fn plain<'s, S: Store>(cx: &'s Scope<'_, S>, object: Local, key: Key) -> Out<'s> {
    match nearest(cx, object, key)? {
        Some((attrs, value, _)) if !attrs.accessor() => Ok(value),
        Some((_, getter, _)) if cx.same(getter, cx.at(intrinsic::NOT_BUILT)) => Err(Halt::Unsupported("a message about a built-in that is not there yet")),
        _ => Ok(cx.undefined()),
    }
}

/// As [`plain`], when it is a string, and no text otherwise.
fn plain_text<S: Store>(cx: &Scope<'_, S>, object: Local, key: Key) -> Result<Vec<u16>, Halt> {
    let scope = cx.child();
    let value = plain(&scope, object, key)?;
    Ok(if scope.is_string(value) { scope.units(value) } else { Vec::new() })
}

/// Throws the `TypeError` for a value that something else was expected of, as V8 words it where a built-in function
/// asks: the value's type, and the value when it is a primitive that is not the only one of its type. Of a string it
/// gives the first 100 units.
pub(crate) fn wrong_value<S: Store>(cx: &Scope<'_, S>, value: Local, what: &str) -> Halt {
    let mut text: Vec<u16> = cx.type_of(value).encode_utf16().collect();
    let quote = match cx.kind(value) {
        Kind::String => Some("\""),
        Kind::Null | Kind::Bool | Kind::Int32 | Kind::Double => Some(""),
        _ => None,
    };
    if let Some(quote) = quote {
        text.push(u16::from(b' '));
        text.extend(quote.encode_utf16());
        match cx.to_units(value) {
            Ok(units) if units.len() > 100 && cx.is_string(value) => {
                text.extend(&units[..100]);
                text.extend("<...>".encode_utf16());
            }
            Ok(units) => text.extend(units),
            Err(halt) => return halt,
        }
        text.extend(quote.encode_utf16());
    }
    text.extend(what.encode_utf16());
    refuse(cx, Some(&text))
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
    let register = cx.proto(object)?;
    cx.assign(register, object);
    Ok(register)
}

/// Leaves in the register `at` the object with a property `key`: the one that is there, or the first it inherits
/// from. The property's attributes, or `None` when there is no such object. No code of the program runs.
fn nearest_in<S: Store>(cx: &Scope<'_, S>, at: Local, key: Key) -> Result<Option<Attrs>, Halt> {
    loop {
        let each = cx.child();
        each.charge(1)?;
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
