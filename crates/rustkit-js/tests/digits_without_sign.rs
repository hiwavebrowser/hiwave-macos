//! Digits have no sign of their own: `"\x+1"`, `/\u+041/u`, `Number("0x+1")` and `BigInt("0x-1")` are not numbers.
//! Rust's number parsers take a sign there (and num-bigint an underscore between digits), so every place that hands
//! them a script's text checks the digits first. See `third_party/boa_engine/patches/digits-without-sign.md`.
//!
//! Expected values: Chrome for Testing 148.0.7778.216. Run by
//! `cargo test -p rustkit-js --test digits_without_sign`.

#![cfg(feature = "boa")]
use rustkit_js::{JsRuntime, JsValue};

/// A program, and its value in Chrome (a string as JSON, a BigInt with its `n`) or the name of what it throws.
const AS_CHROME: &[(&str, &str)] = &[
    // Strings.
    (r#""\x41""#, r#""A""#),
    (r#""\x+1""#, "SyntaxError"),
    (r#""\x1+""#, "SyntaxError"),
    (r#""\x-1""#, "SyntaxError"),
    (r#""\u0041""#, r#""A""#),
    (r#""\u+041""#, "SyntaxError"),
    (r#""\u-041""#, "SyntaxError"),
    (r#""\u004+""#, "SyntaxError"),
    (r#""\u{41}""#, r#""A""#),
    (r#""\u{+41}""#, "SyntaxError"),
    (r#""\u{-41}""#, "SyntaxError"),
    (r#""\u{4_1}""#, "SyntaxError"),
    (r#""\u{}""#, "SyntaxError"),
    (r#""\u{000000000041}""#, r#""A""#),
    (r#""\u{+10FFFF}""#, "SyntaxError"),
    (r#""\u{110000}""#, "SyntaxError"),
    // Templates, and tagged ones, where a wrong escape is undefined.
    (r#"`\x+1`"#, "SyntaxError"),
    (r#"`\u+041`"#, "SyntaxError"),
    (r#"`\u{+41}`"#, "SyntaxError"),
    (r#"(s => s[0] + "|" + s.raw[0])`\x+1`"#, r#""undefined|\\x+1""#),
    (r#"(s => s[0] + "|" + s.raw[0])`\u+041`"#, r#""undefined|\\u+041""#),
    (r#"(s => s[0] + "|" + s.raw[0])`\u{+41}`"#, r#""undefined|\\u{+41}""#),
    (r#"(s => s[0] + "|" + s.raw[0])`\x41\u0041\u{41}`"#, r#""AAA|\\x41\\u0041\\u{41}""#),
    // Names.
    (r#"var \u0061b = 1; ab"#, "1"),
    (r#"var \u+061b = 1; ab"#, "SyntaxError"),
    (r#"var \u{61}b = 1; ab"#, "1"),
    (r#"var \u{+61}b = 1; ab"#, "SyntaxError"),
    (r#"var a\u+062 = 1; ab"#, "SyntaxError"),
    (r#"({ \u+061: 1 }).a"#, "SyntaxError"),
    (r#"({ a: 1 }).\u{+61}"#, "SyntaxError"),
    (r#"class P { #\u+061 = 1; }"#, "SyntaxError"),
    // Number literals.
    ("0x+1", "SyntaxError"),
    ("0b+1", "SyntaxError"),
    ("0o+1", "SyntaxError"),
    ("0x1_0", "16"),
    ("0x_1", "SyntaxError"),
    ("0x1_", "SyntaxError"),
    ("1_0", "10"),
    ("1__0", "SyntaxError"),
    ("1e+1_0", "10000000000"),
    ("1e+_1", "SyntaxError"),
    ("0x+1n", "SyntaxError"),
    ("1_0n", "10n"),
    // Regular expressions without a flag: a wrong escape is the letter.
    (r#"/^\x+1$/.test("xx1")"#, "true"),
    (r#"/^\x+1$/.test("\x01")"#, "false"),
    (r#"/^\u+041$/.test("uu041")"#, "true"),
    (r#"/^\u+041$/.test("A")"#, "false"),
    (r#"/^[\u+041]+$/.test("+0u41")"#, "true"),
    (r#"/^\u0041$/.test("A")"#, "true"),
    (r#"/^\uD83D\u0041$/.test("\uD83DA")"#, "true"),
    (r#"/^\uD83D\uDE00$/.test("\u{1F600}")"#, "true"),
    (r#"/^\uD83D\u+E00$/.test("\uD83DuuE00")"#, "true"),
    (r#"/^[\uD83D\u0041]$/.test("A")"#, "true"),
    // And with one, where it is an error.
    (r#"/\x+1/u"#, "SyntaxError"),
    (r#"/\u+041/u"#, "SyntaxError"),
    (r#"/\u{+41}/u"#, "SyntaxError"),
    (r#"/\u{+41}/v"#, "SyntaxError"),
    (r#"/^\u{41}$/u.test("A")"#, "true"),
    (r#"/^\uD83D\uDE00$/u.test("\u{1F600}")"#, "true"),
    (r#"/^\uD83D\uD83D\uDE00$/u.test("\uD83D\u{1F600}")"#, "true"),
    (r#"/^\uD83D\u0041$/u.test("\uD83DA")"#, "true"),
    (r#"/\uD83D\u+E00/u"#, "SyntaxError"),
    // Without `u` or `v` a pattern is code units: two escapes are two characters, and `\u{` is a `u` and a brace.
    (r"/\uD83D\uDE00/.test('\u{1F600}')", "true"),
    (r"/[\uD83D\uDE00]/.test('\u{1F600}')", "true"),
    (r"/^[\uD83D\uDE00]$/.test('\u{1F600}')", "false"),
    (r"/^[\uD83D\uDE00]$/.test('\uDE00')", "true"),
    (r"/\uD83D\uDE00/i.test('\u{1F600}')", "true"),
    (r"/^\uD83D\uDE00+$/.test('\uD83D\uDE00\uDE00')", "true"),
    (r"/^(?:\uD83D\uDE00)+$/.test('\u{1F600}\u{1F600}')", "true"),
    (r"'a\u{1F600}b'.replace(/\uD83D\uDE00/g, 'x')", r#""axb""#),
    (r"/\uD83D\uDE00/.exec('a\u{1F600}').index", "1"),
    (r"/^(?:\uD83C[\uDF00-\uDFFF]|\uD83D[\uDC00-\uDE4F])$/.test('\u{1F600}')", "true"),
    (r"/^[\uD800-\uDBFF][\uDC00-\uDFFF]$/.test('\u{1F600}')", "true"),
    (r"/^\uD83D\uDE00$/u.test('\u{1F600}')", "true"),
    (r"/^[\uD83D\uDE00]$/u.test('\u{1F600}')", "true"),
    (r"/^[\uD83D\uDE00]$/v.test('\u{1F600}')", "true"),
    (r"/^\uD83D\uDE00+$/u.test('\u{1F600}\u{1F600}')", "true"),
    (r"/(?<\uD835\uDC9C>x)/.exec('x').groups['\u{1D49C}']", r#""x""#),
    (r"/(?<\uD835\uDC9C>x)/u.exec('x').groups['\u{1D49C}']", r#""x""#),
    (r"/(?<\uD835\uDC9C>x)\k<\uD835\uDC9C>/.test('xx')", "true"),
    (r"/(?<\u{1D49C}>x)\k<\uD835\uDC9C>/.test('xx')", "true"),
    (r"/(?<\uD835>x)/", "SyntaxError"),
    (r"/(?<\uDC9C>x)/", "SyntaxError"),
    (r"/^\uD83D\u{2}$/.test('\uD83Duu')", "true"),
    (r"/\uD83D\uDE00/.source", r#""\\uD83D\\uDE00""#),
    (r"'\u{1F600}'.split(/\uDE00/).length", "2"),
    (r"'\u{1F600}'.match(/\uD83D\uDE00/)[0].length", "2"),
    (r"/^\u{2}$/.test('uu')", "true"),
    (r"/^\u{2}$/.test('\x02')", "false"),
    (r"/^\u{61}$/.test('a')", "false"),
    (r"/^[\u{61}]$/.test('a')", "false"),
    (r"/^[\u{61}]+$/.test('u{61}')", "true"),
    (r"/^\u{1F600}$/.test('u{1F600}')", "true"),
    (r"/^\u{1F600}$/.test('\u{1F600}')", "false"),
    (r"/^\u{61}$/v.test('a')", "true"),
    (r"/^\u{}$/.test('u{}')", "true"),
    (r#"/(?<\u0061>x)/.exec("x").groups.a"#, r#""x""#),
    (r#"/(?<\u+061>x)/"#, "SyntaxError"),
    (r#"/(?<\u{+61}>x)/"#, "SyntaxError"),
    (r#"/(?<a\u+062>x)/"#, "SyntaxError"),
    (r#"new RegExp("\\u+041", "u")"#, "SyntaxError"),
    (r#"/^a{+1}$/.test("a{{1}")"#, "true"),
    // Text to number.
    (r#"Number("0x1F")"#, "31"),
    (r#"Number("0x+1")"#, "NaN"),
    (r#"Number("0x-1")"#, "NaN"),
    (r#"Number("0b+1")"#, "NaN"),
    (r#"Number("0o+7")"#, "NaN"),
    (r#"Number("0x1_0")"#, "NaN"),
    (r#"Number("0X+ffffffffff")"#, "NaN"),
    (r#"Number("+0x1")"#, "NaN"),
    (r#"Number("1_0")"#, "NaN"),
    (r#"Number("+1")"#, "1"),
    (r#"Number("+-1")"#, "NaN"),
    (r#"Number("-inf")"#, "NaN"),
    (r#"Number("+inf")"#, "NaN"),
    (r#"Number("-infinity")"#, "NaN"),
    (r#"Number("+INFINITY")"#, "NaN"),
    (r#"Number("inf")"#, "NaN"),
    (r#"Number("-Infinity")"#, "-Infinity"),
    (r#"Number("-i")"#, "NaN"),
    (r#"Number("-nan")"#, "NaN"),
    (r#"+"0x+1""#, "NaN"),
    (r#""0x+1" == 1"#, "false"),
    (r#"Math.max("0b+1", 0)"#, "NaN"),
    (r#"isNaN("-inf")"#, "true"),
    (r#"parseInt("0x+1")"#, "NaN"),
    (r#"parseInt("+0x1")"#, "1"),
    (r#"parseInt("+-1")"#, "NaN"),
    (r#"parseInt("0x1_0")"#, "1"),
    (r#"parseInt("+1", 2)"#, "1"),
    (r#"parseFloat("-inf")"#, "NaN"),
    (r#"parseFloat("+-1")"#, "NaN"),
    (r#"parseFloat("1_0")"#, "1"),
    // Text to BigInt.
    (r#"BigInt("0x1f")"#, "31n"),
    (r#"BigInt("0x+1")"#, "SyntaxError"),
    (r#"BigInt("0x-1")"#, "SyntaxError"),
    (r#"BigInt("0b+1")"#, "SyntaxError"),
    (r#"BigInt("0o-7")"#, "SyntaxError"),
    (r#"BigInt("0x1_0")"#, "SyntaxError"),
    (r#"BigInt("1_0")"#, "SyntaxError"),
    (r#"BigInt("+5")"#, "5n"),
    (r#"BigInt("-5")"#, "-5n"),
    (r#"BigInt("+-5")"#, "SyntaxError"),
    (r#"BigInt("-+5")"#, "SyntaxError"),
    (r#"BigInt("+")"#, "SyntaxError"),
    (r#"BigInt("-")"#, "SyntaxError"),
    (r#"BigInt("0x")"#, "SyntaxError"),
    (r#"BigInt("-0x1")"#, "SyntaxError"),
    (r#"BigInt("")"#, "0n"),
    (r#"BigInt("  12  ")"#, "12n"),
    (r#"BigInt("00012")"#, "12n"),
    (r#"1n == "0x+1""#, "false"),
    (r#"10n == "1_0""#, "false"),
    (r#"2n > "0x+1""#, "false"),
    (r#"BigInt.asIntN(8, "0b+1")"#, "SyntaxError"),
    // JSON, and escapes read by other functions.
    (r#"JSON.parse("\"\\u0041\"")"#, r#""A""#),
    (r#"JSON.parse("\"\\u+041\"")"#, "SyntaxError"),
    (r#"JSON.parse("+1")"#, "SyntaxError"),
    (r#"JSON.parse("1e+1")"#, "10"),
    (r#"JSON.parse("0x1")"#, "SyntaxError"),
    (r#"unescape("%+1%u+041")"#, r#""%+1%u+041""#),
    (r#"decodeURIComponent("%+1")"#, "URIError"),
    (r#"Object.keys(["a", "b"]).indexOf("+1") + "," + ["a", "b"]["+1"]"#, r#""-1,undefined""#),
];

const SHOW: &str = "function show(source) { try { var v = (0, eval)(source); \
     return typeof v === 'string' ? JSON.stringify(v) : typeof v === 'bigint' ? v + 'n' : Object.is(v, -0) ? '-0' : String(v); } \
     catch (e) { return e.name; } }";

fn runtime() -> JsRuntime {
    let mut runtime = JsRuntime::new().unwrap();
    runtime.evaluate_script(SHOW).unwrap();
    runtime
}

fn show(runtime: &mut JsRuntime, source: &str) -> String {
    let call = format!("show({})", serde_json::to_string(source).unwrap());
    match runtime.evaluate_script(&call) {
        Ok(JsValue::String(s)) => s,
        other => format!("?{other:?}"),
    }
}

#[test]
fn digits_have_no_sign_of_their_own() {
    let mut runtime = runtime();
    let wrong: Vec<String> = AS_CHROME
        .iter()
        .filter_map(|(source, chrome)| {
            let here = show(&mut runtime, source);
            (here != *chrome).then(|| format!("{source}: chrome {chrome}, here {here}"))
        })
        .collect();
    assert!(wrong.is_empty(), "{} of {} differ:\n{}", wrong.len(), AS_CHROME.len(), wrong.join("\n"));
}

/// Chrome prints "NaN" for a text that is no number; the engine's `format` has no NaN for text and throws. A sign or an
/// underscore after the prefix must go the same way as any other such text, not be read as a number.
#[test]
fn number_format_reads_no_sign_after_the_prefix() {
    let mut runtime = runtime();
    let refused = show(&mut runtime, "new Intl.NumberFormat('en').format('0xg')");
    for text in ["0x+1", "0x-1", "0b+1", "0o+7", "0x1_0"] {
        assert_eq!(show(&mut runtime, &format!("new Intl.NumberFormat('en').format('{text}')")), refused, "{text}");
    }
    assert_eq!(show(&mut runtime, "new Intl.NumberFormat('en').format('0x1F')"), "\"31\"");
}
