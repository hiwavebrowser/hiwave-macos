//! `Error`, the other error constructors and `Error.prototype`, and an error's `stack`.
use crate::iterator::Iteration;
use crate::message::{complain, joined_string, nearest, register};
use crate::{built, constructor, kept, link, members, Out};
use sg_vm::{intrinsic, names, Args, Attrs, Class, ErrorKind, Halt, Key, Kind, Local, NativeFn, Property, Scope, StackFrame, Store};

/// An error's own values: its `stack`, what is known of it, and the text of its message when it was made. An error
/// the interpreter threw has `undefined` in all three. An object that is no error and was given a `stack` has them in
/// an object of their own, under [`Key::CAPTURED_STACK`].
const STACK: u8 = 0;
const KNOWN: u8 = 1;
pub(crate) const MESSAGE: u8 = 2;

/// Which of the calls under way a stack shows.
#[derive(Clone, Copy)]
enum Calls<'a> {
    None,
    All,
    /// Those under the innermost call of this function.
    Under(Local<'a>),
    /// Those from the page's innermost code on.
    OfPage,
}

/// The first line is written on first read, followed by any captured suffix in [`STACK`].
const FIRST_LINE: i32 = 1;
/// In [`KNOWN`]: the stack is what [`STACK`] holds. A negative number also says so, and that the engine wrote it: its
/// first line has one unit less than the number is below zero.
const SETTLED: i32 = 2;
/// In [`KNOWN`]: `Error.prepareStackTrace` is running for this error.
const PREPARING: i32 = 3;
/// As [`FIRST_LINE`], with a line break in a function's name, so the frames cannot be told apart from the text.
const FIRST_LINE_BROKEN: i32 = 4;

/// The frames the engine noted when `error` was made, as in [`frames`]: `None` when the page has put a stack of its
/// own there, or when a function's name could pass for a frame. Runs no code.
pub fn own_frames<S: Store>(cx: &Scope<'_, S>, error: Local) -> Option<String> {
    if !cx.is_object(error) || cx.class(error) != Class::Error {
        return None;
    }
    let scope = cx.child();
    let known = scope.slot(error, KNOWN).ok()?;
    let from = match scope.kind(known) {
        Kind::Int32 => match scope.to_number(known).ok()? as i32 {
            FIRST_LINE => 0,
            settled if settled < 0 => settled.unsigned_abs() as usize - 1,
            _ => return None,
        },
        _ => return None,
    };
    let text = scope.slot(error, STACK).ok()?;
    if !scope.is_string(text) {
        return Some(String::new());
    }
    scope.units(text).get(from..).map(String::from_utf16_lossy)
}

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
            each.keep(kept::ERROR_TO_STRING, each.get(proto, names::TO_STRING)?);
        } else {
            // The other constructors inherit from `Error` itself.
            each.set_proto(f, each.at(kept::ERROR))?;
        }
    }
    let proto = cx.object_with(cx.at(intrinsic::ERROR_PROTO), Class::Ordinary, 0)?;
    cx.keep(kept::AGGREGATE_ERROR_PROTO, proto);
    let f = constructor(&cx, "AggregateError", 2, aggregate::<S>, proto, &[])?;
    cx.set_proto(f, cx.at(kept::ERROR))?;
    link(&cx, proto, f)?;
    cx.define(proto, names::NAME, cx.string("AggregateError")?, Attrs::HIDDEN)?;
    cx.define(proto, names::MESSAGE, cx.key_value(names::EMPTY)?, Attrs::HIDDEN)?;
    let proto = cx.object_with(cx.at(intrinsic::ERROR_PROTO), Class::Ordinary, 0)?;
    cx.keep(kept::SUPPRESSED_ERROR_PROTO, proto);
    let f = constructor(&cx, "SuppressedError", 3, suppressed::<S>, proto, &[])?;
    cx.set_proto(f, cx.at(kept::ERROR))?;
    link(&cx, proto, f)?;
    cx.define(proto, names::NAME, cx.string("SuppressedError")?, Attrs::HIDDEN)?;
    cx.define(proto, names::MESSAGE, cx.key_value(names::EMPTY)?, Attrs::HIDDEN)?;
    cx.keep(intrinsic::STACK_GETTER, cx.function("", 0, stack::<S>)?);
    cx.keep(intrinsic::STACK_SETTER, cx.function("", 1, set_stack::<S>)?);
    cx.vm().set_error_capture(capture_thrown::<S>);
    Ok(())
}

