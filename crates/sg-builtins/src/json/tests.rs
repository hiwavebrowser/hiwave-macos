//! The short ways against the long ones, and that long work can be stopped.
use super::parse::read;
use super::plain::{plain, Left, Reading};
use super::stringify::{quote, write};
use super::*;
use sg_vm::model::Model;
use sg_vm::{names, Args, Class, Kind, Vm};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

const TURN: u64 = 7;

/// A realm, and the word that stops it.
fn realm(stress: u32) -> (Vm<Model>, Arc<AtomicU64>) {
    let mut vm = Vm::new(Model::new(1 << 17, stress)).unwrap();
    // The budget for the stack is counted from where a program starts, and none does here.
    vm.set_native_stack(usize::MAX);
    let word = Arc::new(AtomicU64::new(0));
    vm.set_interrupt(word.clone(), TURN);
    crate::install(&vm).unwrap();
    (vm, word)
}

const PIECES: &[&str] =
    &["a", "b", "key", "é", "\u{4e2d}", "\u{1f600}", "\\n", "\\\"", "\\\\", "\\/", "\\u0041", "\\ud83d", "\\uDE00", "\\u001f", "0", "7"];
const NUMBERS: &[&str] = &[
    "-0", "0", "-1", "1.5", "1e21", "1E-7", "-12.25e+2", "999999999", "1000000000", "2147483648", "0.1", "1e400", "5e-324",
    "123456789012345678901234567890",
];

struct Random(u64);

impl Random {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self.0 * 16807 % 2_147_483_647;
        self.0 % n
    }

    fn pick<'t>(&mut self, of: &[&'t str]) -> &'t str {
        of[self.below(of.len() as u64) as usize]
    }

    fn space(&mut self, out: &mut String) {
        let space = self.pick(&["", "", "", "", " ", "\n", "\r\n", "\t "]);
        out.push_str(space);
    }

    fn string(&mut self, out: &mut String) {
        out.push('"');
        for _ in 0..self.below(4) {
            let piece = self.pick(PIECES);
            out.push_str(piece);
        }
        out.push('"');
    }

    fn value(&mut self, out: &mut String, depth: u64) {
        self.space(out);
        match self.below(if depth == 0 { 6 } else { 10 }) {
            0 => out.push_str(self.pick(&["true", "false", "null"])),
            1 | 2 => self.string(out),
            3 => out.push_str(&self.below(100_000).to_string()),
            4 | 5 => {
                let number = self.pick(NUMBERS);
                out.push_str(number);
            }
            6 | 7 => {
                out.push('[');
                for i in 0..self.below(5) {
                    if i > 0 {
                        out.push(',');
                    }
                    self.value(out, depth - 1);
                }
                self.space(out);
                out.push(']');
            }
            _ => {
                out.push('{');
                for i in 0..self.below(5) {
                    if i > 0 {
                        out.push(',');
                    }
                    self.space(out);
                    let name = self.pick(&["\"a\"", "\"b\"", "\"name\"", "\"__proto__\"", "\"0\"", "\"10\"", "\"\"", ""]);
                    if name.is_empty() {
                        self.string(out);
                    } else {
                        out.push_str(name);
                    }
                    self.space(out);
                    out.push(':');
                    self.value(out, depth - 1);
                }
                self.space(out);
                out.push('}');
            }
        }
        self.space(out);
    }
}

/// Everything a program could tell about a value made by `parse`.
fn describe<S: Store>(cx: &Scope<'_, S>, value: Local, out: &mut String) {
    let each = cx.child();
    match each.kind(value) {
        Kind::String => out.push_str(&format!("{:?}", each.units(value))),
        Kind::Int32 | Kind::Double => out.push_str(&format!("{:x}", each.to_number(value).unwrap().to_bits())),
        Kind::Object => {
            out.push_str(&format!("{:?}(", each.class(value)));
            for key in each.own_keys(value).unwrap() {
                let one = each.child();
                let (attrs, held, _) = one.own(value, key).unwrap().unwrap();
                out.push_str(&format!("{key:?} {attrs:?} "));
                describe(&one, held, out);
            }
            out.push(')');
        }
        kind => out.push_str(&format!("{kind:?}{} ", each.to_boolean(value))),
    }
}

