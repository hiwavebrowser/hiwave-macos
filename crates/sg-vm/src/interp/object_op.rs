//! The instructions the loop hands on: those that work on objects, properties and the global object, and the
//! others that allocate.

use super::*;

impl<S: Store> Vm<S> {
    /// The instructions that work on objects, properties and the global object, and the others that allocate. They
    /// are apart from the loop so that it stays small enough to keep its own state in registers.
    #[inline(never)]
    pub(super) fn object_op(&self, op: &Op, r: &[Cell<S::V>; NEAR], at: &Loaded) -> Result<(), Halt> {
        let store = &self.store;
        let registers = store.registers();
        macro_rules! get {
            ($a:expr) => {
                r[usize::from($a)].get()
            };
        }
        macro_rules! set {
            ($d:expr, $v:expr) => {{
                let v = $v;
                r[usize::from($d)].set(v)
            }};
        }
        macro_rules! ok {
            ($e:expr) => {
                match $e {
                    Ok(v) => v,
                    Err(e) => return Err(Failure::halt(e)),
                }
            };
        }
        match *op {
            Op::TypeOf { d, a } => {
                let name = type_of(store, get!(a));
                set!(d, ok!(store.new_string(&utf16(name))));
            }
            Op::Closure { d, f, env } => {
                let number = at.nested[usize::from(f)];
                let next = self.loaded(number);
                let this = next.f.flags.arrow.then(|| &r[1]);
                set!(d, ok!(store.new_function(number, &r[usize::from(env)], this, &registers[intrinsic::FUNCTION_PROTO])));
                ok!(self.furnish(&r[usize::from(d)], &next));
            }
            Op::LoadGlobal { d, name, fb: _ } | Op::LoadGlobalOrUndefined { d, name, fb: _ } => {
                let k = at.consts[usize::from(name)];
                let mut v = store.global_get(k.global);
                if v.kind() == Kind::Hole {
                    // Missing, an accessor, or inherited by the global object.
                    let global = &registers[intrinsic::GLOBAL];
                    if ok!(self.has(global.get(), k.key)) {
                        v = ok!(self.get(global, k.key));
                    } else if matches!(*op, Op::LoadGlobal { .. }) {
                        return Err(self.error_named(ErrorKind::Reference, &at, name, "is not defined"));
                    } else {
                        v = S::V::undefined();
                    }
                }
                set!(d, v);
            }
            Op::StoreGlobal { name, a, fb: _ } | Op::StoreGlobalStrict { name, a, fb: _ } => {
                let k = at.consts[usize::from(name)];
                if !store.global_put(k.global, get!(a)) {
                    let strict = matches!(*op, Op::StoreGlobalStrict { .. });
                    let global = &registers[intrinsic::GLOBAL];
                    if strict && !ok!(self.has(global.get(), k.key)) {
                        return Err(self.error_named(ErrorKind::Reference, &at, name, "is not defined"));
                    }
                    ok!(self.assign(global, k.key, &r[usize::from(a)], strict));
                }
            }
            Op::DeclareVar { name } => {
                let k = at.consts[usize::from(name)];
                let global = &registers[intrinsic::GLOBAL];
                if store.own(global.get(), k.key).is_none() {
                    ok!(self.declare(global, k.key, None));
                }
            }
            Op::DeclareFunction { name, a } => {
                let k = at.consts[usize::from(name)];
                let global = &registers[intrinsic::GLOBAL];
                let fits = match store.own(global.get(), k.key) {
                    None => true,
                    Some(p) => p.attrs.configurable() || p.attrs == Attrs::WRITABLE.with(Attrs::ENUMERABLE),
                };
                if !fits {
                    return Err(self.error_named(ErrorKind::Type, &at, name, "cannot be redefined"));
                }
                ok!(self.declare(global, k.key, Some(&r[usize::from(a)])));
            }

            _ => return self.property_op(op, r, at),
        }
        Ok(())
    }

