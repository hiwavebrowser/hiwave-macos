//! `console`. What becomes of a message is the host's ([`sg_vm::Host::console`]); here is what a program can notice
//! of making it: which properties of the values are read, in which order, and which errors come through.
//!
//! As in V8 the text of a message is made of every value, and an error while a value is read costs that value only.
//! Before that some methods look for specifiers (`%s`) in the first value, and there an error does come through.
use crate::message::{symbol_text, wrong_method, wrong_value};
use crate::string::text::{length, work};
use crate::{absent, global, kept, Out};
use sg_vm::{intrinsic, names, Args, Attrs, Class, ErrorKind, Halt, Key, Kind, Local, NativeFn, Scope, Store};

// Slot 0 of every function here is one object no program sees, with these slots.
/// How often each label was counted, and when each running timer began: objects without a prototype.
const COUNTS: u8 = 0;
const TIMERS: u8 = 1;
/// These functions as the realm made them, whatever the names hold later.
const FUNCTION_TEXT: u8 = 2;
const PARSE_INT: u8 = 3;
const PARSE_FLOAT: u8 = 4;
/// The `run` of every task.
const RUN: u8 = 5;
const SLOTS: u8 = 6;

/// How many elements of arrays are read for one value, and how many arrays in one another.
const MOST_ELEMENTS: u32 = 10_000;
const MOST_ARRAYS: usize = 33;
/// The text handed to the host ends here, however long the values are.
const MOST_TEXT: usize = 1 << 20;

#[derive(Clone, Copy)]
struct Method {
    name: &'static str,
    /// Whether specifiers count.
    formats: bool,
    /// What the message says when there are no values. Without this there is no message then.
    alone: Option<&'static str>,
}

const fn plain(name: &'static str, formats: bool) -> Method {
    Method { name, formats, alone: None }
}

const fn speaking(name: &'static str, formats: bool, alone: &'static str) -> Method {
    Method { name, formats, alone: Some(alone) }
}

/// The methods that only make a message of their values.
const SAYING: [Method; 13] = [
    plain("debug", true),
    plain("error", true),
    plain("info", true),
    plain("log", true),
    plain("warn", true),
    plain("dir", false),
    plain("dirxml", false),
    plain("table", false),
    speaking("trace", true, "console.trace"),
    speaking("group", true, "console.group"),
    speaking("groupCollapsed", true, "console.groupCollapsed"),
    speaking("groupEnd", false, "console.groupEnd"),
    speaking("clear", false, "console.clear"),
];

/// The methods that only convert a label.
const LABELLED: [&str; 3] = ["profile", "profileEnd", "timeStamp"];

/// After the functions it keeps are there.
pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let state = cx.object_with(cx.null(), Class::Ordinary, SLOTS)?;
    cx.set_slot(state, COUNTS, cx.object_with(cx.null(), Class::Ordinary, 0)?);
    cx.set_slot(state, TIMERS, cx.object_with(cx.null(), Class::Ordinary, 0)?);
    cx.set_slot(state, FUNCTION_TEXT, cx.get(cx.at(intrinsic::FUNCTION_PROTO), names::TO_STRING)?);
    cx.set_slot(state, PARSE_INT, cx.get_named(cx.at(intrinsic::GLOBAL), "parseInt")?);
    cx.set_slot(state, PARSE_FLOAT, cx.get_named(cx.at(intrinsic::GLOBAL), "parseFloat")?);
    cx.set_slot(state, RUN, cx.function("run", 0, run::<S>)?);

    let console = cx.object_with(cx.object()?, Class::Ordinary, 0)?;
    let functions: [(&str, Option<NativeFn<S>>); 24] = [
        ("debug", Some(say::<0, S>)),
        ("error", Some(say::<1, S>)),
        ("info", Some(say::<2, S>)),
        ("log", Some(say::<3, S>)),
        ("warn", Some(say::<4, S>)),
        ("dir", Some(say::<5, S>)),
        ("dirxml", Some(say::<6, S>)),
        ("table", Some(say::<7, S>)),
        ("trace", Some(say::<8, S>)),
        ("group", Some(say::<9, S>)),
        ("groupCollapsed", Some(say::<10, S>)),
        ("groupEnd", Some(say::<11, S>)),
        ("clear", Some(say::<12, S>)),
        ("count", Some(count::<S>)),
        ("countReset", Some(count_reset::<S>)),
        ("assert", Some(assert::<S>)),
        ("profile", Some(labelled::<0, S>)),
        ("profileEnd", Some(labelled::<1, S>)),
        ("time", Some(time::<S>)),
        ("timeLog", Some(time_log::<S>)),
        ("timeEnd", Some(time_end::<S>)),
        ("timeStamp", Some(labelled::<2, S>)),
        ("context", None),
        ("createTask", Some(create_task::<S>)),
    ];
    for (name, function) in functions {
        let each = cx.child();
        let key = each.key(name)?;
        if let Some(function) = function {
            let f = each.closure(name, 0, function, false, 1)?;
            each.set_slot(f, 0, state);
            each.define(console, key, f, Attrs::DATA)?;
        } else {
            absent(&each, console, &[name])?;
            if let Some((attrs, getter, setter)) = each.own(console, key)? {
                each.define_accessor(console, key, getter, setter, attrs.with(Attrs::ENUMERABLE))?;
            }
        }
    }
    // The browser's, not the language's: a program that reads or assigns it stops.
    let not_built = cx.at(intrinsic::NOT_BUILT);
    cx.define_accessor(console, cx.key("memory")?, not_built, not_built, Attrs::ENUMERABLE.with(Attrs::CONFIGURABLE))?;
    cx.define(console, Key::TO_STRING_TAG, cx.string("console")?, Attrs::CONFIGURABLE)?;
    global(&cx, "console", console)
}

