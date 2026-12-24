//! `Symbol`.
use crate::{global, kept, link, names_last, Out};
use sg_vm::{intrinsic, names, symbols, Args, Attrs, Class, Halt, Key, Local, Scope, Store};

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.at(intrinsic::SYMBOL_PROTO);
    let symbol = cx.constructor("Symbol", 0, construct::<S>)?;
    names_last(&cx, symbol, || {
        cx.method(symbol, "for", 1, for_::<S>)?;
        cx.method(symbol, "keyFor", 1, key_for::<S>)?;
        // The fork's order, which is the alphabet's until the two newest.
        let mut known: Vec<(usize, &str)> = symbols::TEXTS.iter().copied().enumerate().collect();
        let newest = known.split_off(symbols::TEXTS.len() - 2);
        known.sort_unstable_by_key(|(_, text)| *text);
        for (number, text) in known.into_iter().chain(newest) {
            let each = cx.child();
            each.define(symbol, each.key(text)?, each.key_value(Key::Symbol(number as u32))?, Attrs::NONE)?;
        }
        Ok(())
    })?;
    cx.define(symbol, names::PROTOTYPE, proto, Attrs::NONE)?;
    global(&cx, "Symbol", symbol)?;
    cx.keep(kept::SYMBOL_REGISTRY, cx.object_with(cx.null(), Class::Ordinary, 0)?);

    cx.method(proto, "toString", 0, to_string::<S>)?;
    cx.method(proto, "valueOf", 0, value_of::<S>)?;
    let getter = cx.function("get description", 0, description::<S>)?;
    cx.define_accessor(proto, cx.key("description")?, getter, cx.undefined(), Attrs::CONFIGURABLE)?;
    link(&cx, proto, symbol)?;
    let to_primitive = cx.function("[Symbol.toPrimitive]", 1, value_of::<S>)?;
    cx.define(proto, symbols::TO_PRIMITIVE, to_primitive, Attrs::CONFIGURABLE)?;
    cx.define(proto, symbols::TO_STRING_TAG, cx.string("Symbol")?, Attrs::CONFIGURABLE)
}

fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if args.new_target().is_some() {
        return Err(cx.type_error("Symbol is not a constructor"));
    }
    let description = args.get(0);
    let description = if cx.is_undefined(description) { description } else { cx.to_string(description)? };
    cx.symbol(description)
}

/// `thisSymbolValue`.
fn this_symbol<'s, S: Store>(cx: &'s Scope<'_, S>, this: Local<'s>, method: &str) -> Out<'s> {
    if cx.is_symbol(this) {
        return Ok(this);
    }
    if cx.is_object(this) && cx.class(this) == Class::Symbol {
        return cx.slot(this, 0);
    }
    Err(cx.type_error(&format!("{method} requires that 'this' be a Symbol")))
}

/// `Symbol(description)`, as text.
fn descriptive<'s, S: Store>(cx: &'s Scope<'_, S>, symbol: Local) -> Out<'s> {
    let mut text: Vec<u16> = "Symbol(".encode_utf16().collect();
    let description = cx.description(symbol)?;
    if cx.is_string(description) {
        text.extend(cx.units(description));
    }
    text.push(u16::from(b')'));
    cx.string_units(&text)
}

fn to_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let symbol = this_symbol(cx, args.this(), "Symbol.prototype.toString")?;
    descriptive(cx, symbol)
}

fn value_of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    this_symbol(cx, args.this(), "Symbol.prototype.valueOf")
}

fn description<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let symbol = this_symbol(cx, args.this(), "Symbol.prototype.description")?;
    cx.description(symbol)
}

/// `Symbol.for`: the registry is an object with no prototype, from each key's string to its symbol.
fn for_<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let text = cx.to_string(args.get(0))?;
    let key = cx.to_key(text)?;
    let registry = cx.at(kept::SYMBOL_REGISTRY);
    if let Some((_, symbol, _)) = cx.own(registry, key)? {
        return Ok(symbol);
    }
    let symbol = cx.symbol(text)?;
    cx.define(registry, key, symbol, Attrs::DATA)?;
    Ok(symbol)
}

fn key_for<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let symbol = args.get(0);
    if !cx.is_symbol(symbol) {
        return Err(cx.type_error("The argument of Symbol.keyFor is not a symbol"));
    }
    // A registered symbol's description is its key.
    let description = cx.description(symbol)?;
    if cx.is_string(description) {
        let registry = cx.at(kept::SYMBOL_REGISTRY);
        if let Some((_, registered, _)) = cx.own(registry, cx.to_key(description)?)? {
            if cx.same(registered, symbol) {
                return Ok(description);
            }
        }
    }
    Ok(cx.undefined())
}
