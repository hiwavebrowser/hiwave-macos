//! `WeakMap`, `WeakSet`, `WeakRef` and `FinalizationRegistry`.
//!
//! **Nothing here lets go of anything yet.** An entry stays as long as its map does, a `WeakRef` keeps its target, and a
//! registry never calls its function. The language allows all of that, and no program can tell it from a collector that
//! has not run. What it costs is memory: a page that uses a `WeakMap` as a cache grows. The heap has to know entries
//! that live only as long as their key before pages run on this for long.
//!
//! Each is an object with one internal slot. For the first two it holds a map's or a set's table, which no program can
//! reach; for a registry a set of the tokens that `unregister` would find. The registry does not keep the objects
//! registered or what is held for them, because nothing will ever ask for them.
use crate::iterator::wrong_receiver;
use crate::map::fill;
use crate::message::complain;
use crate::{built, constructor, create_from, kept, link, members, Member, Out};
use sg_vm::{Args, Attrs, Class, Halt, Key, Kind, Local, NativeFn, Put, Scope, Store};

/// One of the four.
struct Weak {
    name: &'static str,
    class: Class,
    /// The register of its prototype.
    proto: usize,
}

const MAP: Weak = Weak { name: "WeakMap", class: Class::WeakMap, proto: kept::WEAK };
const SET: Weak = Weak { name: "WeakSet", class: Class::WeakSet, proto: kept::WEAK + 1 };
const REF: Weak = Weak { name: "WeakRef", class: Class::WeakRef, proto: kept::WEAK + 2 };
const REGISTRY: Weak = Weak { name: "FinalizationRegistry", class: Class::FinalizationRegistry, proto: kept::WEAK + 3 };

/// The internal slot.
const HAS: u8 = 0;

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let map = [
        built("delete", 1, map_delete::<S>),
        built("get", 1, map_get::<S>),
        built("set", 2, map_set::<S>),
        built("has", 1, map_has::<S>),
        built("getOrInsert", 2, get_or_insert::<S>),
        built("getOrInsertComputed", 2, get_or_insert_computed::<S>),
    ];
    let set = [built("delete", 1, set_delete::<S>), built("has", 1, set_has::<S>), built("add", 1, set_add::<S>)];
    let registry = [built("register", 2, register::<S>), built("unregister", 1, unregister::<S>)];
    part(outer, &MAP, 0, new_map::<S>, &map)?;
    part(outer, &SET, 0, new_set::<S>, &set)?;
    part(outer, &REF, 1, new_ref::<S>, &[built("deref", 0, deref::<S>)])?;
    part(outer, &REGISTRY, 1, new_registry::<S>, &registry)
}

fn part<S: Store>(
    outer: &Scope<'_, S>,
    of: &Weak,
    length: u32,
    construct: NativeFn<S>,
    methods: &[Member<'_, S>],
) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.object()?;
    cx.keep(of.proto, proto);
    let made = constructor(&cx, of.name, length, construct, proto, &[])?;
    link(&cx, proto, made)?;
    members(&cx, proto, methods)?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string(of.name)?, Attrs::CONFIGURABLE)
}

/// `CanBeHeldWeakly`: an object, or a symbol that `Symbol.for` did not make.
fn held_weakly<S: Store>(cx: &Scope<'_, S>, value: Local) -> Result<bool, Halt> {
    let scope = cx.child();
    match scope.kind(value) {
        Kind::Object => Ok(true),
        Kind::Symbol if sg_vm::fault(2) => Ok(false),
        Kind::Symbol => Ok(scope.own(scope.at(kept::KEY_BY_SYMBOL), scope.to_key(value)?)?.is_none() || sg_vm::fault(1)),
        _ => Ok(false),
    }
}

fn needs_new<S: Store>(cx: &Scope<'_, S>, args: &Args, of: &Weak) -> Result<(), Halt> {
    match args.new_target() {
        Some(_) => Ok(()),
        None => Err(cx.type_error(&format!("Constructor {} requires 'new'", of.name))),
    }
}

/// What the slot of `this` holds, which must be one of `of`.
fn has<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, of: &Weak, method: &str) -> Out<'s> {
    let this = args.this();
    if !cx.is_object(this) || (cx.class(this) != of.class && !(sg_vm::fault(7) && matches!(cx.class(this), Class::WeakMap | Class::WeakSet))) {
        return Err(wrong_receiver(cx, this, &format!("{}.prototype.{method}", of.name)));
    }
    cx.slot(this, HAS)
}

/// An object of `of` whose slot has a table of the class `table`.
fn with_table<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, of: &Weak, table: Class) -> Out<'s> {
    let made = create_from(cx, args, of.proto, of.class, HAS + 1)?;
    cx.set_slot(made, HAS, cx.object_with(cx.null(), table, 0)?);
    Ok(made)
}

/// Stores an entry. A table that is full of entries a collector would have let go of is not the program's mistake: it
/// stops the program and is no error the program could catch.
fn put<S: Store>(cx: &Scope<'_, S>, table: Local, key: Local, value: Local) -> Result<(), Halt> {
    match cx.table_put(table, key, value)? {
        Put::Done => Ok(()),
        Put::Full => Err(Halt::Unsupported("a weak collection that never lets go is full")),
    }
}

// ---- WeakMap ----