fn say<'s, const WHICH: usize, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let Method { name, formats, alone } = SAYING[WHICH];
    let state = cx.slot(args.callee(), 0)?;
    let mut values: Vec<Local> = args.iter().collect();
    if formats {
        format(cx, state, &mut values)?;
    }
    match (values.is_empty(), alone) {
        (true, None) => {}
        (true, Some(alone)) => cx.console(name, &units(alone)),
        (false, _) => {
            let mut text = Vec::new();
            message(cx, state, &values, &mut text)?;
            cx.console(name, &text);
        }
    }
    Ok(cx.undefined())
}

fn assert<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if cx.to_boolean(args.get(0)) {
        return Ok(cx.undefined());
    }
    let state = cx.slot(args.callee(), 0)?;
    let mut values: Vec<Local> = args.iter().skip(1).collect();
    format(cx, state, &mut values)?;
    let mut text = Vec::new();
    if values.is_empty() {
        text = units("console.assert");
    } else {
        message(cx, state, &values, &mut text)?;
    }
    cx.console("assert", &text);
    Ok(cx.undefined())
}

// ---- labels ----

/// The label a method is called with, as text and as the key it has among the labels.
struct Label<'s> {
    text: Vec<u16>,
    key: Key,
    /// What converting the argument threw.
    error: Option<Local<'s>>,
}

/// As in V8 an argument that cannot be converted means `default`: the method does what it does for that label, and
/// the error is thrown after it.
fn label<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>) -> Result<Label<'s>, Halt> {
    let (mut label, mut error) = (None, None);
    if !cx.is_undefined(args.get(0)) {
        match cx.to_string(args.get(0)) {
            Ok(text) => label = Some(text),
            Err(Halt::Throw) => error = Some(cx.caught()?),
            Err(halt) => return Err(halt),
        }
    }
    let label = match label {
        Some(label) => label,
        None => cx.string("default")?,
    };
    let mut text = Vec::new();
    push(cx, label, &mut text)?;
    Ok(Label { text, key: cx.to_key(label)?, error })
}

/// The end of a method with a label.
fn done<'s, S: Store>(cx: &'s Scope<'_, S>, error: Option<Local<'s>>) -> Out<'s> {
    match error {
        Some(error) => Err(cx.throw(error)),
        None => Ok(cx.undefined()),
    }
}

/// What is known of the label `key`, a number.
fn known<S: Store>(cx: &Scope<'_, S>, labels: Local, key: Key) -> Result<Option<f64>, Halt> {
    let scope = cx.child();
    match scope.own(labels, key)? {
        Some((_, value, _)) => scope.to_number(value).map(Some),
        None => Ok(None),
    }
}

fn around(before: &str, label: &[u16], after: &str) -> Vec<u16> {
    [&units(before)[..], label, &units(after)[..]].concat()
}

fn labels<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, slot: u8) -> Out<'s> {
    cx.slot(cx.slot(args.callee(), 0)?, slot)
}

fn labelled<'s, const WHICH: usize, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let Label { text, error, .. } = label(cx, &args)?;
    cx.console(LABELLED[WHICH], &text);
    done(cx, error)
}

