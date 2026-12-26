//! Escapes and digits in the source text.
use super::*;

/// An escape's digits, and a number's after `0x`, `0b` and `0o`, have no sign: each wrong one is a program of its own,
/// since the whole program is refused.
const ESCAPES: &[&str] = &[
    r#"print("\x41\u0041\u{41}\u{000000000041}", '\x4a', `\x41\u0041\u{41}`, 0x1_0, 0b1_0, 0o1_0, 1e+1_0);"#,
    r#"var \u0061b = 1, c\u{64} = 2; print(ab, cd, ({ \u0061: 3 }).a, ({ a: 4 }).\u{61});"#,
    r#"print("\x+1");"#,
    r#"print('\x-1');"#,
    r#"print("\x1+");"#,
    r#"print("\u+041");"#,
    r#"print("\u-041");"#,
    r#"print("\u{+41}");"#,
    r#"print("\u{-41}");"#,
    r#"print("\u{4_1}");"#,
    r#"print("\u{}");"#,
    r#"print(`\x+1`);"#,
    r#"print(`\u+041`);"#,
    r#"print(`${1}\u{+41}`);"#,
    r#"var \u+061b = 1;"#,
    r#"var \u{+61}b = 1;"#,
    r#"var a\u+062 = 1;"#,
    r#"print({ \u+061: 1 }.a);"#,
    r#"print({ a: 1 }.\u{+61});"#,
    r#"class P { #\u+061 = 1; }"#,
    r#"print(0x+1);"#,
    r#"print(0b+1);"#,
    r#"print(0o+1);"#,
];

#[test]
fn escapes_in_the_source_are_read_as_chrome_reads_them() {
    as_chrome("ESCAPES", ESCAPES.iter().map(|p| p.to_string()).collect());
}