fn new_map<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    needs_new(cx, &args, &MAP)?;
    let made = with_table(cx, &args, &MAP, Class::Map)?;
    fill(cx, made, args.get(0), "set", true)
}

fn map_delete<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let table = has(cx, &args, &MAP, "delete")?;
    Ok(cx.boolean(held_weakly(cx, args.get(0))? && cx.table_remove(table, args.get(0))?))
}

fn map_get<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let table = has(cx, &args, &MAP, "get")?;
    if !held_weakly(cx, args.get(0))? {
        return Ok(cx.undefined());
    }
    Ok(cx.table_get(table, args.get(0))?.unwrap_or_else(|| cx.undefined()))
}

fn map_has<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let table = has(cx, &args, &MAP, "has")?;
    Ok(cx.boolean(held_weakly(cx, args.get(0))? && cx.table_has(table, args.get(0))?))
}

fn is_key<S: Store>(cx: &Scope<'_, S>, key: Local) -> Result<(), Halt> {
    if held_weakly(cx, key)? {
        Ok(())
    } else {
        Err(cx.type_error("Invalid value used as weak map key"))
    }
}

fn map_set<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let table = has(cx, &args, &MAP, "set")?;
    is_key(cx, args.get(0))?;
    put(cx, table, args.get(0), args.get(1))?;
    Ok(args.this())
}

fn get_or_insert<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let table = has(cx, &args, &MAP, "getOrInsert")?;
    is_key(cx, args.get(0))?;
    if let Some(value) = cx.table_get(table, args.get(0))? {
        return Ok(value);
    }
    put(cx, table, args.get(0), args.get(1))?;
    Ok(args.get(1))
}

fn get_or_insert_computed<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let table = has(cx, &args, &MAP, "getOrInsertComputed")?;
    let (key, callback) = (args.get(0), args.get(1));
    if !cx.is_callable(callback) {
        // Chrome names the method, not what it was given.
        return Err(cx.type_error("WeakMap.prototype.getOrInsertComputed is not a function"));
    }
    is_key(cx, key)?;
    if let Some(value) = cx.table_get(table, key)? {
        return Ok(value);
    }
    let value = cx.call(callback, cx.undefined(), &[key])?;
    if sg_vm::fault(3) && cx.table_has(table, key)? {
        return Ok(value);
    }
    put(cx, table, key, value)?;
    Ok(value)
}

// ---- WeakSet ----

fn new_set<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    needs_new(cx, &args, &SET)?;
    let made = with_table(cx, &args, &SET, Class::Set)?;
    fill(cx, made, args.get(0), "add", false)
}

fn set_delete<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let table = has(cx, &args, &SET, "delete")?;
    Ok(cx.boolean(held_weakly(cx, args.get(0))? && cx.table_remove(table, args.get(0))?))
}

fn set_has<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let table = has(cx, &args, &SET, "has")?;
    Ok(cx.boolean(held_weakly(cx, args.get(0))? && cx.table_has(table, args.get(0))?))
}

fn set_add<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let table = has(cx, &args, &SET, "add")?;
    if !held_weakly(cx, args.get(0))? {
        return Err(cx.type_error("Invalid value used in weak set"));
    }
    put(cx, table, args.get(0), cx.undefined())?;
    Ok(args.this())
}

// ---- WeakRef ----

fn new_ref<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    needs_new(cx, &args, &REF)?;
    if !held_weakly(cx, args.get(0))? {
        return Err(cx.type_error("WeakRef: invalid target"));
    }
    let made = create_from(cx, &args, REF.proto, REF.class, HAS + 1)?;
    cx.set_slot(made, HAS, args.get(0));
    Ok(made)
}

fn deref<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    has(cx, &args, &REF, "deref")
}

// ---- FinalizationRegistry ----

fn new_registry<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    needs_new(cx, &args, &REGISTRY)?;
    if !cx.is_callable(args.get(0)) {
        return Err(cx.type_error("FinalizationRegistry: cleanup must be callable"));
    }
    with_table(cx, &args, &REGISTRY, Class::Set)
}

fn register<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let tokens = has(cx, &args, &REGISTRY, "register")?;
    let (target, held, token) = (args.get(0), args.get(1), args.get(2));
    let refuse = |why: &str| Err(cx.type_error(&format!("FinalizationRegistry.prototype.register: {why}")));
    if !held_weakly(cx, target)? {
        return refuse("invalid target");
    }
    if !sg_vm::fault(4) && cx.same(target, held) {
        return refuse("target and holdings must not be same");
    }
    if held_weakly(cx, token)? {
        put(cx, tokens, token, cx.undefined())?;
    } else if !sg_vm::fault(5) && !cx.is_undefined(token) {
        return Err(invalid_token(cx, token));
    }
    Ok(cx.undefined())
}

/// Whether anything was registered with the token since the last time.
fn unregister<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let tokens = has(cx, &args, &REGISTRY, "unregister")?;
    if !held_weakly(cx, args.get(0))? {
        return Err(invalid_token(cx, args.get(0)));
    }
    Ok(cx.boolean(if sg_vm::fault(6) { cx.table_has(tokens, args.get(0))? } else { cx.table_remove(tokens, args.get(0))? }))
}

fn invalid_token<S: Store>(cx: &Scope<'_, S>, token: Local) -> Halt {
    complain(cx, "Invalid unregisterToken ('", token, "')")
}
