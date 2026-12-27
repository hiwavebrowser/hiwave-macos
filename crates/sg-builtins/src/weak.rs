//! `WeakMap`, `WeakSet`, `WeakRef` and `FinalizationRegistry`, backed by real ephemerons and weak cells in the store.
//!
//! - `WeakMap` and `WeakSet` store entries directly in the store's ephemeron/weak-cell hash tables and automatically
//!   reclaim dead entries when keys are collected.
//! - `WeakRef` holds a weak cell in slot 0 and keeps targets alive for the current turn via `KeepDuringJob` until
//!   [`Vm::end_of_turn`](sg_vm::Vm::end_of_turn).
//! - `FinalizationRegistry` keeps slot 0 = cleanup callback, slot 1 = `WeakMap` of `unregisterToken -> [cells]`, and
//!   slot 2 = live cells array (compacted periodically). Cleared targets run cleanup callbacks at `Vm::end_of_turn`.
use crate::iterator::wrong_receiver;
use crate::map::fill;
use crate::message::complain;
use crate::{built, constructor, create_from, kept, link, members, Member, Out};
use sg_vm::{Args, Attrs, Class, Halt, Key, Kind, Local, NativeFn, Scope, Store};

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

/// `WeakRef` slot 0: weak cell.
const REF_CELL: u8 = 0;

/// `FinalizationRegistry` internal slots.
const REG_CLEANUP: u8 = 0;
const REG_TOKENS: u8 = 1;
const REG_CELLS: u8 = 2;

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
        Kind::Symbol => Ok(scope.own(scope.at(kept::KEY_BY_SYMBOL), scope.to_key(value)?)?.is_none()),
        _ => Ok(false),
    }
}

fn needs_new<S: Store>(cx: &Scope<'_, S>, args: &Args, of: &Weak) -> Result<(), Halt> {
    match args.new_target() {
        Some(_) => Ok(()),
        None => Err(cx.type_error(&format!("Constructor {} requires 'new'", of.name))),
    }
}

/// Checks `this` is an object of `of`'s class and returns it.
fn receiver<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, of: &Weak, method: &str) -> Out<'s> {
    let this = args.this();
    if !cx.is_object(this) || cx.class(this) != of.class {
        return Err(wrong_receiver(cx, this, &format!("{}.prototype.{method}", of.name)));
    }
    Ok(this)
}

// ---- WeakMap ----

fn new_map<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    needs_new(cx, &args, &MAP)?;
    let made = create_from(cx, &args, MAP.proto, MAP.class, 0)?;
    fill(cx, made, args.get(0), "set", true)
}

fn map_delete<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let map = receiver(cx, &args, &MAP, "delete")?;
    Ok(cx.boolean(held_weakly(cx, args.get(0))? && cx.weak_map_delete(map, args.get(0))))
}

fn map_get<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let map = receiver(cx, &args, &MAP, "get")?;
    if !held_weakly(cx, args.get(0))? {
        return Ok(cx.undefined());
    }
    Ok(cx.weak_map_get(map, args.get(0))?.unwrap_or_else(|| cx.undefined()))
}

fn map_has<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let map = receiver(cx, &args, &MAP, "has")?;
    Ok(cx.boolean(held_weakly(cx, args.get(0))? && cx.weak_map_get(map, args.get(0))?.is_some()))
}

fn is_key<S: Store>(cx: &Scope<'_, S>, key: Local) -> Result<(), Halt> {
    if held_weakly(cx, key)? {
        Ok(())
    } else {
        Err(cx.type_error("Invalid value used as weak map key"))
    }
}

fn map_set<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let map = receiver(cx, &args, &MAP, "set")?;
    is_key(cx, args.get(0))?;
    cx.weak_map_set(map, args.get(0), args.get(1))?;
    Ok(args.this())
}

fn get_or_insert<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let map = receiver(cx, &args, &MAP, "getOrInsert")?;
    is_key(cx, args.get(0))?;
    if let Some(value) = cx.weak_map_get(map, args.get(0))? {
        return Ok(value);
    }
    cx.weak_map_set(map, args.get(0), args.get(1))?;
    Ok(args.get(1))
}

fn get_or_insert_computed<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let map = receiver(cx, &args, &MAP, "getOrInsertComputed")?;
    let (key, callback) = (args.get(0), args.get(1));
    if !cx.is_callable(callback) {
        // Chrome names the method, not what it was given.
        return Err(cx.type_error("WeakMap.prototype.getOrInsertComputed is not a function"));
    }
    is_key(cx, key)?;
    if let Some(value) = cx.weak_map_get(map, key)? {
        return Ok(value);
    }
    let value = cx.call(callback, cx.undefined(), &[key])?;
    // The callback may have stored one: this value takes its place.
    cx.weak_map_set(map, key, value)?;
    Ok(value)
}

// ---- WeakSet ----

fn new_set<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    needs_new(cx, &args, &SET)?;
    let made = create_from(cx, &args, SET.proto, SET.class, 0)?;
    fill(cx, made, args.get(0), "add", false)
}

