//! What one match may take to remember its way back, and the memory and the texts a match works in
//! (third_party/regress/PATCHES.md, `regex-memory` and `regex-one-byte`). The limits here are small ones the tests set.
#![cfg(feature = "boa")]
use boa_engine::{Context, Source};
use regress::{Memory, Regex, Stopped, Text};

fn never() -> bool {
    false
}

/// Each way a pattern can be matched, against a text that needs more than 64 KiB; then the same against a short one.
#[test]
fn a_match_that_needs_too_much_memory_throws_as_in_chrome() {
    let mut context = Context::default();
    context.runtime_limits_mut().set_regexp_memory(64 << 10);
    let helper = "function t(f) { try { return String(f()); } catch (e) { return (e instanceof RangeError) + ' ' + e.message; } }";
    context.eval(Source::from_bytes(helper)).unwrap();
    let mut ask = |s: &str, program: &str| {
        let program = format!("s = '{s}'.repeat(1 + 9999 * long); t(() => {program})");
        [1, 0].map(|long| {
            context
                .eval(Source::from_bytes(&format!("var s, long = {long}")))
                .unwrap();
            let value = context.eval(Source::from_bytes(&program)).unwrap();
            value
                .to_string(&mut context)
                .unwrap()
                .to_std_string_escaped()
        })
    };
    for (s, program, short) in [
        ("a", "/^(?:a|b)*$/.test(s)", "true"),
        ("a", "/^(a|b)*c/.exec(s)", "null"),
        ("a", "/^(?:a|b)*?c/.exec(s)", "null"),
        ("a", "/^(?:a|b)*$/y.test(s)", "true"),
        ("\\u{1f438}", "/^(?:.|b)*$/u.test(s)", "true"),
        ("\\u{1f438}", "/^(?:.|b)*$/.test(s)", "true"),
        ("a", "/(?=(?:a|b)*$)a/.test(s)", "true"),
        ("a", "/^(?!(?:a|b)*$)/.test(s)", "false"),
        ("a", "/(?<=^(?:a|b)*)$/.test(s)", "true"),
        ("a", "s.replace(/(?:a|b)+/g, 'x')", "x"),
        ("a", "s.match(/(?:a|b)+/g)", "a"),
        ("a", "s.split(/(?:a|b)+/)", ","),
        ("a", "s.search(/(?:a|b)+$/)", "0"),
    ] {
        assert_eq!(
            ask(s, program),
            ["true Maximum call stack size exceeded", short],
            "{program}"
        );
    }
    // What needs no way back has no limit.
    assert_eq!(ask("a", "/^a*b/.test(s)"), ["false", "false"]);
    assert_eq!(ask("ab", "/^[ab]*$/.test(s)"), ["true", "true"]);
}

/// A turn of a loop with alternatives takes 32 bytes, and one with a capture 64: where Chrome stops, at 8,258,412 and
/// 4,129,705 characters, both need 252 MiB.
#[test]
fn what_a_turn_of_a_loop_costs() {
    const MIB: usize = 1 << 20;
    for (pattern, turns) in [
        ("^(?:a|b)*$", MIB / 32),
        ("^(?:a|b)*?$", MIB / 32),
        ("^(a|b)*$", MIB / 64),
        ("^(?:ab?)*$", MIB / 16),
    ] {
        let regex = Regex::new(pattern).unwrap();
        let find = |length: usize| {
            regex.find_in(
                Text::OneByte(&vec![b'a'; length]),
                0,
                false,
                &mut Memory::with_limit(MIB),
                &never,
            )
        };
        assert_eq!(find(turns - 8), Ok(Some(0..turns - 8)), "{pattern}");
        assert_eq!(find(turns + 8), Err(Stopped::OutOfMemory), "{pattern}");
    }
}

