//! Regular expressions against the answers of Chrome 148.0.7778.216 (`regex_chrome148.txt`: an expression on one
//! line, `= ` and what Chrome made of it on the next). Characters that differ only in case, classes with `v`, escapes
//! that are a character only with `u`, surrogates, two groups with one name, names, and loops.
#![cfg(feature = "boa")]
use boa_engine::{Context, Source};

const HELPERS: &str = r"
function show(v) { return JSON.stringify(v, function (k, x) { return x === undefined ? 'undefined' : x; }); }
function run(re, s) { var m = re.exec(s); return show(m && [m.index].concat(Array.from(m), m.groups ? Object.entries(m.groups).flat() : [])); }
var units = ''; for (var i = 0; i < 65536; i++) units += String.fromCharCode(i);
function which(re) { var m = units.match(re) || [], h = 5381; for (var i = 0; i < m.length; i++) h = (h * 33 ^ m[i].charCodeAt(0)) | 0; return m.length + ' ' + h; }
function pairs(wrap) { var n = 0, h = 5381; for (var c = 128; c < 65536; c++) { if (c >= 0xa7ce && c <= 0xa7d5) continue; var s = units[c], l = s.toLowerCase(), u = s.toUpperCase(); if (l === s && u === s) continue;
  var re = new RegExp('^' + wrap.replace('*', s) + '$', 'i'), bits = (l.length === 1 && re.test(l) ? 1 : 0) + (u.length === 1 && re.test(u) ? 2 : 0) + (re.test(l.toUpperCase()) ? 4 : 0) + (re.test(u.toLowerCase()) ? 8 : 0); n++; h = (h * 33 ^ bits) | 0; } return n + ' ' + h; }
function t(f) { try { return String(f()); } catch (e) { return e.name; } }
";

#[test]
fn answers_as_chrome_148() {
    let lines: Vec<&str> = include_str!("regex_chrome148.txt")
        .lines()
        .filter(|l| !l.starts_with("//"))
        .collect();
    let mut wrong = Vec::new();
    for pair in lines.chunks(2) {
        let [expression, answer] = pair else {
            panic!("a line without its answer: {pair:?}")
        };
        let answer = answer.strip_prefix("= ").expect("an answer line");
        let mut context = Context::default();
        context
            .eval(Source::from_bytes(HELPERS))
            .expect("the helpers run");
        let program = format!("String({expression}).toWellFormed()");
        let got = match context.eval(Source::from_bytes(program.as_bytes())) {
            Ok(value) => value
                .to_string(&mut context)
                .unwrap()
                .to_std_string_escaped(),
            Err(error) => format!("threw {error}"),
        };
        if got != answer {
            wrong.push(format!("{expression}\n  Chrome {answer}\n  here   {got}"));
        }
    }
    assert!(lines.len() >= 130, "the list lost lines");
    assert!(
        wrong.is_empty(),
        "{} of {} differ:\n{}",
        wrong.len(),
        lines.len() / 2,
        wrong.join("\n")
    );
}
