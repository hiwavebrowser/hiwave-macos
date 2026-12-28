//! `Symbol`, its registry and `Symbol.prototype`.
use crate::{built, constructor, kept, link, members, Out};
use sg_vm::{intrinsic, Args, Attrs, Class, Halt, Key, Kind, Local, Scope, Store};

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.at(intrinsic::SYMBOL_PROTO);
    let symbol = constructor(&cx, "Symbol", 0, construct::<S>, proto, &[built("for", 1, for_key::<S>), built("keyFor", 1, key_for::<S>)])?;
    // V8's order, which is not the order of their numbers.
    for name in [
        "asyncIterator",
        "hasInstance",
        "isConcatSpreadable",
        "iterator",
        "match",
        "matchAll",
        "replace",
        "search",
        "species",
        "split",
        "toPrimitive",
        "toStringTag",
        "unscopables",
        "dispose",
        "asyncDispose",
    ] {
        let each = cx.child();
        let number = Key::WELL_KNOWN.iter().position(|n| *n == name).expect("a well-known symbol");
        each.define(symbol, each.key(name)?, each.key_value(Key::Symbol(number as u32))?, Attrs::NONE)?;
    }
    // The registry: a symbol by its key, and the key by its symbol (shared across all realms in one agent).
    if cx.is_undefined(cx.at(kept::SYMBOL_BY_KEY)) {
        cx.keep(kept::SYMBOL_BY_KEY, cx.object_with(cx.null(), Class::Ordinary, 0)?);
        cx.keep(kept::KEY_BY_SYMBOL, cx.object_with(cx.null(), Class::Ordinary, 0)?);
    }
    link(&cx, proto, symbol)?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string("Symbol")?, Attrs::CONFIGURABLE)?;
    members(&cx, proto, &[built("toString", 0, to_string::<S>), built("valueOf", 0, value_of::<S>)])?;
    let getter = cx.function("get description", 0, description::<S>)?;
    cx.define_accessor(proto, cx.key("description")?, getter, cx.undefined(), Attrs::CONFIGURABLE)?;
    let to_primitive = cx.function("[Symbol.toPrimitive]", 1, value_of::<S>)?;
    cx.define(proto, Key::TO_PRIMITIVE, to_primitive, Attrs::CONFIGURABLE)
}

/// `Symbol(description)`: a new symbol at every call, and never with `new`.
fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if args.new_target().is_some() {
        return Err(cx.type_error("Symbol is not a constructor"));
    }
    let description = args.get(0);
    let description = if cx.is_undefined(description) { description } else { cx.to_string(description)? };
    cx.symbol(description)
}

/// `Symbol.for(key)`: the one symbol the realm keeps for that string.
fn for_key<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let text = cx.to_string(args.get(0))?;
    let key = cx.to_key(text)?;
    let by_key = cx.at(kept::SYMBOL_BY_KEY);
    if let Some((_, found, _)) = cx.own(by_key, key)? {
        return Ok(found);
    }
    let symbol = cx.symbol(text)?;
    cx.define(by_key, key, symbol, Attrs::DATA)?;
    cx.define(cx.at(kept::KEY_BY_SYMBOL), cx.to_key(symbol)?, text, Attrs::DATA)?;
    Ok(symbol)
}

/// `Symbol.keyFor(symbol)`: the string `Symbol.for` made it for, if it did.
fn key_for<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let symbol = args.get(0);
    if cx.kind(symbol) != Kind::Symbol {
        // Chrome names the value in its message without running any of the program's code. So does this for a
        // primitive; an object's own `toString` is the program's code, and is not asked.
        if cx.is_object(symbol) {
            return Err(cx.type_error("the argument is not a symbol"));
        }
        let shown = String::from_utf16_lossy(&cx.to_units(symbol)?);
        return Err(cx.type_error(&format!("{shown} is not a symbol")));
    }
    match cx.own(cx.at(kept::KEY_BY_SYMBOL), cx.to_key(symbol)?)? {
        Some((_, key, _)) => Ok(key),
        None => Ok(cx.undefined()),
    }
}

/// The symbol `this` is or holds (`ThisSymbolValue`).
fn this_symbol<'s, S: Store>(cx: &'s Scope<'_, S>, this: Local<'s>, what: &str) -> Out<'s> {
    if cx.kind(this) == Kind::Symbol {
        Ok(this)
    } else if cx.is_object(this) && cx.class(this) == Class::Symbol {
        cx.slot(this, 0)
    } else {
        Err(cx.type_error(&format!("{what} requires that 'this' be a Symbol")))
    }
}

/// `Symbol(description)`, as text.
fn to_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let symbol = this_symbol(cx, args.this(), "Symbol.prototype.toString")?;
    let description = cx.symbol_description(symbol)?;
    let mut text: Vec<u16> = "Symbol(".encode_utf16().collect();
    if !cx.is_undefined(description) {
        text.extend(cx.units(description));
    }
    text.push(u16::from(b')'));
    cx.string_units(&text)
}

/// `valueOf`, and `Symbol.prototype[Symbol.toPrimitive]` whatever the hint.
fn value_of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    this_symbol(cx, args.this(), "Symbol.prototype.valueOf")
}

fn description<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let symbol = this_symbol(cx, args.this(), "Symbol.prototype.description")?;
    cx.symbol_description(symbol)
}
