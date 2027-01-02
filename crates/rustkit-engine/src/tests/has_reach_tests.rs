//! HAS-REACH: a write restyles a `:has()` subject only if it can change what the `:has()` answers.
//!
//! The tests run with kept box trees, where an element no write is said to reach keeps its style: one
//! left out by mistake shows its old style.

use super::*;
use crate::has_reach::PlainArgument;
use crate::restyle_plan::{set_retained_styles_for_test, splice_mismatches_for_test, splices_for_test, RetainedStyles};
use rustkit_css::encode_selector_escapes;

/// This thread's builds keep box trees in a mode until this is dropped.
struct Kept;

impl Kept {
    fn new(mode: RetainedStyles) -> Self {
        set_retained_styles_for_test(Some(mode));
        Kept
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        set_retained_styles_for_test(None);
    }
}

struct Page {
    engine: Engine,
    view: EngineViewId,
}

impl Page {
    fn new(html: &str) -> Self {
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 600 }).expect("view");
        engine.load_html(view, html).expect("load");
        Page { engine, view }
    }

    fn run(&mut self, script: &str) -> String {
        self.engine.execute_script(self.view, script).expect("script")
    }

    /// Why the last relayout's set was full, if it was.
    fn full(&self) -> Option<&'static str> {
        self.engine.views[&self.view].last_dirty.as_ref().expect("a set").full
    }
}

fn cases() -> serde_json::Value {
    serde_json::from_str(include_str!("../../../../tools/parity_oracle/has_reach_cases.json")).expect("cases")
}