fn set_delete<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let set = receiver(cx, &args, &SET, "delete")?;
    Ok(cx.boolean(held_weakly(cx, args.get(0))? && cx.weak_set_delete(set, args.get(0))))
}

fn set_has<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let set = receiver(cx, &args, &SET, "has")?;
    Ok(cx.boolean(held_weakly(cx, args.get(0))? && cx.weak_set_has(set, args.get(0))))
}

fn set_add<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let set = receiver(cx, &args, &SET, "add")?;
    if !held_weakly(cx, args.get(0))? {
        return Err(cx.type_error("Invalid value used in weak set"));
    }
    cx.weak_set_add(set, args.get(0))?;
    Ok(args.this())
}

// ---- WeakRef ----

fn new_ref<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    needs_new(cx, &args, &REF)?;
    if !held_weakly(cx, args.get(0))? {
        return Err(cx.type_error("WeakRef: invalid target"));
    }
    let made = create_from(cx, &args, REF.proto, REF.class, REF_CELL + 1)?;
    let cell = cx.new_weak_ref(args.get(0))?;
    cx.set_slot(made, REF_CELL, cell);
    Ok(made)
}

fn deref<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let this = receiver(cx, &args, &REF, "deref")?;
    let cell = cx.slot(this, REF_CELL)?;
    Ok(cx.weak_ref_deref(cell)?.unwrap_or_else(|| cx.undefined()))
}

// ---- FinalizationRegistry ----

fn new_registry<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    needs_new(cx, &args, &REGISTRY)?;
    if !cx.is_callable(args.get(0)) {
        return Err(cx.type_error("FinalizationRegistry: cleanup must be callable"));
    }
    let made = create_from(cx, &args, REGISTRY.proto, REGISTRY.class, REG_CELLS + 1)?;
    let tokens = cx.object_with(cx.null(), Class::WeakMap, 0)?;
    let cells = cx.array()?;
    cx.set_slot(made, REG_CLEANUP, args.get(0));
    cx.set_slot(made, REG_TOKENS, tokens);
    cx.set_slot(made, REG_CELLS, cells);
    Ok(made)
}

fn register<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let this = receiver(cx, &args, &REGISTRY, "register")?;
    let (target, held, token) = (args.get(0), args.get(1), args.get(2));
    let refuse = |why: &str| Err(cx.type_error(&format!("FinalizationRegistry.prototype.register: {why}")));
    if !held_weakly(cx, target)? {
        return refuse("invalid target");
    }
    if cx.same(target, held) {
        return refuse("target and holdings must not be same");
    }
    let has_token = if held_weakly(cx, token)? {
        true
    } else if cx.is_undefined(token) {
        false
    } else {
        return Err(invalid_token(cx, token));
    };

    let cell = cx.new_finalizer_cell(target, this, held)?;
    let mut cells = cx.slot(this, REG_CELLS)?;
    let len = cx.array_length(cells);
    if len >= 64 && len.is_power_of_two() {
        // Compact out drained or cancelled cells so the registry's internal list stays O(live).
        let fresh = cx.array()?;
        let mut out = 0u32;
        for i in 0..len {
            let e = cx.child();
            if let Some((_, item, _)) = e.own(cells, Key::Index(i))? {
                if e.is_finalizer_live(item) {
                    e.define(fresh, Key::Index(out), item, Attrs::DATA)?;
                    out += 1;
                }
            }
        }
        cx.set_slot(this, REG_CELLS, fresh);
        cells = fresh;
    }
    let idx = cx.array_length(cells);
    cx.define(cells, Key::Index(idx), cell, Attrs::DATA)?;

    if has_token {
        let tokens = cx.slot(this, REG_TOKENS)?;
        let list = match cx.weak_map_get(tokens, token)? {
            Some(existing) => existing,
            None => {
                let list = cx.array()?;
                cx.weak_map_set(tokens, token, list)?;
                list
            }
        };
        let n = cx.array_length(list);
        cx.define(list, Key::Index(n), cell, Attrs::DATA)?;
    }
    Ok(cx.undefined())
}

/// Removes all cells registered with `token`, returning `true` if at least one active cell was removed.
fn unregister<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let this = receiver(cx, &args, &REGISTRY, "unregister")?;
    let token = args.get(0);
    if !held_weakly(cx, token)? {
        return Err(invalid_token(cx, token));
    }
    let tokens = cx.slot(this, REG_TOKENS)?;
    let Some(list) = cx.weak_map_get(tokens, token)? else {
        return Ok(cx.boolean(false));
    };
    cx.weak_map_delete(tokens, token);
    let len = cx.array_length(list);
    let mut removed = false;
    for i in 0..len {
        let e = cx.child();
        if let Some((_, cell, _)) = e.own(list, Key::Index(i))? {
            if e.cancel_finalizer_cell(cell) {
                removed = true;
            }
        }
    }
    Ok(cx.boolean(removed))
}

fn invalid_token<S: Store>(cx: &Scope<'_, S>, token: Local) -> Halt {
    complain(cx, "Invalid unregisterToken ('", token, "')")
}