/// Captures frames on a VM-created `Error` at its throw site.
fn capture_thrown<S: Store>(cx: &Scope<'_, S>, error: Local<'_>) -> Result<(), Halt> {
    capture(cx, error, Calls::All)
}

/// Gives a new error of the embedder's the calls of the page that it is for, or no `stack` at all.
pub(crate) fn for_the_page<S: Store>(cx: &Scope<'_, S>, error: Local, calls: bool) -> Result<(), Halt> {
    if calls {
        return capture(cx, error, Calls::OfPage);
    }
    cx.set_slot(error, KNOWN, cx.int(SETTLED));
    cx.delete(error, names::STACK).map(|_| ())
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
    capture(cx, error, Calls::All)?;
    Ok(error)
}

/// `AggregateError(errors, message, options)`: the errors come last, after the limit of the stack is read.
fn aggregate<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let error = make(cx, &args, kept::AGGREGATE_ERROR_PROTO, args.get(1), args.get(2))?;
    let list = cx.array()?;
    let errors = Iteration::open(cx, args.get(0))?;
    loop {
        let each = cx.child();
        let Some(one) = errors.step(&each)? else { break };
        each.define(list, Key::Index(each.array_length(list)), one, Attrs::DATA)?;
    }
    cx.define(error, cx.key("errors")?, list, Attrs::HIDDEN)?;
    Ok(error)
}

/// `SuppressedError(error, suppressed, message)`. It takes no options, so it has no `cause`.
fn suppressed<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let made = make(cx, &args, kept::SUPPRESSED_ERROR_PROTO, args.get(2), cx.undefined())?;
    hide(cx, made, args.get(0), args.get(1))?;
    Ok(made)
}

/// Gives a `SuppressedError` the error it was made for and the one that hides.
fn hide<S: Store>(cx: &Scope<'_, S>, made: Local, error: Local, hidden: Local) -> Result<(), Halt> {
    cx.define(made, cx.key("error")?, error, Attrs::HIDDEN)?;
    cx.define(made, cx.key("suppressed")?, hidden, Attrs::HIDDEN)
}

/// Gives a new error its message, which is kept for its stack too.
pub(crate) fn set_message<S: Store>(cx: &Scope<'_, S>, error: Local, text: Local) -> Result<(), Halt> {
    cx.define(error, names::MESSAGE, text, Attrs::HIDDEN)?;
    cx.set_slot(error, MESSAGE, text);
    Ok(())
}

/// The `SuppressedError` for `error`, thrown while something was disposed of because of `hidden` or after it.
pub(crate) fn suppress<'s, S: Store>(cx: &'s Scope<'_, S>, error: Local, hidden: Local) -> Out<'s> {
    let made = cx.error_object(cx.at(kept::SUPPRESSED_ERROR_PROTO))?;
    let text = cx.string("An error was suppressed during disposal")?;
    set_message(cx, made, text)?;
    capture(cx, made, Calls::All)?;
    hide(cx, made, error, hidden)?;
    Ok(made)
}

/// The `AggregateError` a built-in throws, with the array of `errors`.
pub(crate) fn aggregate_of<'s, S: Store>(cx: &'s Scope<'_, S>, message: &str, errors: Local) -> Out<'s> {
    let error = cx.error_object(cx.at(kept::AGGREGATE_ERROR_PROTO))?;
    let text = cx.string(message)?;
    cx.define(error, names::MESSAGE, text, Attrs::HIDDEN)?;
    cx.define(error, cx.key("errors")?, errors, Attrs::HIDDEN)?;
    cx.set_slot(error, MESSAGE, text);
    capture(cx, error, Calls::None)?;
    Ok(error)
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
    cx.string_units(&joined_string(cx, name, message)?)
}

// ---- stack ----