fn count<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let Label { text: label, key, error } = label(cx, &args)?;
    let counts = labels(cx, &args, COUNTS)?;
    let now = known(cx, counts, key)?.unwrap_or(0.0) + 1.0;
    cx.define(counts, key, cx.number(now), Attrs::DATA)?;
    cx.console("count", &around("", &label, &format!(": {now}")));
    done(cx, error)
}

fn count_reset<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let Label { text: label, key, error } = label(cx, &args)?;
    let counts = labels(cx, &args, COUNTS)?;
    if known(cx, counts, key)?.is_some() {
        cx.define(counts, key, cx.int(0), Attrs::DATA)?;
    } else {
        cx.console("countReset", &around("Count for '", &label, "' does not exist"));
    }
    done(cx, error)
}

/// The host's clock, or a clock that stands still where there is no host: then nobody is told the time either.
fn clock<S: Store>(cx: &Scope<'_, S>) -> f64 {
    cx.now().unwrap_or(0.0)
}

fn time<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let Label { text: label, key, error } = label(cx, &args)?;
    let timers = labels(cx, &args, TIMERS)?;
    if known(cx, timers, key)?.is_some() {
        cx.console("time", &around("Timer '", &label, "' already exists"));
    } else {
        cx.define(timers, key, cx.number(clock(cx)), Attrs::DATA)?;
    }
    done(cx, error)
}

/// `timeLog`: the values after the label are read only when there is such a timer.
fn time_log<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let Label { text: label, key, mut error } = label(cx, &args)?;
    let timers = labels(cx, &args, TIMERS)?;
    let Some(began) = known(cx, timers, key)? else {
        cx.console("timeLog", &around("Timer '", &label, "' does not exist"));
        return done(cx, error);
    };
    let mut text = around("", &label, &format!(": {} ms", clock(cx) - began));
    if args.len() > 1 {
        text.push(u16::from(b' '));
        let values: Vec<Local> = args.iter().skip(1).collect();
        message(cx, cx.slot(args.callee(), 0)?, &values, &mut text)?;
        // In V8 the label's error is lost with those of the values.
        error = None;
    }
    cx.console("timeLog", &text);
    done(cx, error)
}

fn time_end<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let Label { text: label, key, error } = label(cx, &args)?;
    let timers = labels(cx, &args, TIMERS)?;
    let text = match known(cx, timers, key)? {
        Some(began) => {
            cx.delete(timers, key)?;
            around("", &label, &format!(": {} ms", clock(cx) - began))
        }
        None => around("Timer '", &label, "' does not exist"),
    };
    cx.console("timeEnd", &text);
    done(cx, error)
}

// ---- tasks ----

/// `createTask(name)`: an object whose `run` calls a function. The name is for the debugger, which would show the
/// task among the calls that led to the function.
fn create_task<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let name = args.get(0);
    if !cx.is_string(name) || length(cx, name) == 0 {
        return Err(cx.error(ErrorKind::Error, "First argument must be a non-empty string."));
    }
    let task = cx.object_with(cx.at(intrinsic::OBJECT_PROTO), Class::ConsoleTask, 0)?;
    let run = cx.slot(cx.slot(args.callee(), 0)?, RUN)?;
    cx.define(task, cx.key("run")?, run, Attrs::DATA)?;
    Ok(task)
}

fn run<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (this, function) = (args.this(), args.get(0));
    if !cx.is_callable(function) {
        return Err(cx.error(ErrorKind::Error, "First argument must be a function."));
    }
    if !cx.is_object(this) || cx.class(this) != Class::ConsoleTask {
        return Err(cx.error(ErrorKind::Error, "'run' called with illegal receiver."));
    }
    cx.call(function, cx.undefined(), &[])
}

// ---- specifiers ----

/// Where the text goes on after the next specifier at or after `from`, and that specifier's letter.
fn specifier<S: Store>(cx: &Scope<'_, S>, text: Local, from: usize) -> Result<Option<(usize, u8)>, Halt> {
    cx.charge(work(length(cx, text)))?;
    Ok(cx.store().with_string(cx.peek(text), |units| {
        let at = from + units.get(from..)?.iter().position(|&unit| unit == u16::from(b'%'))?;
        // Any other unit is no letter that means something.
        units.get(at + 1).map(|&letter| (at + 2, u8::try_from(letter).unwrap_or(0)))
    }))
}

