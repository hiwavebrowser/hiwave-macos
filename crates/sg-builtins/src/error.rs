//! `Error`, the other error constructors and `Error.prototype`; an error's `stack`; and how an error that the
//! library throws names a value of the program.
use crate::object::{nearest, register};
use crate::{absent, built, constructor, kept, link, members, Out};
use sg_vm::{intrinsic, names, Args, Attrs, Class, ErrorKind, Halt, Key, Kind, Local, NativeFn, Property, Scope, Store};

/// `Error.prototype.toString` as the realm made it, in the first of `Reflect`'s registers, which it has no use for.
const ERROR_TO_STRING: usize = kept::REFLECT;

/// An error's own values: its `stack`, what is known of it, and the text of its message when it was made. An error
/// the interpreter threw has `undefined` in all three. An object that is no error and was given a `stack` has them in
/// an object of their own, under [`Key::CAPTURED_STACK`].
const STACK: u8 = 0;
const KNOWN: u8 = 1;
const MESSAGE: u8 = 2;

/// In [`KNOWN`]: the stack is its first line, which is written when it is first read. `undefined` there says that
/// calls belong to it, which nothing here records.
const FIRST_LINE: i32 = 1;
/// In [`KNOWN`]: the stack is what [`STACK`] holds.
const SETTLED: i32 = 2;

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let constructors: [NativeFn<S>; 7] = [
        construct::<0, S>,
        construct::<1, S>,
        construct::<2, S>,
        construct::<3, S>,
        construct::<4, S>,
        construct::<5, S>,
        construct::<6, S>,
    ];
    for (i, kind) in ErrorKind::ALL.into_iter().enumerate() {
        let each = cx.child();
        let proto = each.at(intrinsic::ERROR_PROTO + i);
        let statics = if i == 0 { vec![built("captureStackTrace", 2, capture_stack_trace::<S>), built("isError", 1, is_error::<S>)] } else { Vec::new() };
        let f = constructor(&each, kind.name(), 1, constructors[i], proto, &statics)?;
        each.keep(kept::ERROR + i, f);
        // The realm gave the prototype its `name` and `message` before there was a constructor to come first.
        link(&each, proto, f)?;
        each.move_last(proto, names::NAME)?;
        each.move_last(proto, names::MESSAGE)?;
        if i == 0 {
            each.define(f, each.key("stackTraceLimit")?, each.int(10), Attrs::DATA)?;
            members(&each, proto, &[built("toString", 0, to_string::<S>)])?;
            each.keep(ERROR_TO_STRING, each.get(proto, names::TO_STRING)?);
        } else {
            // The other constructors inherit from `Error` itself.
            each.set_proto(f, each.at(kept::ERROR));
        }
    }
    cx.keep(intrinsic::STACK_GETTER, cx.function("", 0, stack::<S>)?);
    cx.keep(intrinsic::STACK_SETTER, cx.function("", 1, set_stack::<S>)?);
    Ok(())
}

/// `Error.isError`: whether the value was made by an error constructor, whatever its prototype is now.
fn is_error<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let value = args.get(0);
    Ok(cx.boolean(cx.is_object(value) && cx.class(value) == Class::Error))
}

/// The constructor of kind `KIND` in `ErrorKind::ALL`, called with or without `new`.
fn construct<'s, const KIND: usize, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    make(cx, &args, intrinsic::ERROR_PROTO + KIND, args.get(0), args.get(1))
}

/// What every error constructor does with its message and options.
fn make<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, default: usize, message: Local<'s>, options: Local<'s>) -> Out<'s> {
    // The prototype is the `prototype` of what `new` was applied to when that is an object, and this kind's own
    // otherwise (`OrdinaryCreateFromConstructor`).
    let mut proto = cx.at(default);
    if let Some(target) = args.new_target() {
        let own = cx.get(target, names::PROTOTYPE)?;
        if cx.is_object(own) {
            proto = own;
        }
    }
    let error = cx.error_object(proto)?;
    let mut text = cx.key_value(names::EMPTY)?;
    if !cx.is_undefined(message) {
        text = cx.to_string(message)?;
        cx.define(error, names::MESSAGE, text, Attrs::HIDDEN)?;
    }
    if cx.is_object(options) && cx.has(options, names::CAUSE)? {
        let cause = cx.get(options, names::CAUSE)?;
        cx.define(error, names::CAUSE, cause, Attrs::HIDDEN)?;
    }
    cx.set_slot(error, MESSAGE, text);
    capture(cx, error)?;
    Ok(error)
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

/// The property as text, or `missing` when it is `undefined`.
fn text_of<S: Store>(cx: &Scope<'_, S>, object: Local, key: Key, missing: &str) -> Result<Vec<u16>, Halt> {
    let scope = cx.child();
    let value = scope.get(object, key)?;
    if scope.is_undefined(value) {
        Ok(missing.encode_utf16().collect())
    } else {
        scope.to_units(value)
    }
}