/// Notes what can be said of the calls under way for the `stack` whose values are in `slots`. V8 looks for a plain
/// number in `Error.stackTraceLimit`, on `Error` or what it inherits from, without running a getter: with none the
/// stack is `undefined`, and with one that leaves no room for a call it is its first line. So it is with [`Calls::None`].
fn capture<S: Store>(cx: &Scope<'_, S>, slots: Local, calls: Calls) -> Result<(), Halt> {
    let scope = cx.child();
    let limit = match nearest(&scope, scope.at(kept::ERROR), scope.key("stackTraceLimit")?)? {
        Some((attrs, value, _)) if !attrs.accessor() && matches!(scope.kind(value), Kind::Int32 | Kind::Double) => Some(scope.to_number(value)?),
        _ => None,
    };
    let mut suffix = scope.undefined();
    let known = match limit {
        None => scope.int(SETTLED),
        Some(limit) if limit >= 1.0 => {
            let mut visited = 0;
            let (text, noted) = match calls {
                Calls::None => Default::default(),
                // What the embedder's code makes for the page has the page's calls only. With none of those, it has its own.
                Calls::All => match frames(&scope, Calls::OfPage, limit as usize, &mut visited) {
                    (_, 0) => frames(&scope, Calls::All, limit as usize, &mut visited),
                    noted => noted,
                },
                calls => frames(&scope, calls, limit as usize, &mut visited),
            };
            scope.charge(visited)?;
            scope.charge(crate::string::text::work(text.len()))?;
            if !text.is_empty() {
                suffix = scope.string_units(&text)?;
            }
            // Each frame begins with a line break; any other is in a name.
            let breaks = text.iter().filter(|&&unit| matches!(unit, 0x0a | 0x0d | 0x2028 | 0x2029)).count();
            scope.int(if breaks > noted { FIRST_LINE_BROKEN } else { FIRST_LINE })
        }
        Some(_) => scope.int(FIRST_LINE),
    };
    scope.set_slot(slots, STACK, suffix);
    scope.set_slot(slots, KNOWN, known);
    Ok(())
}

/// Write directly into the encoding the store expects. Bytes bound the number of units
/// from above. Only count exactly when that upper bound would reject the fragment.
struct StackText(Vec<u16>);

impl std::fmt::Write for StackText {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        let room = 32 * 1024 - self.0.len();
        if s.len() > room && (s.len() > 3 * room || s.encode_utf16().count() > room) {
            return Err(std::fmt::Error);
        }
        self.0.extend(s.encode_utf16());
        Ok(())
    }
}

#[test]
fn stack_limit_counts_utf16_units_and_never_splits_a_pair() {
    use std::fmt::Write;
    let mut text = StackText(vec![0; 32 * 1024 - 3]);
    text.write_str("界").unwrap();
    assert!(text.write_str("🌊a").is_err());
    text.write_str("🌊").unwrap();
    assert_eq!(text.0.len(), 32 * 1024);
    assert!(text.write_str("a").is_err());
}

/// Only the suffix survives the native call. No register, closure or script is kept alive by it.
/// Stops at the script, the end of the active call chain, the requested limit, or the 32 KiB text cap. Also says how
/// many frames there are.
///
/// Under a page's function, the embedder's own are left out, as V8 has none for what is not script: a listener is
/// followed by the page's code that dispatched the event. So is a native method that the embedder's code calls.
fn frames<S: Store>(cx: &Scope<'_, S>, calls: Calls, mut left: usize, visited: &mut u32) -> (Vec<u16>, usize) {
    use std::fmt::Write;
    let mut skip = if let Calls::Under(until) = calls { Some(until) } else { None };
    let mut text = StackText(Vec::new());
    let mut noted = 0;
    let mut of_page = matches!(calls, Calls::OfPage);
    // Native methods whose caller is not known yet: one, or more where a native method was the callback of another.
    let mut methods: Vec<&str> = Vec::new();
    cx.stack_frames(|frame| {
        *visited += 1;
        let call = match frame {
            StackFrame::Native(method) => {
                if skip.is_none() {
                    methods.push(method);
                }
                return true;
            }
            StackFrame::Script(call) => call,
        };
        let f = call.function;
        let script = cx.is_undefined(call.callee);
        let of_embedder = call.origin.withheld.is_none();
        let left_out = of_page && of_embedder;
        of_page |= !of_embedder;
        if let Some(until) = skip {
            if !script && cx.same(until, call.callee) {
                skip = None;
            }
            return !script;
        }
        if left_out {
            methods.clear();
            return !script;
        }
        for method in methods.drain(..) {
            if write!(text, "\n    at {method} (<anonymous>)").is_err() {
                left = 0;
                return false;
            }
            left -= 1;
            noted += 1;
            if left == 0 {
                return false;
            }
        }
        let file = if call.origin.name.is_empty() { "<anonymous>" } else { &*call.origin.name };
        let async_prefix = if !script && f.flags.async_fn { "async " } else { "" };
        let prefix = if call.construct { "new " } else { "" };
        let (name, open, close) = if script || f.name.is_empty() { ("", "", "") } else { (f.name.as_str(), " (", ")") };
        let wrote = match call.position {
            Some(at) => write!(text, "\n    at {async_prefix}{prefix}{name}{open}{file}:{}:{}{close}", at.line, at.column),
            None => write!(text, "\n    at {async_prefix}{prefix}{name}{open}{file}:1:1{close}"),
        };
        if wrote.is_err() {
            left = 0;
            return false;
        }
        left -= 1;
        noted += 1;
        left > 0 && !script
    });
    for method in methods.into_iter().take(left) {
        if write!(text, "\n    at {method} (<anonymous>)").is_err() {
            break;
        }
        noted += 1;
    }
    (text.0, noted)
}