    /// Properties, and what a class is made with.
    #[inline(never)]
    fn property_op(&self, op: &Op, r: &[Cell<S::V>; NEAR], at: &Loaded) -> Result<(), Halt> {
        let store = &self.store;
        let registers = store.registers();
        macro_rules! get {
            ($a:expr) => {
                r[usize::from($a)].get()
            };
        }
        macro_rules! set {
            ($d:expr, $v:expr) => {{
                let v = $v;
                r[usize::from($d)].set(v)
            }};
        }
        macro_rules! ok {
            ($e:expr) => {
                match $e {
                    Ok(v) => v,
                    Err(e) => return Err(Failure::halt(e)),
                }
            };
        }
        match *op {
            Op::NewObject { d } => set!(d, ok!(store.new_object(&registers[intrinsic::OBJECT_PROTO], Class::Ordinary, 0))),
            Op::NewArray { d } => set!(d, ok!(store.new_object(&registers[intrinsic::ARRAY_PROTO], Class::Array, 0))),
            Op::GetProp { d, o, name, fb: _ } => {
                let key = at.consts[usize::from(name)].key;
                set!(d, ok!(self.get(&r[usize::from(o)], key)));
            }
            Op::SetProp { o, name, a, fb: _ } => {
                let key = at.consts[usize::from(name)].key;
                ok!(self.assign(&r[usize::from(o)], key, &r[usize::from(a)], at.f.flags.strict));
            }
            Op::GetElem { d, o, k, fb: _ } => {
                let (object, key) = (&r[usize::from(o)], &r[usize::from(k)]);
                // An array's own element.
                let fast = match (object.get().is_object(), key.get().as_int32()) {
                    // An arguments object's element may be a parameter, which the stored value does not follow.
                    (true, Some(i)) if i >= 0 && store.class(object.get()) != Class::Arguments => {
                        store.own(object.get(), Key::Index(i as u32)).filter(|p| !p.attrs.accessor()).map(|p| p.value)
                    }
                    _ => None,
                };
                set!(d, match fast {
                    Some(v) => v,
                    None => ok!(self.get_element(object, key)),
                });
            }
            Op::SetElem { o, k, a, fb: _ } => {
                ok!(self.set_element(&r[usize::from(o)], &r[usize::from(k)], &r[usize::from(a)], at.f.flags.strict));
            }
            Op::DefineProp { o, name, a, fb: _ } => {
                let key = at.consts[usize::from(name)].key;
                ok!(store.define_data(&r[usize::from(o)], key, Attrs::DATA, &r[usize::from(a)]));
            }
            Op::DefineElem { o, k, a } => {
                let key = ok!(self.to_key(&r[usize::from(k)]));
                ok!(store.define_data(&r[usize::from(o)], key, Attrs::DATA, &r[usize::from(a)]));
            }
            Op::DefineGetter { o, k, a } | Op::DefineSetter { o, k, a } => {
                let key = ok!(self.to_key(&r[usize::from(k)]));
                ok!(self.define_half(&r[usize::from(o)], key, &r[usize::from(a)], matches!(*op, Op::DefineGetter { .. })));
            }
            Op::NameFunction { f, k, kind } => {
                let key = ok!(self.to_key(&r[usize::from(k)]));
                ok!(self.name_function(&r[usize::from(f)], key, kind));
            }
            Op::Inherit { f, proto, a } => ok!(self.inherit(&r[usize::from(f)], &r[usize::from(proto)], &r[usize::from(a)])),
            Op::ProtoOf { d, a } => set!(d, store.proto(get!(a))),
            Op::GetWith { d, o, k, this } => {
                let key = ok!(self.to_key(&r[usize::from(k)]));
                let base = get!(o);
                if !base.is_object() {
                    return Err(self.error(ErrorKind::Type, "Cannot read properties of null"));
                }
                set!(d, ok!(self.get_from(base, key, &r[usize::from(this)])));
            }
            Op::SetWith { o, k, a, this } => {
                let key = ok!(self.to_key(&r[usize::from(k)]));
                if !get!(o).is_object() {
                    return Err(self.error(ErrorKind::Type, "Cannot set properties of null"));
                }
                if !ok!(self.set(&r[usize::from(o)], key, &r[usize::from(a)], &r[usize::from(this)])) {
                    return Err(self.error(ErrorKind::Type, "Cannot assign to read only property"));
                }
            }
            Op::ConstructList { d, f, t, list } => set!(d, ok!(self.construct_list(&r[usize::from(f)], &r[usize::from(t)], &r[usize::from(list)]))),
            Op::CheckUnbound { a } => {
                if get!(a).kind() != Kind::Hole {
                    return Err(self.error(ErrorKind::Reference, "Super constructor may only be called once"));
                }
            }
            Op::Class { f, proto } => {
                let (f, proto) = (&r[usize::from(f)], &r[usize::from(proto)]);
                ok!(store.define_data(proto, names::CONSTRUCTOR, Attrs::HIDDEN, f));
                ok!(store.define_data(f, names::PROTOTYPE, Attrs::NONE, proto));
            }
            Op::DefineMember { o, k, a, kind } => {
                let key = ok!(self.to_key(&r[usize::from(k)]));
                ok!(self.define_member(&r[usize::from(o)], key, &r[usize::from(a)], kind));
            }
            _ => return self.other_op(op, r, at),
        }
        Ok(())
    }