/// Chrome 148's answers: after each turn of writes, the elements with the rule's style are the ones it has there.
/// Read in the task that wrote, and in a later one. A case with `ours` is a known difference: there the matcher
/// itself answers otherwise, whatever is restyled; who repairs it takes `ours` out.
#[test]
fn has_rules_follow_every_turn_of_writes_as_in_chrome() {
    let _kept = Kept::new(RetainedStyles::Boxes);
    let cases = cases();
    let text = |v: &serde_json::Value| v.as_str().expect("text").to_string();
    let turns: Vec<String> = cases["turns"].as_array().expect("turns").iter().map(text).collect();
    let mut wrong = Vec::new();
    for case in cases["cases"].as_array().expect("cases") {
        let selector = text(&case["selector"]);
        let html = format!(
            "<!doctype html><style>{selector}{{z-index:7}}</style><body id=body>{}<script>{}</script>",
            text(&cases["body"]),
            text(&cases["prelude"]),
        );
        let expected = case["ours"].as_array().or(case["chrome"].as_array()).expect("answers");
        assert_ne!(case["ours"], case["chrome"], "{selector}: no difference any more");
        for in_task in [true, false] {
            let mut page = Page::new(&html);
            for (at, (turn, want)) in turns.iter().zip(expected).enumerate() {
                let ask = "'<' + styled() + '>'";
                let got = match in_task {
                    true => page.run(&format!("{turn}; {ask}")),
                    false => {
                        page.run(turn);
                        page.run(ask)
                    }
                };
                if !got.contains(&format!("<{}>", text(want))) {
                    let chrome = &case["chrome"][at];
                    wrong.push(format!("{selector} | {turn} | in the task: {in_task} | {got}, expected {want}, Chrome {chrome}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn an_argument_is_plain_when_its_elements_alone_decide_it() {
    let plain = |argument: &str| PlainArgument::read(&encode_selector_escapes(argument)).is_some();
    for argument in [
        ".x", "> .x", "#q", "b", "*", "[data-v=b i]", "[lang|=en]", ".y .x", "> [role=dialog]:not([aria-hidden=true]) .x",
        ":is(.x, .y)", ":not(.x, [hidden])", ".x:hover", ":focus-visible", "a:link", ".a\\:b", "[title='a b > c']",
        "[title='Don\\'t save']", "[data-k=\"\\\"[a]\\\"\"]", "[title='it\\'s'] > i:not([title=\"\\\" b\"])",
    ] {
        assert!(plain(argument), "{argument}");
    }
    for argument in [
        "+ .x", "~ .x", ".x + .y", ".x ~ .y", ".x:empty", ":not(:empty)", ".x:first-child", ":nth-child(2n + 1)",
        ":not(.x .y)", ":not(div b)", ":is(.x > .y, b)", ".x:has(.y)", ":checked", ":disabled", ":defined",
        ":focus-within", "svg|a", "& .x", ".x::before", ":host", ":unknown", "",
    ] {
        assert!(!plain(argument), "{argument}");
    }
}

const DIALOG: &str = "<!doctype html><style>:has(> [role=dialog]:not([aria-hidden=true]) .x) [data-d]{z-index:7} \
    body:has(.w > .q) p{z-index:7}</style><body><div id=a><b id=b>b</b><u id=u>u</u></div>\
    <div id=m><i id=i>i</i></div><div id=d role=menu aria-hidden=true>d</div><p id=p data-d>p</p></body>";

/// Writes no `:has()` argument of the page can notice restyle no subject, though html and body are subjects.
#[test]
fn a_write_no_argument_can_notice_leaves_the_subjects_alone() {
    let _kept = Kept::new(RetainedStyles::Boxes);
    let full = |script: &str| {
        let mut page = Page::new(DIALOG);
        page.run(script);
        page.full()
    };
    for script in [
        "m.append(document.createElement('b'))",
        "i.remove()",
        "m.insertBefore(d, m.firstChild)",
        "u.textContent = 'some other words'",
        "u.innerHTML = '<s>1</s>'",
        "u.append('more')",
        "d.setAttribute('aria-hidden', 'false')",
        "m.append(Object.assign(document.createElement('b'), { className: 'y' }))",
        "i.className = 'x'; i.className = ''",
        "i.style.width = '30px'",
        "var e = i; e.remove(); e.className = 'y'; m.append(e)",
    ] {
        // The last element an argument asks for is not in what moved, or the one written fits no compound of it.
        let fits = script.contains("'x'");
        assert_eq!(full(script).is_some(), fits, "{script}");
    }
    for script in [
        "m.append(Object.assign(document.createElement('b'), { className: 'x' }))",
        "m.append(Object.assign(document.createElement('b'), { className: 'q' }))",
        "d.setAttribute('role', 'dialog')",
        "d.setAttribute('role', 'x'); d.setAttribute('aria-hidden', 'false')",
        "i.className = 'x'; i.remove()",
        "i.className = 'x'; i.className = ''; i.remove()",
        "var e = i; e.className = 'x'; e.remove(); e.className = ''",
        // What was taken away here is not known any more.
        "m.innerHTML = '<b>1</b>'",
        "m.textContent = ''",
    ] {
        assert_eq!(full(script), Some("root_or_body"), "{script}");
    }
}

/// A small generator (xorshift), so that a seed names a run for good.
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }

    fn write(&mut self) -> String {
        let (n, m, k, v) = (self.below(9), self.below(9), self.below(4), self.below(8));
        let class = ["x", "y", "w", "x y"][k];
        let (name, value) = [
            ("role", "dialog"), ("aria-hidden", "true"), ("data-v", "b"), ("data-v", "B"),
            ("title", "Don't save"), ("title", "it's"), ("data-k", "\"[a]\""), ("title", "Don't ask"),
        ][v];
        let write = match self.below(13) {
            0 | 1 => format!("E[{n}].className = '{class}'"),
            2 => format!("E[{n}].className = ''"),
            3 => format!("E[{n}].classList.toggle('x')"),
            4 => format!("E[{n}].setAttribute('{name}', {value:?})"),
            5 => format!("E[{n}].removeAttribute('{name}')"),
            6 => format!("E[{n}].id = '{}'", ["q", "r"][k % 2]),
            7 | 8 => format!("E[{n}].append(E[{m}])"),
            9 => format!("E[{n}].remove()"),
            10 => format!("E[{n}].textContent = 't'"),
            11 => format!("E[{n}].innerHTML = '<b class=\"{class}\">t</b>'"),
            _ => "document.body.offsetWidth".to_string(),
        };
        format!("try {{ {write}; }} catch (e) {{}}")
    }
}

/// Random turns of random writes under each rule of Chrome's cases: the styled elements are the ones `matches()`
/// names, which asks no build.
#[test]
fn random_writes_leave_no_has_subject_behind() {
    let (mut wrong, mut partly) = (Vec::new(), 0);
    for (at, case) in cases()["cases"].as_array().expect("cases").iter().enumerate() {
        let selector = case["selector"].as_str().expect("text");
        let html = format!(
            "<!doctype html><style>{selector}{{z-index:7}}</style><body><div id=a class=z><div class=y><b>t</b></div>\
             <div role=dialog><i class=x>t</i></div></div><p dialog>t</p><u>t</u><div id=b class=y><s>t</s></div><script>\
             var E = [].slice.call(document.body.querySelectorAll(':not(script)'));\
             function off() {{ return '<' + [].filter.call(document.querySelectorAll('*'), function (e) {{\
               return (getComputedStyle(e).zIndex === '7') !== e.matches({selector:?}); }}).length + '>'; }}</script>"
        );
        for (seed, mode) in [
            (0x9e37_79b9_7f4a_7c15_u64, RetainedStyles::Boxes),
            (0x2545_f491_4f6c_dd1d, RetainedStyles::Boxes),
            (0x9e37_79b9_7f4a_7c15, RetainedStyles::BoxesVerify),
        ] {
            let _kept = Kept::new(mode);
            let (before, mismatches) = (splices_for_test().0, splice_mismatches_for_test());
            let mut random = Random(seed ^ (at as u64 + 1));
            let mut page = Page::new(&html);
            let mut done = Vec::new();
            for turn in 0..40 {
                let writes: Vec<String> = (0..=random.below(4)).map(|_| random.write()).collect();
                let writes = writes.join(" ");
                let in_task = random.below(2) == 0;
                let off = match in_task {
                    true => page.run(&format!("{writes} off()")),
                    false => {
                        page.run(&writes);
                        page.run("off()")
                    }
                };
                done.push(writes);
                if splice_mismatches_for_test() != mismatches {
                    let body = page.run("document.body.outerHTML.split('<script')[0] + ' ... ' + document.body.outerHTML.split('/script>')[1]");
                    let last = done[done.len().saturating_sub(4)..].join(" || ");
                    wrong.push(format!("{selector}, turn {turn}, in the task: {in_task}: {last}\n      NOW {body}\n      LAST {:?}", splices_for_test()));
                    break;
                }
                if !off.contains("<0>") {
                    let last = done[done.len().saturating_sub(3)..].join(" || ");
                    wrong.push(format!("{selector}, turn {turn}, in the task: {in_task}, off {off}: {last}"));
                    break;
                }
            }
            partly += splices_for_test().0 - before;
            if splice_mismatches_for_test() != mismatches {
                wrong.push(format!("{selector}: a splice is not what the whole page builds"));
            }
        }
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
    assert!(partly > 200, "only {partly} builds were partial: little was compared");
}

/// Style writes read back in a loop, with a `:has()` rule in the page: the reads see a class written before them,
/// and a rule that reads the style itself; and once only sizes are written, a read builds only what was resized.
#[test]
fn a_size_loop_sees_the_has_rules_it_can_change() {
    let html = format!(
        "<!doctype html><style>#t{{height:10px}}#r{{width:50px}}body:has(.k) #t{{height:40px}}RULE</style><body>\
         <i id=i>i</i><div id=t>t</div><div id=r><b>r</b></div>{}<script>\
         function w(n) {{ r.style.width = n + 'px'; return r.offsetWidth + ':' + t.offsetHeight + ' '; }}</script>",
        "<p>p</p>".repeat(1100)
    );
    for mode in [RetainedStyles::Off, RetainedStyles::Boxes, RetainedStyles::BoxesVerify] {
        let _kept = Kept::new(mode);
        let before = splice_mismatches_for_test();
        let mut page = Page::new(&html.replace("RULE", ""));
        let seen = page.run("w(60) + (i.className = 'k', w(61)) + w(62) + w(63) + (i.className = '', w(64)) + w(65) + w(66) + w(67) + w(68)");
        assert!(seen.contains("60:10 61:40 62:40 63:40 64:10 65:10 66:10 67:10 68:10 "), "{mode:?}: {seen}");
        let built = page.engine.views[&page.view].lay.last_build_elements.get();
        // The verifying mode builds the whole page beside each partial build.
        assert!(built < 100 || mode == RetainedStyles::BoxesVerify, "{mode:?}: the last read built {built} elements");
        let mut page = Page::new(&html.replace("RULE", "body:has([style*='63px']) #t{height:30px}"));
        let seen = page.run("w(60) + w(61) + w(62) + w(63) + w(64) + w(65)");
        assert!(seen.contains("60:10 61:10 62:10 63:30 64:10 65:10 "), "{mode:?}: {seen}");
        assert_eq!(splice_mismatches_for_test(), before, "{mode:?}");
    }
}