/// `Error.captureStackTrace(object, constructorOpt)`: omit calls through the given function.
fn capture_stack_trace<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = args.get(0);
    if !cx.is_object(object) || cx.class(object) == Class::Proxy {
        return Err(cx.type_error("invalid_argument"));
    }
    if !cx.is_extensible(object)? {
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
    capture(cx, slots, if cx.is_callable(args.get(1)) { Calls::Under(args.get(1)) } else { Calls::All })?;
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
        if cx.class(at) == Class::Proxy {
            return Ok(None);
        }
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

fn is_settled<S: Store>(cx: &Scope<'_, S>, slots: Local) -> Result<bool, Halt> {
    let scope = cx.child();
    let known = scope.slot(slots, KNOWN)?;
    Ok(scope.kind(known) == Kind::Int32 && matches!(scope.to_number(known)? as i32, SETTLED | ..=-1))
}

fn is_known<S: Store>(cx: &Scope<'_, S>, slots: Local, known: i32) -> Result<bool, Halt> {
    let scope = cx.child();
    Ok(scope.same(scope.slot(slots, KNOWN)?, scope.int(known)))
}

/// Render the first line (or invoke `Error.prepareStackTrace`) lazily.
fn stack<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let Some((owner, slots)) = owner_of(cx, args.this())? else { return Ok(cx.undefined()) };
    if is_settled(cx, slots)? {
        return cx.slot(slots, STACK);
    }
    if is_known(cx, slots, PREPARING)? {
        return Ok(cx.undefined());
    }
    let before = cx.slot(slots, KNOWN)?;
    let suffix = cx.slot(slots, STACK)?;
    let prepare = cx.get_named(cx.at(kept::ERROR), "prepareStackTrace")?;
    if cx.is_callable(prepare) {
        cx.set_slot(slots, KNOWN, cx.int(PREPARING));
        let sites = build_call_sites(cx, suffix)?;
        match cx.call(prepare, cx.at(kept::ERROR), &[owner, sites]) {
            Ok(result) => {
                if is_known(cx, slots, PREPARING)? {
                    cx.set_slot(slots, STACK, result);
                    cx.set_slot(slots, KNOWN, cx.int(SETTLED));
                }
                return Ok(result);
            }
            Err(halt) => {
                if is_known(cx, slots, PREPARING)? {
                    cx.set_slot(slots, KNOWN, before);
                }
                return Err(halt);
            }
        }
    }
    let mut text = match first_line(cx, owner, slots) {
        Ok(units) => units,
        // V8 writes what went wrong in the line's place.
        Err(Halt::Throw) => {
            let thrown = cx.caught()?;
            let mut units: Vec<u16> = "<error".encode_utf16().collect();
            if cx.is_object(thrown) && cx.class(thrown) == Class::Error {
                let formatted = (|| {
                    let name = text_of(cx, thrown, names::NAME, "Error")?;
                    let msg = text_of(cx, thrown, names::MESSAGE, "")?;
                    joined_string(cx, name, msg)
                })();
                match formatted {
                    Ok(text) => {
                        units.extend(": ".encode_utf16());
                        units.extend(text);
                    }
                    Err(Halt::Throw) => {
                        let _ = cx.caught()?;
                    }
                    Err(halt) => return Err(halt),
                }
            }
            units.push(u16::from(b'>'));
            units
        }
        Err(halt) => return Err(halt),
    };
    // The first line may have run a getter of the page's that settled the stack; what is written now is the engine's.
    let known = match i32::try_from(text.len()) {
        Ok(units) if units < i32::MAX && !cx.same(before, cx.int(FIRST_LINE_BROKEN)) => -1 - units,
        _ => SETTLED,
    };
    if cx.is_string(suffix) {
        cx.charge(crate::string::text::work(crate::string::text::length(cx, suffix)))?;
        cx.store().with_string(cx.peek(suffix), |units| text.extend_from_slice(units));
    }
    let text = cx.string_units(&text)?;
    cx.set_slot(slots, STACK, text);
    cx.set_slot(slots, KNOWN, cx.int(known));
    Ok(text)
}