fn to_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let error = args.this();
    if !cx.is_object(error) {
        return Err(complain(cx, "Method Error.prototype.toString called on incompatible receiver ", error, ""));
    }
    let name = text_of(cx, error, names::NAME, "Error")?;
    let message = text_of(cx, error, names::MESSAGE, "")?;
    cx.string_units(&joined(name, message))
}

// ---- stack ----

/// Notes what can be said of the calls under way for the `stack` whose values are in `slots`. V8 looks for a plain
/// number in `Error.stackTraceLimit`, on `Error` or what it inherits from, without running a getter: with none the
/// stack is `undefined`, and with one that leaves no room for a call it is its first line.
fn capture<S: Store>(cx: &Scope<'_, S>, slots: Local) -> Result<(), Halt> {
    let scope = cx.child();
    let limit = match nearest(&scope, scope.at(kept::ERROR), scope.key("stackTraceLimit")?)? {
        Some((attrs, value, _)) if !attrs.accessor() && matches!(scope.kind(value), Kind::Int32 | Kind::Double) => Some(scope.to_number(value)?),
        _ => None,
    };
    let known = match limit {
        None => scope.int(SETTLED),
        Some(limit) if limit >= 1.0 => scope.undefined(),
        Some(_) => scope.int(FIRST_LINE),
    };
    scope.set_slot(slots, STACK, scope.undefined());
    scope.set_slot(slots, KNOWN, known);
    Ok(())
}

/// `Error.captureStackTrace(object)`: gives any object the `stack` an error has. The function that may come second
/// says which calls to leave out, so it matters only to a stack that this engine cannot tell.
fn capture_stack_trace<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = args.get(0);
    if !cx.is_object(object) {
        return Err(cx.type_error("invalid_argument"));
    }
    if !cx.is_extensible(object) {
        return Err(cx.type_error("Cannot define property stack, object is not extensible"));
    }
    let (getter, setter) = (cx.at(intrinsic::STACK_GETTER), cx.at(intrinsic::STACK_SETTER));
    let property = Property { getter: Some(getter), setter: Some(setter), enumerable: Some(false), configurable: Some(true), ..Property::default() };
    if !cx.define_own(object, names::STACK, &property)? {
        return Err(cx.type_error("Cannot redefine property: stack"));
    }
    let slots = if cx.class(object) == Class::Error {
        object
    } else {
        let slots = cx.object_with(cx.null(), Class::Ordinary, Class::ERROR_SLOTS)?;
        cx.define(object, Key::CAPTURED_STACK, slots, Attrs::WRITABLE)?;
        slots
    };
    capture(cx, slots)?;
    Ok(cx.undefined())
}

/// What a read or an assignment of `stack` through `value` is about: the nearest object that has one, `value` itself
/// or what it inherits from, and what holds its values.
fn owner_of<'s, S: Store>(cx: &'s Scope<'_, S>, value: Local) -> Result<Option<(Local<'s>, Local<'s>)>, Halt> {
    if !cx.is_object(value) {
        return Ok(None);
    }
    let (at, slots) = (register(cx, value)?, register(cx, value)?);
    loop {
        if cx.class(at) == Class::Error {
            cx.assign(slots, at);
            return Ok(Some((at, slots)));
        }
        let each = cx.child();
        each.charge(1)?;
        if let Some((_, captured, _)) = each.own(at, Key::CAPTURED_STACK)? {
            cx.assign(slots, captured);
            return Ok(Some((at, slots)));
        }
        let proto = each.proto(at)?;
        if !each.is_object(proto) {
            return Ok(None);
        }
        cx.assign(at, proto);
    }
}

fn is_known<S: Store>(cx: &Scope<'_, S>, slots: Local, known: i32) -> Result<bool, Halt> {
    let scope = cx.child();
    Ok(scope.same(scope.slot(slots, KNOWN)?, scope.int(known)))
}