/// The value described, or the error's class and message.
fn outcome<S: Store>(cx: &Scope<'_, S>, done: Out<'_>) -> String {
    let mut out = String::new();
    match done {
        Ok(value) => describe(cx, value, &mut out),
        Err(Halt::Throw) => {
            let each = cx.child();
            let error = each.caught().unwrap();
            let message = each.get(error, names::MESSAGE).unwrap();
            out.push_str("throws ");
            describe(&each, message, &mut out);
        }
        Err(halt) => out = format!("{halt:?}"),
    }
    out
}

fn parsed<const FAST: bool, S: Store>(cx: &Scope<'_, S>, text: &[u16]) -> String {
    let each = cx.child();
    outcome(&each, read::<FAST, S>(&each, text, None))
}

fn written<const FAST: bool, S: Store>(cx: &Scope<'_, S>, value: Local) -> String {
    let each = cx.child();
    outcome(&each, write::<FAST, S>(&each, value, each.undefined(), each.undefined(), MAX_LENGTH))
}

/// Whether the pass over plain data goes through to the end.
fn is_plain<S: Store>(cx: &Scope<'_, S>, value: Local) -> bool {
    let to_json = cx.key("toJSON").unwrap();
    match plain(&Reading::new(cx), cx.peek(value), to_json, MAX_LENGTH) {
        Ok(_) => true,
        Err(left) => {
            assert_eq!(left, Left::NotPlain);
            false
        }
    }
}

#[test]
fn both_ways_read_and_write_the_same() {
    for (stress, texts) in [(0, 3000), (1, 150)] {
        let (vm, _word) = realm(stress);
        let cx = vm.scope();
        let mut random = Random(1 + u64::from(stress));
        let (mut good, mut bad) = (0, 0);
        for _ in 0..texts {
            let mut text = String::new();
            random.value(&mut text, 5);
            let mut text: Vec<u16> = text.encode_utf16().collect();
            let whole = parsed::<true, _>(&cx, &text);
            assert_eq!(whole, parsed::<false, _>(&cx, &text), "{}", String::from_utf16_lossy(&text));
            let each = cx.child();
            if let Ok(value) = read::<true, _>(&each, &text, None) {
                good += 1;
                assert!(is_plain(&each, value));
                assert_eq!(written::<true, _>(&each, value), written::<false, _>(&each, value), "{}", String::from_utf16_lossy(&text));
            } else {
                each.caught().unwrap();
            }
            drop(each);
            // The same text with one thing wrong with it, mostly.
            let at = random.below(text.len() as u64) as usize;
            match random.below(3) {
                0 => text.truncate(at),
                1 => drop(text.remove(at)),
                _ => text[at] = u16::from(random.pick(&["\"", "\\", "{", "}", "[", ",", ":", "1", "e", "-", "\n", "\u{1}"]).as_bytes()[0]),
            }
            let broken = parsed::<true, _>(&cx, &text);
            assert_eq!(broken, parsed::<false, _>(&cx, &text), "{}", String::from_utf16_lossy(&text));
            bad += u32::from(broken.starts_with("throws"));
        }
        assert!(good > texts / 2 && bad > texts / 4, "{good} texts were read and {bad} refused");
    }
}

/// On both sides of the depth up to which a container has a register, with something after each inner container.
#[test]
fn both_ways_read_and_write_the_same_at_every_depth() {
    for stress in [0, 1] {
        let (vm, _word) = realm(stress);
        let cx = vm.scope();
        for depth in [1, NEAR - 1, NEAR, NEAR + 1, NEAR + 2, 2 * NEAR + 5] {
            let mut text = String::from("1");
            for i in 0..depth {
                text = if i % 3 == 0 { format!("{{\"a\":{text},\"b\":{i}}}") } else { format!("[{i},{text},[{i}]]") };
            }
            // Twice, so that the registers are used again.
            let text: Vec<u16> = format!("[{text},{text}]").encode_utf16().collect();
            assert_eq!(parsed::<true, _>(&cx, &text), parsed::<false, _>(&cx, &text), "{depth}");
            let each = cx.child();
            let value = read::<true, _>(&each, &text, None).unwrap();
            // `describe` shows a string like this.
            let same = format!("{text:?}");
            assert!(written::<true, _>(&each, value) == same && written::<false, _>(&each, value) == same, "{depth}");
        }
    }
}