// ---- V8 CallSite objects for `Error.prepareStackTrace` ----

const CS_FN_NAME: u8 = 0;
const CS_FILE: u8 = 1;
const CS_LINE: u8 = 2;
const CS_COL: u8 = 3;
const CS_FLAGS: u8 = 4;
const CS_RAW: u8 = 5;
const CS_SLOTS: u8 = 6;

const CS_NATIVE: i32 = 1;
const CS_CTOR: i32 = 2;
const CS_TOPLEVEL: i32 = 4;
const CS_ASYNC: i32 = 8;

fn build_call_sites<'s, S: Store>(cx: &'s Scope<'_, S>, suffix: Local<'s>) -> Out<'s> {
    let list = cx.array()?;
    if !cx.is_string(suffix) {
        return Ok(list);
    }
    let proto = call_site_proto(cx)?;
    let raw = String::from_utf16_lossy(&cx.units(suffix));
    for (i, line) in raw.strip_prefix("\n    at ").into_iter().flat_map(|s| s.split("\n    at ")).enumerate() {
        let each = cx.child();
        let site = make_call_site(&each, proto, line)?;
        each.define(list, Key::Index(i as u32), site, Attrs::DATA)?;
    }
    Ok(list)
}

fn call_site_proto<'s, S: Store>(cx: &'s Scope<'_, S>) -> Out<'s> {
    let proto = cx.object_with(cx.at(intrinsic::OBJECT_PROTO), Class::Ordinary, 0)?;
    members(
        cx,
        proto,
        &[
            built("getThis", 0, cs_undef::<S>),
            built("getTypeName", 0, cs_null::<S>),
            built("getFunction", 0, cs_undef::<S>),
            built("getFunctionName", 0, cs_slot::<CS_FN_NAME, S>),
            built("getMethodName", 0, cs_null::<S>),
            built("getFileName", 0, cs_slot::<CS_FILE, S>),
            built("getLineNumber", 0, cs_slot::<CS_LINE, S>),
            built("getColumnNumber", 0, cs_slot::<CS_COL, S>),
            built("getEvalOrigin", 0, cs_undef::<S>),
            built("isToplevel", 0, cs_flag::<CS_TOPLEVEL, S>),
            built("isEval", 0, cs_false::<S>),
            built("isNative", 0, cs_flag::<CS_NATIVE, S>),
            built("isConstructor", 0, cs_flag::<CS_CTOR, S>),
            built("isAsync", 0, cs_flag::<CS_ASYNC, S>),
            built("isPromiseAll", 0, cs_false::<S>),
            built("getPromiseIndex", 0, cs_null::<S>),
            built("toString", 0, cs_slot::<CS_RAW, S>),
        ],
    )?;
    Ok(proto)
}

