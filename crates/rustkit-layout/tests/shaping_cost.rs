//! What shaping costs on long pages with web fonts. Not a gate: it prints, and is run by hand on two
//! trees, `cargo test --profile parity -p rustkit-layout --test shaping_cost -- --ignored --nocapture`.
#![cfg(target_os = "macos")]

use rustkit_css::{FontStretch, FontStyle, FontWeight};
use rustkit_layout::{FontFamilyChain, TextShaper};
use rustkit_text::webfonts::{self, WebFontFace};
use std::time::Instant;

const LATIN: &str = "U+0000-00FF, U+0131, U+0152-0153, U+02BB-02BC, U+02C6, U+02DA, U+02DC, U+2000-206F, U+FEFF, U+FFFD";
const CYRILLIC_EXT: &str = "U+0460-052F, U+1C80-1C88, U+20B4, U+2DE0-2DFF, U+A640-A69F, U+FE2E-FE2F";

/// Every CJK case's face has U+4E00..U+59B7, with no outlines. "subsets" declares it as 100 rules of
/// 60 ranges each, as Google Fonts serves a CJK family.
fn install(faces: &[(&str, &str)]) {
    let cjk = include_bytes!("../../rustkit-text/tests/fixtures/CjkWide.ttf");
    let noto = std::sync::Arc::new(include_bytes!("../../../baselines/common/fonts/NotoSans-Regular.ttf").to_vec());
    let subsets: Vec<(&str, String)> = (0..100)
        .map(|i| {
            let ranges: Vec<String> = (0..60).map(|k| format!("U+{:X}", 0x4E00 + i + k * 50 + (i / 50) * 1500)).collect();
            ("Cjk", ranges.join(", "))
        })
        .collect();
    let faces: Vec<WebFontFace> = faces
        .iter()
        .flat_map(|(family, ranges)| match *ranges {
            "subsets" => subsets.iter().map(|(f, r)| (*f, r.as_str())).collect(),
            _ => vec![(*family, *ranges)],
        })
        .map(|(family, ranges): (&str, &str)| WebFontFace {
            family: family.to_string(),
            weight: 400,
            italic: false,
            weights: None,
            stretches: None,
            variations: Vec::new(),
            // Each subset is a file of its own.
            data: if family == "Cjk" {
                let mut file = cjk.to_vec();
                file.extend_from_slice(ranges.as_bytes());
                std::sync::Arc::new(file)
            } else {
                noto.clone()
            },
            wanted: None,
            unicode_range: webfonts::parse_unicode_range(ranges),
        })
        .collect();
    webfonts::clear();
    webfonts::install("shaping-cost", &faces);
}

/// Lines nothing has shaped before: the memos answer none of them whole.
fn lines(words: &[&str], sep: &str, round: usize) -> Vec<String> {
    (0..2000)
        .map(|i| {
            let line: Vec<&str> = (0..12).map(|k| words[(i * 7 + k * (i % 11 + 1) + round) % words.len()]).collect();
            format!("{}{sep}{round}x{i}", line.join(sep))
        })
        .collect()
}

#[test]
#[ignore = "a measurement, run by hand"]
fn shaping_cost() {
    let latin = "the browser retrieves its files from a web server and then displays page on user screen range of devices \
                 including desktops laptops tablets smartphones most used one is Chrome, \u{201C}quoted\u{201D} caf\u{E9} \u{2014} end.";
    let latin: Vec<&str> = latin.split_whitespace().collect();
    let cjk = ["\u{6F22}\u{5B57}", "\u{65E5}\u{672C}\u{8A9E}", "\u{4E2D}\u{6587}", "\u{7DB2}\u{9801}", "\u{700F}\u{89BD}\u{5668}", "\u{6587}\u{672C}"];
    type Case<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a str, &'a [&'a str], &'a str);
    let wide: Vec<String> = (0..600u32).map(|i| (0..4).filter_map(|k| char::from_u32(0x4E00 + (i * 37 + k * 211) % 2900)).collect()).collect();
    let wide: Vec<&str> = wide.iter().map(String::as_str).collect();
    let cases: [Case; 6] = [
        ("latin, no web font", &[], "Helvetica", &latin, " "),
        ("latin, ranged web font", &[("Noto", CYRILLIC_EXT), ("Noto", LATIN)], "Noto, sans-serif", &latin, " "),
        ("latin, emoji family first", &[("Emo", "U+1F300-1FAFF"), ("Noto", "")], "Emo, Noto, sans-serif", &latin, " "),
        ("cjk, latin web font", &[("Noto", LATIN)], "Noto, sans-serif", &cjk, ""),
        ("cjk, latin and a 100-subset web font", &[("Noto", LATIN), ("Cjk", "subsets")], "Noto, Cjk, sans-serif", &wide, ""),
        ("cjk, no web font", &[], "Helvetica, Arial, sans-serif", &cjk, ""),
    ];
    for (name, faces, list, words, sep) in cases {
        install(faces);
        let chain = FontFamilyChain::from_css_value(list);
        let shaper = TextShaper::new();
        let mut rounds: Vec<f64> = (0..7)
            .map(|round| {
                let lines = lines(words, sep, round);
                let chars: usize = lines.iter().map(|l| l.chars().count()).sum();
                let started = Instant::now();
                for line in &lines {
                    shaper
                        .shape(line, &chain, FontWeight(400), FontStyle::Normal, FontStretch::Normal, 16.0)
                        .expect("shapes");
                }
                started.elapsed().as_secs_f64() * 1e9 / chars as f64
            })
            .collect();
        rounds.sort_by(f64::total_cmp);
        println!("COST {name}: {:.0} ns/char (fastest {:.0})", rounds[3], rounds[0]);
    }
    webfonts::clear();
}