/// Where recursion has nearly filled the register stack: native code can count on 64 registers and no more. The
/// containers that find none free are kept on the heap, whether that is all of them or those from some depth on.
#[test]
fn both_ways_read_and_write_the_same_in_a_full_register_stack() {
    for stress in [0, 1] {
        for free in [64, 100, 200, 300, 340, 400, 500] {
            let (vm, _word) = realm(stress);
            let cx = vm.scope();
            let text: Vec<u16> = format!("{}1{}", "[0,{\"a\":".repeat(100), ",\"b\":2},[3]]".repeat(100)).encode_utf16().collect();
            while cx.store().registers().len() - cx.store().top() > free {
                register(&cx).unwrap();
            }
            // By the text alone: `describe` takes registers of its own for every level.
            let same = format!("{text:?}");
            assert!(there_and_back::<true, _>(&cx, &text).iter().all(|back| *back == same), "{free} free");
            assert!(there_and_back::<false, _>(&cx, &text).iter().all(|back| *back == same), "{free} free");
        }
    }
}

/// `text` read, then written in both ways.
fn there_and_back<const FAST: bool, S: Store>(cx: &Scope<'_, S>, text: &[u16]) -> [String; 2] {
    let each = cx.child();
    let value = read::<FAST, S>(&each, text, None).unwrap();
    [written::<true, S>(&each, value), written::<false, S>(&each, value)]
}

fn seven<'s, S: Store>(cx: &'s Scope<'_, S>, _: Args<'s>) -> Out<'s> {
    Ok(cx.int(7))
}

/// An object of `class` round `value`.
fn wrapper<'s, S: Store>(cx: &'s Scope<'_, S>, proto: usize, class: Class, value: Local) -> Local<'s> {
    let object = cx.object_with(cx.at(proto), class, 1).unwrap();
    cx.set_slot(object, 0, value);
    object
}

/// Arrays in arrays, `depth` of them, with `leaf` in the innermost.
fn nested<'s, S: Store>(cx: &'s Scope<'_, S>, depth: usize, leaf: Local) -> Local<'s> {
    let value = register(cx).unwrap();
    cx.assign(value, leaf);
    for _ in 0..depth {
        let each = cx.child();
        let outer = each.array_of(&[value]).unwrap();
        each.assign(value, outer);
    }
    value
}