fn make_call_site<'s, S: Store>(cx: &'s Scope<'_, S>, proto: Local<'s>, line: &str) -> Out<'s> {
    let site = cx.object_with(proto, Class::Ordinary, CS_SLOTS)?;
    let mut rest = line;
    let mut flags = 0;
    if let Some(after) = rest.strip_prefix("async ") {
        flags |= CS_ASYNC;
        rest = after;
    }
    if let Some(after) = rest.strip_prefix("new ") {
        flags |= CS_CTOR;
        rest = after;
    }
    let (fn_name, file, line_no, col_no) = if let Some(name) = rest.strip_suffix(" (<anonymous>)") {
        flags |= CS_NATIVE;
        (if name.is_empty() { None } else { Some(name) }, None, None, None)
    } else if let Some(inner) = rest.strip_suffix(')') {
        if let Some((name, loc)) = inner.rsplit_once(" (") {
            let (f, l, c) = parse_location(loc);
            (if name.is_empty() { None } else { Some(name) }, Some(f), l, c)
        } else {
            let (f, l, c) = parse_location(rest);
            (None, Some(f), l, c)
        }
    } else {
        let (f, l, c) = parse_location(rest);
        (None, Some(f), l, c)
    };
    if fn_name.is_none() && (flags & (CS_NATIVE | CS_CTOR)) == 0 {
        flags |= CS_TOPLEVEL;
    }
    let fn_val = match fn_name { Some(s) => cx.string(s)?, None => cx.null() };
    let file_val = match file { Some(s) => cx.string(s)?, None => cx.null() };
    let line_val = match line_no { Some(n) => cx.int(n), None => cx.null() };
    let col_val = match col_no { Some(n) => cx.int(n), None => cx.null() };
    cx.set_slot(site, CS_FN_NAME, fn_val);
    cx.set_slot(site, CS_FILE, file_val);
    cx.set_slot(site, CS_LINE, line_val);
    cx.set_slot(site, CS_COL, col_val);
    cx.set_slot(site, CS_FLAGS, cx.int(flags));
    cx.set_slot(site, CS_RAW, cx.string(line)?);
    Ok(site)
}

fn parse_location(loc: &str) -> (&str, Option<i32>, Option<i32>) {
    if let Some((before_col, col_s)) = loc.rsplit_once(':') {
        if let Ok(col) = col_s.parse::<i32>() {
            if let Some((file, line_s)) = before_col.rsplit_once(':') {
                if let Ok(line) = line_s.parse::<i32>() {
                    return (file, Some(line), Some(col));
                }
            }
        }
    }
    (loc, None, None)
}

fn cs_undef<'s, S: Store>(cx: &'s Scope<'_, S>, _: Args<'s>) -> Out<'s> { Ok(cx.undefined()) }
fn cs_null<'s, S: Store>(cx: &'s Scope<'_, S>, _: Args<'s>) -> Out<'s> { Ok(cx.null()) }
fn cs_false<'s, S: Store>(cx: &'s Scope<'_, S>, _: Args<'s>) -> Out<'s> { Ok(cx.boolean(false)) }

fn cs_slot<'s, const SLOT: u8, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let this = args.this();
    if cx.is_object(this) && cx.class(this) == Class::Ordinary {
        cx.slot(this, SLOT)
    } else {
        Ok(cx.undefined())
    }
}

fn cs_flag<'s, const MASK: i32, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let this = args.this();
    if cx.is_object(this) && cx.class(this) == Class::Ordinary {
        let bits = cx.to_number(cx.slot(this, CS_FLAGS)?)? as i32;
        Ok(cx.boolean((bits & MASK) != 0))
    } else {
        Ok(cx.boolean(false))
    }
}

/// The first line of a stack: the name as it is now, and an error's message as it was when the error was made.
fn first_line<S: Store>(cx: &Scope<'_, S>, owner: Local, slots: Local) -> Result<Vec<u16>, Halt> {
    let name = text_of(cx, owner, names::NAME, "Error")?;
    let scope = cx.child();
    let kept = scope.slot(slots, MESSAGE)?;
    let message = if scope.is_string(kept) {
        scope.units(kept)
    } else if scope.class(owner) == Class::Error && !crate::message::in_our_words(cx) {
        return Err(Halt::Unsupported("the message an error was made with"));
    } else {
        text_of(&scope, owner, names::MESSAGE, "")?
    };
    joined_string(cx, name, message)
}

/// The setter that goes with [`stack`]: the object keeps the value, whatever has become of its property.
fn set_stack<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if let Some((_, slots)) = owner_of(cx, args.this())? {
        cx.set_slot(slots, STACK, args.get(0));
        cx.set_slot(slots, KNOWN, cx.int(SETTLED));
    }
    Ok(cx.undefined())
}