#[test]
fn a_match_keeps_a_little_memory_for_the_next() {
    let mut memory = Memory::default();
    let regex = Regex::new("^(a|b)*$").unwrap();
    let long = vec![b'a'; 200_000];
    assert_eq!(
        regex.find_in(Text::OneByte(&long), 0, false, &mut memory, &never),
        Ok(Some(0..200_000))
    );
    assert_eq!(
        memory.captures().collect::<Vec<_>>(),
        [Some(199_999..200_000)]
    );
    assert!(
        memory.held() < 4096,
        "it gave back what the long match took: {}",
        memory.held()
    );
    let other = Regex::new("(x)?(y)|z").unwrap();
    assert_eq!(
        other.find_in(Text::OneByte(b"__y"), 0, false, &mut memory, &never),
        Ok(Some(2..3))
    );
    assert_eq!(memory.captures().collect::<Vec<_>>(), [None, Some(2..3)]);
    let held = memory.held();
    for _ in 0..100 {
        assert_eq!(
            other.find_in(Text::OneByte(b"__xy"), 1, false, &mut memory, &never),
            Ok(Some(2..4))
        );
        assert_eq!(
            regex.find_in(Text::OneByte(b"abab"), 0, false, &mut memory, &never),
            Ok(Some(0..4))
        );
    }
    assert_eq!(memory.held(), held, "short matches take nothing more");
    // Stopped, and used again.
    assert_eq!(
        regex.find_in(Text::OneByte(&long), 0, false, &mut memory, &|| true),
        Err(Stopped::Interrupted)
    );
    assert_eq!(
        regex.find_in(Text::OneByte(b"ab"), 0, false, &mut memory, &never),
        Ok(Some(0..2))
    );
}

/// One byte a character, two, and two with pairs decoded: the same text, the same answer.
#[test]
fn a_text_of_one_byte_characters_is_read_in_place() {
    let texts = [
        "",
        "a",
        "background-color: \u{e9}t\u{c9} \u{b5}\u{ff}\u{df}\u{d7}",
        "  x\t\u{a0}y\r\nZ9_k ",
        "aabbab\u{c0}\u{e0}\u{c0}",
    ];
    let patterns = [
        "",
        "^",
        "$",
        "\\s+",
        "[^\\s]",
        "\\w+$",
        "\\bk",
        ".",
        "[\\s\\S]*?z",
        "\u{e9}",
        "\u{b5}",
        "\u{39c}",
        "\u{178}",
        "\u{1e9e}",
        "[\u{c0}-\u{d6}]+",
        "[^\u{100}-\u{ffff}]+",
        "[\u{178}\u{39c}]",
        "(.)\\1",
        "(\u{c0})\\1",
        "(?<=(a)b)\\w",
        "(a|b)*(c)?",
        "color|t",
        "^(?:(a)|(b)|c)*?$",
        "(?!a)b",
        "\\d",
        "(\\w)(?=\\w\\1)",
        "$^|\\r$",
        "\u{4e2d}|k",
    ];
    let mut memory = Memory::default();
    let mut answers = 0;
    for pattern in patterns {
        for flags in ["", "i", "m", "s", "u", "iu", "iv"] {
            let regex = Regex::with_flags(pattern, flags).unwrap();
            for text in texts {
                let units: Vec<u16> = text.encode_utf16().collect();
                let bytes: Vec<u8> = units
                    .iter()
                    .map(|&unit| u8::try_from(unit).unwrap())
                    .collect();
                for start in 0..=units.len() + 1 {
                    for sticky in [false, true] {
                        let mut ask = |text| {
                            let range = regex
                                .find_in(text, start, sticky, &mut memory, &never)
                                .unwrap();
                            range.map(|range| (range, memory.captures().collect::<Vec<_>>()))
                        };
                        let one = ask(Text::OneByte(&bytes));
                        assert_eq!(
                            one,
                            ask(Text::Units(&units)),
                            "/{pattern}/{flags} at {start} of {text:?}"
                        );
                        assert_eq!(
                            one,
                            ask(Text::CodePoints(&units)),
                            "/{pattern}/{flags} at {start} of {text:?}"
                        );
                        answers += usize::from(one.is_some());
                    }
                }
            }
        }
    }
    assert!(answers > 4000, "most of these find something: {answers}");
}