#[test]
fn both_ways_write_values_no_text_makes() {
    for stress in [0, 1] {
        let (vm, _word) = realm(stress);
        let cx = vm.scope();
        let one = cx.int(1);
        let own = |object: Local, name: &str, value: Local, attrs: Attrs| cx.define(object, cx.key(name).unwrap(), value, attrs).unwrap();
        let with = |name: &str, value: Local, attrs: Attrs| {
            let object = cx.object().unwrap();
            own(object, "first", one, Attrs::DATA);
            own(object, name, value, attrs);
            own(object, "last", one, Attrs::DATA);
            object
        };
        let function = cx.function("seven", 0, seven).unwrap();
        let symbol = cx.symbol(cx.undefined()).unwrap();
        let text = cx.string("a\u{1f600}\u{1}").unwrap();

        let holes = cx.array().unwrap();
        cx.define(holes, Key::Index(3), one, Attrs::DATA).unwrap();
        let numbers = [cx.number(-0.0), cx.number(f64::NAN), cx.number(0.1), cx.int(i32::MIN)];
        let others = [function, symbol, cx.undefined(), cx.null(), text];
        let list = cx.array_of(&[numbers.as_slice(), others.as_slice()].concat()).unwrap();
        let named = cx.array_of(&[one]).unwrap();
        own(named, "name", one, Attrs::DATA);
        let by_symbol = with("x", one, Attrs::DATA);
        cx.define(by_symbol, cx.to_key(symbol).unwrap(), one, Attrs::DATA).unwrap();
        let frozen = with("x", one, Attrs::ENUMERABLE);
        cx.prevent_extensions(frozen).unwrap();
        let bare = cx.object_with(cx.null(), Class::Ordinary, 0).unwrap();
        own(bare, "x", one, Attrs::DATA);
        let below = cx.object_with(bare, Class::Ordinary, 0).unwrap();
        own(below, "y", one, Attrs::DATA);
        let error = cx.error_object(cx.at(intrinsic::ERROR_PROTO)).unwrap();
        own(error, "x", one, Attrs::DATA);
        let getter = cx.object().unwrap();
        cx.define_accessor(getter, cx.key("x").unwrap(), function, cx.undefined(), Attrs::ENUMERABLE).unwrap();
        let hidden_getter = cx.object().unwrap();
        cx.define_accessor(hidden_getter, cx.key("x").unwrap(), function, cx.undefined(), Attrs::NONE).unwrap();
        let getter_in_array = cx.array().unwrap();
        cx.define_accessor(getter_in_array, Key::Index(1), function, cx.undefined(), Attrs::ENUMERABLE).unwrap();
        let above = cx.array().unwrap();
        cx.define(above, Key::Index(0), one, Attrs::DATA).unwrap();
        let from_above = cx.object_with(above, Class::Array, 0).unwrap();
        cx.define(from_above, Key::Index(1), one, Attrs::DATA).unwrap();
        let to_json = with("toJSON", function, Attrs::HIDDEN);
        let below_to_json = cx.object_with(to_json, Class::Ordinary, 0).unwrap();
        let raw = cx.object_with(cx.null(), Class::RawJson, 0).unwrap();
        own(raw, RAW_JSON, text, Attrs::ENUMERABLE);
        let circle = cx.array().unwrap();
        cx.define(circle, Key::Index(0), circle, Attrs::DATA).unwrap();

        let values = [
            ("a string", true, text),
            ("undefined", true, cx.undefined()),
            ("a function", true, function),
            ("a symbol", true, symbol),
            ("holes", true, holes),
            ("a list of primitives", true, list),
            ("an array with a name", true, named),
            ("undefined in an object", true, with("x", cx.undefined(), Attrs::DATA)),
            ("a function in an object", true, with("x", function, Attrs::DATA)),
            ("a hidden property", true, with("x", one, Attrs::HIDDEN)),
            ("a property by a symbol", true, by_symbol),
            ("a frozen object", true, frozen),
            ("an object without a prototype", true, bare),
            ("an object whose prototype has properties", true, below),
            ("an error", true, error),
            ("a getter that is not enumerable", true, hidden_getter),
            ("true in an object", true, wrapper(&cx, intrinsic::BOOLEAN_PROTO, Class::Boolean, cx.boolean(true))),
            ("a getter", false, getter),
            ("a getter in an array", false, getter_in_array),
            ("an element of the prototype's", false, from_above),
            ("toJSON", false, to_json),
            ("toJSON in the prototype", false, below_to_json),
            ("toJSON that is no function", false, with("toJSON", one, Attrs::DATA)),
            ("a number in an object", false, wrapper(&cx, intrinsic::NUMBER_PROTO, Class::Number, one)),
            ("a string in an object", false, wrapper(&cx, intrinsic::STRING_PROTO, Class::String, text)),
            ("a symbol in an object", false, wrapper(&cx, intrinsic::SYMBOL_PROTO, Class::Symbol, symbol)),
            ("raw JSON", false, raw),
            ("a circle", false, circle),
        ];
        for (what, expected, value) in values {
            assert_eq!(is_plain(&cx, value), expected, "{what}");
            assert_eq!(written::<true, _>(&cx, value), written::<false, _>(&cx, value), "{what}");
            let inside = cx.child();
            let list = inside.array_of(&[one, value, one]).unwrap();
            assert_eq!(written::<true, _>(&inside, list), written::<false, _>(&inside, list), "{what}, in an array");
        }
    }
}

#[test]
fn both_ways_end_at_the_same_depth() {
    let (vm, _word) = realm(0);
    let cx = vm.scope();
    let function = cx.function("seven", 0, seven).unwrap();
    for (depth, throws) in [(STRINGIFY_DEPTH - 1, false), (STRINGIFY_DEPTH, false), (STRINGIFY_DEPTH + 1, true)] {
        let value = nested(&cx, depth, function);
        assert_eq!(is_plain(&cx, value), !throws);
        let text = written::<true, _>(&cx, value);
        assert_eq!(text.starts_with("throws"), throws);
        assert_eq!(text, written::<false, _>(&cx, value));
    }
    // Only the pass over plain data goes this deep.
    let deep = nested(&cx, 3 * STRINGIFY_DEPTH, cx.int(1));
    assert!(is_plain(&cx, deep) && written::<false, _>(&cx, deep).starts_with("throws"));
}

