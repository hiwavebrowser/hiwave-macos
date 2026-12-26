//! The forms of language tags against Chrome for Testing 148.0.7778.216: every language of two and three letters, every
//! region with twelve languages, every script of four letters, and random tags of all three. The recorded files have one
//! hash for each line of tags; the programs that made them are in chrome148/record.js.
mod recorded;

use recorded::{Hash, Random};
use sg_intl::retag;
use sg_vm::TagForm::{Canonical, Likely, Short};

/// Every text of `n` small letters.
fn letters(n: usize) -> Vec<String> {
    (0..n).fold(vec![String::new()], |all, _| {
        all.iter().flat_map(|text| ('a'..='z').map(move |letter| format!("{text}{letter}"))).collect()
    })
}

fn digits() -> impl Iterator<Item = String> {
    (0..1000).map(|i| format!("{i:03}"))
}

/// Each line's name and tags, against `recorded`.
fn against(recorded: &str, lines: impl Iterator<Item = (String, Vec<String>)>) {
    let mut wants = recorded.lines();
    let mut bad = Vec::new();
    for (name, tags) in lines {
        let mut hash = Hash::new();
        for tag in tags {
            let forms = [Canonical, Likely, Short].map(|form| retag(form, &tag).unwrap_or_else(|| "?".to_owned()));
            for unit in format!("{tag} {}\n", forms.join(" ")).encode_utf16() {
                hash.put(u32::from(unit));
            }
        }
        if wants.next() != Some(&format!("{name} {:x}", hash.0)) {
            bad.push(name);
        }
    }
    assert_eq!(wants.next(), None, "more lines were recorded");
    assert!(bad.is_empty(), "these lines differ: {}", bad.join(", "));
}

#[test]
fn languages_have_chromes_forms() {
    let rest = || letters(1).into_iter().chain(letters(2));
    let lines = letters(1).into_iter().map(|first| (first.clone(), rest().map(|x| first.clone() + &x).collect()));
    against(include_str!("chrome148/languages.txt"), lines);
}

#[test]
fn regions_have_chromes_forms() {
    let languages = ["und", "en", "sr", "zh", "ar", "hy", "uk", "es", "nl", "uz", "pa", "xx"];
    regions(&languages, include_str!("chrome148/regions.txt"));
}

#[test]
fn region_fallbacks_match_chrome() {
    regions(&["und-Latn", "und-Zzzz", "xx-Zzzz", "abcde", "jaw"], include_str!("chrome148/fallback.txt"));
}

fn regions(languages: &[&str], recorded: &str) {
    let with = |language: &str, region: String| format!("{language}-{region}");
    let lines = languages.iter().flat_map(|l| {
        [
            (format!("{l} letters"), letters(2).into_iter().map(|region| with(l, region)).collect()),
            (format!("{l} digits"), digits().map(|region| with(l, region)).collect()),
        ]
    });
    against(recorded, lines);
}

#[test]
fn scripts_have_chromes_forms() {
    let three = letters(3);
    let lines = letters(1).into_iter().map(|c| (c.clone(), three.iter().map(|x| format!("en-{c}{x}")).collect()));
    against(include_str!("chrome148/scripts.txt"), lines);
}

#[test]
fn whole_tags_have_chromes_forms() {
    let scripts: Vec<&str> =
        "Adlm Arab Armn Beng Bopo Brai Cans Cher Copt Cyrl Deva Ethi Geor Goth Grek Gujr Guru Hang \
         Hani Hans Hant Hebr Hira Hmng Jpan Kana Khmr Knda Kore Laoo Latn Mlym Mong Mymr Nkoo Olck Orya Qaai Runr Shaw \
         Sinh Syrc Taml Telu Tfng Thaa Thai Tibt Vaii Yiii Zinh Zsye Zxxx Zyyy Zzzz"
            .split(' ')
            .collect();
    let (two, three) = (letters(2), letters(3));
    let mut random = Random(1);
    let mut pick = |n: usize| random.next(n as u32) as usize;
    let lines = (0..40).map(|line| {
        let mut tags = Vec::new();
        for _ in 0..1000 {
            let mut tag = if pick(5) != 0 {
                two[pick(two.len())].clone()
            } else if pick(4) != 0 {
                three[pick(three.len())].clone()
            } else {
                "und".to_owned()
            };
            if pick(3) != 0 {
                tag += "-";
                tag += scripts[pick(scripts.len())];
            }
            if pick(4) != 0 {
                tag += "-";
                tag += &if pick(5) != 0 { two[pick(two.len())].clone() } else { format!("{:03}", pick(1000)) };
            }
            tags.push(tag);
        }
        (line.to_string(), tags)
    });
    against(include_str!("chrome148/mixed.txt"), lines);
}