/// The getter of every error's own `stack`, and of the one `captureStackTrace` gives. V8 answers with the text of
/// the calls that were under way, which nothing here records: the program stops, unless it has assigned a `stack`
/// of its own or the limit left no call to tell. Asked of an object that has none, the answer is `undefined`.
fn stack<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let Some((owner, slots)) = owner_of(cx, args.this())? else { return Ok(cx.undefined()) };
    if is_known(cx, slots, SETTLED)? {
        return cx.slot(slots, STACK);
    }
    if !is_known(cx, slots, FIRST_LINE)? {
        return Err(Halt::Unsupported("an error's stack"));
    }
    let prepare = cx.get_named(cx.at(kept::ERROR), "prepareStackTrace")?;
    if cx.is_callable(prepare) {
        return Err(Halt::Unsupported("Error.prepareStackTrace"));
    }
    let text = match first_line(cx, owner, slots) {
        Ok(units) => units,
        // V8 writes what went wrong in the line's place.
        Err(Halt::Throw) => {
            let thrown = cx.caught()?;
            let mut units: Vec<u16> = "<error".encode_utf16().collect();
            if cx.is_object(thrown) {
                if cx.class(thrown) != Class::Error {
                    return Err(Halt::Unsupported("the stack of an error whose name throws an object"));
                }
                let name = text_of(cx, thrown, names::NAME, "Error");
                let (Ok(name), Ok(message)) = (name, text_of(cx, thrown, names::MESSAGE, "")) else {
                    return Err(Halt::Unsupported("the stack of an error whose name throws, twice"));
                };
                units.extend(": ".encode_utf16());
                units.extend(joined(name, message));
            }
            units.push(u16::from(b'>'));
            units
        }
        Err(halt) => return Err(halt),
    };
    // Writing the line ran the program's code, which may have given the object another stack meanwhile.
    if !is_known(cx, slots, FIRST_LINE)? {
        return Err(Halt::Unsupported("a stack that changes while it is read"));
    }
    let text = cx.string_units(&text)?;
    cx.set_slot(slots, STACK, text);
    cx.set_slot(slots, KNOWN, cx.int(SETTLED));
    Ok(text)
}

/// The first line of a stack: the name as it is now, and an error's message as it was when the error was made.
fn first_line<S: Store>(cx: &Scope<'_, S>, owner: Local, slots: Local) -> Result<Vec<u16>, Halt> {
    let name = text_of(cx, owner, names::NAME, "Error")?;
    let scope = cx.child();
    let kept = scope.slot(slots, MESSAGE)?;
    let message = if scope.is_string(kept) {
        scope.units(kept)
    } else if scope.class(owner) == Class::Error {
        return Err(Halt::Unsupported("the message an error was made with"));
    } else {
        text_of(&scope, owner, names::MESSAGE, "")?
    };
    Ok(joined(name, message))
}

/// The setter that goes with [`stack`]: the object keeps the value, whatever has become of its property.
fn set_stack<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if let Some((_, slots)) = owner_of(cx, args.this())? {
        cx.set_slot(slots, STACK, args.get(0));
        cx.set_slot(slots, KNOWN, cx.int(SETTLED));
    }
    Ok(cx.undefined())
}

// ---- messages ----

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

/// `Symbol(description)`, or the text of any other key.
pub(crate) fn key_text<S: Store>(cx: &Scope<'_, S>, key: Key) -> Result<Vec<u16>, Halt> {
    let scope = cx.child();
    let value = scope.key_value(key)?;
    if matches!(key, Key::Symbol(_)) {
        symbol_text(&scope, value)
    } else {
        Ok(scope.units(value))
    }
}

fn symbol_text<S: Store>(cx: &Scope<'_, S>, symbol: Local) -> Result<Vec<u16>, Halt> {
    let scope = cx.child();
    let description = scope.symbol_description(symbol)?;
    let mut text: Vec<u16> = "Symbol(".encode_utf16().collect();
    if !scope.is_undefined(description) {
        text.extend(scope.units(description));
    }
    text.push(u16::from(b')'));
    Ok(text)
}

/// How V8 names a value in a message, found without running any of the program's code. `None` where it cannot be told
/// here: a function of the program is its source text, which the engine does not keep, and an object is named after
/// its constructor by the name that function was made with, which only a built-in one gives.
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
    if scope.class(value) == Class::Error || scope.same(to_string, scope.at(ERROR_TO_STRING)) {
        return Ok(Some(joined(plain_text(&scope, value, names::NAME)?, plain_text(&scope, value, names::MESSAGE)?)));
    }
    if scope.same(to_string, scope.at(kept::OBJECT_TO_STRING)) {
        let maker = plain(&scope, value, names::CONSTRUCTOR)?;
        if scope.is_callable(maker) {
            match scope.native_name(maker) {
                Some(name) if !name.is_empty() => return Ok(Some(units(format!("#<{name}>")))),
                // The one function of the realm that has no name. Another without one is a bound function.
                Some(_) if scope.same(maker, scope.at(intrinsic::FUNCTION_PROTO)) => {}
                _ => return Ok(None),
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
/// asks: the value's type, and the value when it is a primitive that is not the only one of its type.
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
            Ok(units) => text.extend(units),
            Err(halt) => return halt,
        }
        text.extend(quote.encode_utf16());
    }
    text.extend(what.encode_utf16());
    refuse(cx, Some(&text))
}