/// Converts the values that the specifiers in the first one take: each the next, whatever that is. The text a `%s`
/// puts in is gone through itself before the rest of the text it stands in.
fn format<'s, S: Store>(cx: &'s Scope<'_, S>, state: Local, values: &mut [Local<'s>]) -> Result<(), Halt> {
    let Some(&first) = values.first() else { return Ok(()) };
    if !cx.is_string(first) {
        return Ok(());
    }
    let (mut texts, mut next) = (vec![(first, 0)], 1);
    while next < values.len() {
        let Some((text, from)) = texts.pop() else { return Ok(()) };
        let Some((after, letter)) = specifier(cx, text, from)? else { continue };
        texts.push((text, after));
        let value = values[next];
        match letter {
            b's' => {
                let converted = if cx.kind(value) == Kind::Symbol {
                    cx.string_units(&symbol_text(cx, value)?)?
                } else {
                    match text_of(cx, state, value, false)? {
                        Some(text) => text,
                        // Its source may hold specifiers.
                        None if next + 1 < values.len() => return Err(Halt::Unsupported("a function's source text")),
                        None => cx.string(UNKNOWN)?,
                    }
                };
                values[next] = converted;
                texts.push((converted, 0));
            }
            b'd' | b'i' | b'f' => {
                values[next] = if cx.kind(value) == Kind::Symbol {
                    cx.number(f64::NAN)
                } else {
                    let parse = cx.slot(state, if letter == b'f' { PARSE_FLOAT } else { PARSE_INT })?;
                    // The source of a function is no number, whatever it is.
                    let text = text_of(cx, state, value, letter != b'f')?;
                    cx.call(parse, cx.undefined(), &[text.unwrap_or(cx.undefined())])?
                };
            }
            b'o' | b'O' | b'c' | b'_' => {}
            _ => continue,
        }
        next += 1;
    }
    Ok(())
}

// ---- messages ----

/// Stands for a function whose source text is not known here.
const UNKNOWN: &str = "function";

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// Adds text to a message, as far as there is room.
fn put(text: &mut Vec<u16>, units: &[u16]) {
    let room = MOST_TEXT.saturating_sub(text.len());
    text.extend(&units[..units.len().min(room)]);
}

/// Adds a string of the program to a message.
fn push<S: Store>(cx: &Scope<'_, S>, string: Local, text: &mut Vec<u16>) -> Result<(), Halt> {
    cx.charge(work(length(cx, string).min(MOST_TEXT)))?;
    cx.store().with_string(cx.peek(string), |units| put(text, units));
    Ok(())
}

/// The values one after another. What is read of them is what V8 reads.
fn message<S: Store>(cx: &Scope<'_, S>, state: Local, values: &[Local], text: &mut Vec<u16>) -> Result<(), Halt> {
    for (i, &value) in values.iter().enumerate() {
        let each = cx.child();
        each.charge(1)?;
        if i > 0 {
            put(text, &[u16::from(b' ')]);
        }
        let start = text.len();
        let mut shown = Shown { state, text: &mut *text, left: MOST_ELEMENTS, failed: false };
        let whole = if each.is_nullish(value) {
            put(shown.text, &units(if each.is_undefined(value) { "undefined" } else { "null" }));
            true
        } else {
            shown.add(&each, value, None)? && !shown.failed
        };
        if !whole {
            text.truncate(start);
        }
    }
    Ok(())
}

/// The arrays a value is inside of, the innermost first.
struct Inside<'a> {
    array: Local<'a>,
    outer: Option<&'a Inside<'a>>,
}

/// One value on its way into a message.
struct Shown<'t> {
    state: Local<'t>,
    text: &'t mut Vec<u16>,
    /// How many more elements may be read.
    left: u32,
    /// There was an error, and so the value will have no text.
    failed: bool,
}