    /// Private names, array and object literals, iterators and the checks.
    #[inline(never)]
    fn other_op(&self, op: &Op, r: &[Cell<S::V>; NEAR], at: &Loaded) -> Result<(), Halt> {
        let store = &self.store;
        macro_rules! get {
            ($a:expr) => {
                r[usize::from($a)].get()
            };
        }
        macro_rules! set {
            ($d:expr, $v:expr) => {{
                let v = $v;
                r[usize::from($d)].set(v)
            }};
        }
        macro_rules! ok {
            ($e:expr) => {
                match $e {
                    Ok(v) => v,
                    Err(e) => return Err(Failure::halt(e)),
                }
            };
        }
        match *op {
            Op::NewPrivate { d } => {
                let n = self.private_names.get();
                let Some(next) = n.checked_add(1).filter(|next| i32::try_from(*next).is_ok()) else {
                    return Err(Halt::Unsupported("too many private names"));
                };
                self.private_names.set(next);
                set!(d, S::V::int32(n as i32));
            }
            Op::GetPrivate { d, o, k } => set!(d, ok!(self.private_get(&r[usize::from(o)], get!(k)))),
            Op::SetPrivate { o, k, a } => ok!(self.private_set(&r[usize::from(o)], get!(k), &r[usize::from(a)])),
            Op::DefinePrivate { o, k, a, kind } => ok!(self.private_define(&r[usize::from(o)], get!(k), &r[usize::from(a)], kind == 0)),
            Op::DefinePrivateAccessor { o, k, g, s } => {
                ok!(self.private_define_accessor(&r[usize::from(o)], get!(k), &r[usize::from(g)], &r[usize::from(s)]));
            }
            Op::HasPrivate { d, o, k } => set!(d, S::V::bool(ok!(self.private_has(get!(o), get!(k))))),
            Op::SetProto { o, a } => {
                let proto = get!(a);
                if proto.is_object() || proto.kind() == Kind::Null {
                    store.set_proto(get!(o), proto);
                }
            }
            Op::Push { o, a } => {
                let n = store.length(get!(o));
                ok!(store.define_data(&r[usize::from(o)], Key::Index(n), Attrs::DATA, &r[usize::from(a)]));
            }
            Op::IteratorNext { d, i, n, done } => {
                let flag = &r[usize::from(done)];
                let mut value = S::V::undefined();
                if !truthy(store, flag.get()) {
                    // What `next` throws leaves the iterator finished.
                    flag.set(S::V::bool(true));
                    if let Some(given) = ok!(self.iterator_step(&r[usize::from(i)], &r[usize::from(n)])) {
                        value = given;
                        flag.set(S::V::bool(false));
                    }
                }
                set!(d, value);
            }
            Op::IteratorRest { d, i, n, done } => set!(d, ok!(self.iterator_rest(&r[usize::from(i)], &r[usize::from(n)], &r[usize::from(done)]))),
            Op::CopyRest { d, a, keys } => set!(d, ok!(self.copy_rest(&r[usize::from(a)], &r[usize::from(keys)]))),
            Op::Spread { o, a } => ok!(self.spread(&r[usize::from(o)], &r[usize::from(a)])),
            Op::CopyProps { o, a } => ok!(self.copy_properties(&r[usize::from(o)], &r[usize::from(a)])),
            Op::CallList { d, f, this, list } => set!(d, ok!(self.call_list(&r[usize::from(f)], &r[usize::from(this)], &r[usize::from(list)]))),
            Op::PushHole { o } => {
                let array = get!(o);
                store.set_length(array, store.length(array) + 1);
            }
            Op::DeleteProp { d, o, name } => {
                let key = at.consts[usize::from(name)].key;
                set!(d, S::V::bool(ok!(self.delete_from(&r[usize::from(o)], key, at.f.flags.strict))));
            }
            Op::DeleteElem { d, o, k } => {
                let object = &r[usize::from(o)];
                if object.get().is_nullish() {
                    return Err(self.error(ErrorKind::Type, "Cannot convert undefined or null to object"));
                }
                let key = ok!(self.to_key(&r[usize::from(k)]));
                set!(d, S::V::bool(ok!(self.delete_from(object, key, at.f.flags.strict))));
            }
            Op::In { d, k, o } => {
                if !get!(o).is_object() {
                    return Err(self.error(ErrorKind::Type, "Cannot use 'in' operator to search in a value that is not an object"));
                }
                let key = ok!(self.to_key(&r[usize::from(k)]));
                set!(d, S::V::bool(ok!(self.has(get!(o), key))));
            }
            Op::InstanceOf { d, a, b } => set!(d, S::V::bool(ok!(self.instance_of(&r[usize::from(a)], &r[usize::from(b)])))),
            Op::ToKey { d, a } => {
                let v = get!(a);
                set!(d, if v.is_object() { ok!(self.to_primitive(&r[usize::from(a)], Hint::String)) } else { v });
            }
            Op::GetIterator { d, n, a } => ok!(self.get_iterator(&r[usize::from(a)], &r[usize::from(d)], &r[usize::from(n)])),
            Op::IteratorClose { i, quiet } => ok!(self.iterator_close(&r[usize::from(i)], quiet != 0)),
            Op::ForInStart { d, a } => {
                if get!(a).is_nullish() {
                    set!(d, S::V::undefined());
                } else {
                    let cx = Scope::open(self);
                    let object = ok!(self.to_object(&r[usize::from(a)]));
                    let object = ok!(cx.root(object));
                    // Slot 0 is the object whose keys are being given, 1 the list of them, 2 how many of the list
                    // are done, and 3 an object with every key already met.
                    let state = ok!(cx.object_with(cx.null(), Class::Ordinary, 4));
                    store.set_slot(cx.peek(state), 0, cx.peek(object));
                    set!(d, cx.peek(state));
                }
            }
            Op::MapArgument { a, env, index, slot } => {
                let key = Key::Index(u32::from(index));
                if store.own(get!(a), key).is_some() {
                    let cx = Scope::open(self);
                    if !store.slot(get!(a), 1).is_object() {
                        let map = ok!(cx.object_with(cx.null(), Class::Ordinary, 0));
                        store.set_slot(get!(a), 1, cx.peek(map));
                    }
                    let map = ok!(cx.root(store.slot(get!(a), 1)));
                    ok!(cx.define(map, key, cx.int(i32::from(slot)), Attrs::DATA));
                    store.set_slot(get!(a), 0, get!(env));
                }
            }
            Op::CheckObject { a } => {
                let v = get!(a);
                if v.is_nullish() {
                    let message = if v.kind() == Kind::Null { "Cannot read properties of null" } else { "Cannot read properties of undefined" };
                    return Err(self.error(ErrorKind::Type, message));
                }
            }
            _ => unreachable!("an instruction the loop runs itself"),
        }
        Ok(())
    }
}