#[test]
fn both_ways_end_at_the_longest_text() {
    let (vm, _word) = realm(0);
    let cx = vm.scope();
    let one = cx.int(1);
    let text = |of: &str, n: usize| cx.string(&of.repeat(n)).unwrap();
    let keyed = cx.object().unwrap();
    cx.define(keyed, cx.to_key(text("k", 90)).unwrap(), one, Attrs::DATA).unwrap();
    // Each with the length of its text. The last unit is a quote, a bracket after another, a number.
    let values = [
        (text("a", 90), 92),
        (text("\u{1}", 90), 542),
        (cx.array_of(&[text("a", 90)]).unwrap(), 94),
        (cx.array_of(&[text("a", 90), text("\n", 90)]).unwrap(), 277),
        (nested(&cx, 50, one), 101),
        (keyed, 96),
        (cx.array_of(&[one; 60]).unwrap(), 121),
        (one, 1),
    ];
    let error = format!("throws {:?}", "Invalid string length".encode_utf16().collect::<Vec<_>>());
    for (value, length) in values {
        for (limit, throws) in [(length + 1, false), (length, false), (length - 1, true), (length / 2, true)] {
            let each = cx.child();
            let fast = outcome(&each, write::<true, _>(&each, value, each.undefined(), each.undefined(), limit));
            assert_eq!(fast == error, throws, "{length} units, {limit} allowed: {fast}");
            assert_eq!(fast, outcome(&each, write::<false, _>(&each, value, each.undefined(), each.undefined(), limit)));
        }
    }
    // One long string ends soon after the limit, not at its own end.
    for unit in [1, 97] {
        let mut out = Vec::new();
        quote(&mut out, &vec![unit; 100 * CHUNK], CHUNK, |_| Ok(())).unwrap();
        assert!((CHUNK + 1..3 * CHUNK).contains(&out.len()), "{} units", out.len());
    }
}

#[test]
fn long_work_can_be_stopped() {
    let (vm, word) = realm(0);
    let cx = vm.scope();
    let many = |piece: &str| piece.repeat(200_000);
    let texts = [
        ("one long string", format!("\"{}\"", many("a"))),
        ("escapes", format!("\"{}\"", many("\\n"))),
        ("space", format!("{}1", many(" "))),
        ("digits", many("1")),
        ("elements", format!("[{}1]", many("1,"))),
        ("depth", format!("{}{}", many("["), many("]"))),
        ("one key", format!("{{\"{}\":1}}", many("a"))),
    ];
    let mut sources: Vec<(&str, Vec<u16>)> = texts.iter().map(|(what, text)| (*what, text.encode_utf16().collect())).collect();
    for (what, source) in &sources {
        assert!(read::<true, _>(&cx.child(), source, None).is_ok(), "{what}");
    }
    let long: Vec<Local> = [0, 4, 6].iter().map(|i: &usize| read::<true, _>(&cx, &sources[*i].1, None).unwrap()).collect();
    let sparse = cx.array().unwrap();
    cx.define(sparse, Key::Index(200_000), cx.int(1), Attrs::DATA).unwrap();
    // No text, so only the looking takes time.
    let hidden = cx.object().unwrap();
    for i in 0..20_000 {
        cx.define(hidden, Key::Index(i), cx.int(1), Attrs::HIDDEN).unwrap();
    }
    let deep = nested(&cx, STRINGIFY_DEPTH - 1, cx.int(1));
    // The place of what is wrong is counted from the beginning.
    sources.push(("lines", format!("{}?", many("\n")).encode_utf16().collect()));

    word.store(TURN, Ordering::Relaxed);
    for (what, source) in &sources {
        let each = cx.child();
        assert_eq!(read::<true, _>(&each, source, None).err(), Some(Halt::Interrupted), "{what}");
        assert_eq!(read::<false, _>(&each, source, None).err(), Some(Halt::Interrupted), "{what}");
    }
    for value in long.into_iter().chain([sparse, hidden]) {
        let each = cx.child();
        assert_eq!(write::<true, _>(&each, value, each.undefined(), each.undefined(), MAX_LENGTH).err(), Some(Halt::Interrupted));
        assert_eq!(write::<false, _>(&each, value, each.undefined(), each.undefined(), MAX_LENGTH).err(), Some(Halt::Interrupted));
    }
    // An indent is most of this text.
    let each = cx.child();
    assert_eq!(write::<true, _>(&each, deep, each.undefined(), each.int(10), MAX_LENGTH).err(), Some(Halt::Interrupted));
}