impl Shown<'_> {
    /// Adds what is not `undefined` or `null`. `false` ends the whole value, which has no text then. As in V8 an error
    /// does not do that by itself: the next text to add does, after what it is made of was read.
    fn add<'s, S: Store>(&mut self, cx: &'s Scope<'_, S>, value: Local<'s>, inside: Option<&Inside>) -> Result<bool, Halt> {
        if !cx.is_object(value) {
            return self.primitive(cx, value);
        }
        match cx.class(value) {
            Class::Array => self.array(cx, value, inside),
            Class::Boolean | Class::Number | Class::String | Class::Symbol | Class::BigInt => {
                self.primitive(cx, cx.slot(value, 0)?)
            }
            Class::Error | Class::Date => self.converted(cx, value),
            _ if cx.is_callable(value) => self.converted(cx, value),
            _ => match caught(cx, cx.call(cx.at(kept::OBJECT_TO_STRING), value, &[]))? {
                Some(tagged) => push(cx, tagged, self.text).map(|()| !self.failed),
                None => {
                    self.failed = true;
                    self.converted(cx, value)
                }
            },
        }
    }

    fn primitive<'s, S: Store>(&mut self, cx: &'s Scope<'_, S>, value: Local<'s>) -> Result<bool, Halt> {
        match cx.kind(value) {
            Kind::Symbol => put(self.text, &symbol_text(cx, value)?),
            Kind::BigInt => {
                push(cx, cx.to_string(value)?, self.text)?;
                put(self.text, &[u16::from(b'n')]);
            }
            _ => push(cx, cx.to_string(value)?, self.text)?,
        }
        Ok(!self.failed)
    }

    fn converted<'s, S: Store>(&mut self, cx: &'s Scope<'_, S>, value: Local<'s>) -> Result<bool, Halt> {
        match caught(cx, text_of(cx, self.state, value, false))? {
            Some(Some(text)) => push(cx, text, self.text)?,
            Some(None) => put(self.text, &units(UNKNOWN)),
            None => self.failed = true,
        }
        Ok(!self.failed)
    }

    fn array<S: Store>(&mut self, cx: &Scope<'_, S>, array: Local, inside: Option<&Inside>) -> Result<bool, Halt> {
        let mut depth = 0;
        let mut outer = inside;
        while let Some(one) = outer {
            if cx.same(one.array, array) {
                return Ok(true);
            }
            depth += 1;
            outer = one.outer;
        }
        let length = cx.array_length(array);
        if length > self.left || depth == MOST_ARRAYS {
            return Ok(false);
        }
        self.left -= length;
        // The length is the one there was before the elements' getters ran.
        for i in 0..length {
            let each = cx.child();
            each.charge(1)?;
            if i > 0 {
                put(self.text, &[u16::from(b',')]);
            }
            match caught(&each, each.get(array, Key::Index(i)))? {
                Some(element) if each.is_nullish(element) => {}
                Some(element) => {
                    if !self.add(&each, element, Some(&Inside { array, outer: inside }))? {
                        return Ok(false);
                    }
                }
                None => self.failed = true,
            }
        }
        Ok(true)
    }
}

/// `None` in place of an error the program threw, which nobody hears of.
fn caught<T, S: Store>(cx: &Scope<'_, S>, result: Result<T, Halt>) -> Result<Option<T>, Halt> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(Halt::Throw) => {
            cx.caught()?;
            Ok(None)
        }
        Err(halt) => Err(halt),
    }
}

/// `ToString(value)`, or `None` where that is the source text of a function of the program, which the engine does
/// not keep: everything the program could notice has happened then.
fn text_of<'s, S: Store>(cx: &'s Scope<'_, S>, state: Local, value: Local<'s>, named: bool) -> Result<Option<Local<'s>>, Halt> {
    if !cx.is_object(value) {
        return cx.to_string(value).map(Some);
    }
    let not_primitive = || cx.type_error("Cannot convert object to primitive value");
    let convert = cx.get(value, Key::TO_PRIMITIVE)?;
    if !cx.is_nullish(convert) {
        if !cx.is_callable(convert) {
            // `named`: the error of `%d` and `%i` says whose method it was, any other only what it is.
            let wrong = if named { wrong_method(cx, convert, Key::TO_PRIMITIVE, value) } else { wrong_value(cx, convert, " is not a function") };
            return Err(wrong);
        }
        let made = cx.call(convert, value, &[cx.string("string")?])?;
        return if cx.is_object(made) { Err(not_primitive()) } else { cx.to_string(made).map(Some) };
    }
    let source = cx.is_callable(value) && cx.native_name(value).is_none();
    for name in [names::TO_STRING, names::VALUE_OF] {
        let convert = cx.get(value, name)?;
        if source && cx.same(convert, cx.slot(state, FUNCTION_TEXT)?) {
            return Ok(None);
        }
        if cx.is_callable(convert) {
            let made = cx.call(convert, value, &[])?;
            if !cx.is_object(made) {
                return cx.to_string(made).map(Some);
            }
        }
    }
    Err(not_primitive())
}
