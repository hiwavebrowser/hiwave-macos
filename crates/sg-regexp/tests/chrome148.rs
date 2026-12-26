//! Patterns, and whether Chrome 148 takes them or what it says: `chrome148.txt`. A line is a pattern, ` => ` and the
//! answers without flags, with `u` and with `v` (one, if they are the same). `⟦D83D⟧` in a pattern is that unit.
use sg_regexp::{check, Checked, Compiled, Flags, Matcher, Refused};

fn units(text: &str) -> Vec<u16> {
    let mut units = Vec::new();
    for (place, part) in text.split('⟦').enumerate() {
        let part = if place == 0 {
            part
        } else {
            let (unit, rest) = part.split_once('⟧').unwrap();
            units.push(u16::from_str_radix(unit, 16).unwrap());
            rest
        };
        units.extend(part.encode_utf16());
    }
    units
}

fn flags(text: &str) -> Flags {
    Flags::parse(&units(text)).unwrap()
}

fn said(pattern: &[u16], flags: Flags) -> &'static str {
    match check(pattern, flags) {
        // What Chrome takes, the matcher takes.
        Ok(_) if Compiled::compile(pattern, flags).is_err() => "ok, but the matcher refuses it",
        Ok(_) => "ok",
        Err(Refused::Syntax(text)) => text,
        Err(Refused::NotBuilt) => "not built",
    }
}

#[test]
fn a_pattern_is_refused_with_chromes_words() {
    let (mut lines, mut wrong) = (0, Vec::new());
    for line in include_str!("chrome148.txt").lines() {
        let (pattern, answers) = line.rsplit_once(" => ").unwrap();
        let mut answers = answers.split(" / ").cycle();
        for letters in ["", "u", "v"] {
            let (expected, here) = (answers.next().unwrap(), said(&units(pattern), flags(letters)));
            if here != expected {
                wrong.push(format!("/{pattern}/{letters}\n  Chrome {expected}\n  here   {here}"));
            }
        }
        lines += 1;
    }
    assert!(lines > 800, "only {lines} lines");
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn long_and_deep_patterns_end() {
    let said = |open: &str, close: &str, times: usize, letters: &str| {
        said(&units(&(open.repeat(times) + &close.repeat(times))), flags(letters))
    };
    assert_eq!(said("()", "", 32_767, ""), "ok");
    assert_eq!(said("()", "", 32_768, ""), "Too many captures");
    assert_eq!(said("(", ")", 200, ""), "ok");
    // Chrome takes these; they stop the program.
    assert_eq!(
        check(&units(&("(".repeat(100_000) + &")".repeat(100_000))), flags("")),
        Err(Refused::Syntax("Too many captures"))
    );
    assert!(check(&units(&("(?:".repeat(100_000) + &")".repeat(100_000))), flags("")).is_ok());
    assert_eq!(said("[", "]", 200, "v"), "ok");
    assert_eq!(said("[", "]", 100_000, "v"), "not built");
}

#[test]
fn groups_and_their_names() {
    let names = |pattern: &str| check(&units(pattern), flags("")).unwrap();
    let name = |text: &str, group| (units(text), group);
    assert_eq!(names("a(?:b)[(](?=c)"), Checked { groups: 0, names: vec![] });
    assert_eq!(
        names(r"(.)(?<b>(?<\u{61}>x))|(?<b>y)()"),
        Checked { groups: 5, names: vec![name("b", 2), name("a", 3), name("b", 4)] }
    );
}

#[test]
fn flags_are_letters_once_each() {
    for (text, shown) in [("", Some("")), ("yg", Some("gy")), ("yusmigd", Some("dgimsuy")), ("v", Some("v"))]
        .into_iter()
        .chain(["uv", "gg", "x", "G", " ", "gx", "\u{e9}"].map(|text| (text, None)))
    {
        assert_eq!(
            Flags::parse(&units(text)).map(|flags| flags.letters().collect::<String>()).as_deref(),
            shown,
            "{text:?}"
        );
    }
}
