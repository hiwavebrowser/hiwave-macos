//! A layout after script's writes may build and lay out only what the writes reached. Whatever script can ask, and what
//! is painted, must be what a build of the whole page gives.
//!
//! Each page is written to in steps, by a generator with a fixed seed. One run reads in the task that wrote or not, and
//! after it, as pages do. The other makes the same writes, builds the whole page, and reads then. Both must answer
//! alike after every step.
//!
//! `RUSTKIT_PARTIAL_SEEDS=<n>` runs every page with that many seeds, `RUSTKIT_PARTIAL_DIR=<dir>` other pages, `RUSTKIT_PARTIAL_KINDS=<a,b>`
//! only some kinds of write. With `RUSTKIT_RETAINED_STYLES=boxes` it checks kept box trees, which are off by default: a
//! kind of write may use them when this finds nothing for it.

use super::*;
use crate::restyle_plan::splices_for_test;
use std::path::PathBuf;

/// Computed values that some build has got wrong before, or that place and size boxes.
const PROPERTIES: &str = "display position visibility color backgroundColor backgroundImage fontSize fontWeight \
    lineHeight textAlign textTransform whiteSpace listStyleType opacity zIndex overflowX overflowY float clear \
    width height minWidth maxWidth minHeight maxHeight top left marginTop marginRight marginBottom marginLeft \
    paddingTop paddingRight paddingBottom paddingLeft borderTopWidth borderLeftWidth borderTopColor borderRadius \
    boxShadow transform flexGrow flexDirection order gridTemplateColumns cursor";

/// What script can ask about every element, a line each, and about the page. Not about `<head>`, whose style depends on
/// what was read before.
fn questions() -> String {
    let properties: Vec<&str> = PROPERTIES.split_whitespace().collect();
    format!(
        "(function () {{ var P = {properties:?}, out = [], all = document.querySelectorAll('html, body, body *');
        for (var i = 0; i < all.length; i++) {{ var e = all[i], r = e.getBoundingClientRect(), s = getComputedStyle(e);
          var b = getComputedStyle(e, '::before'), a = getComputedStyle(e, '::after');
          out.push(i + ' ' + e.tagName + '#' + e.id + '.' + (e.getAttribute('class') || '') + ' rect=' +
            [r.x, r.y, r.width, r.height].map(function (v) {{ return v.toFixed(2); }}).join() +
            ' boxes=' + e.getClientRects().length +
            ' sizes=' + [e.offsetWidth, e.offsetHeight, e.clientWidth, e.clientHeight, e.scrollWidth, e.scrollHeight].join() +
            ' ' + P.map(function (p) {{ return p + '=' + s[p]; }}).join(' ') +
            ' before=' + [b.content, b.display, b.color].join() + ' after=' + [a.content, a.display, a.color].join()); }}
        for (var y = 20; y < 600; y += 95) for (var x = 20; x < 800; x += 126) {{ var h = document.elementFromPoint(x, y);
          out.push('hit ' + x + ',' + y + ' ' + (h ? h.tagName + Array.prototype.indexOf.call(all, h) : 'none')); }}
        return out.join('\\n'); }})()"
    )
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

    fn of<'a>(&mut self, all: &[&'a str]) -> &'a str {
        all[self.below(all.len())]
    }
}

/// The kinds of write there are, by name, for the failure's text.
const KINDS: [&str; 11] =
    ["class", "id", "attribute", "style", "checked", "text", "insert", "remove", "move", "html", "rule"];

/// One write as script. `E` picks an element under body by number, `C` one of the class names the page uses.
fn write(random: &mut Random, kind: &str) -> String {
    let (n, m) = (random.below(1 << 16), random.below(1 << 16));
    let on = format!("var e = E({n}), o = E({m}); if (e) {{");
    let body = match kind {
        "class" => format!("e.classList.toggle(C({m}));"),
        "id" => format!("if (e.id) e.removeAttribute('id'); else e.id = I({m});"),
        "attribute" => {
            let (name, value) = *[
                ("hidden", ""), ("title", "t"), ("dir", "rtl"), ("data-state", "open"), ("disabled", ""), ("open", ""),
                ("width", "70"), ("aria-hidden", "true"), ("type", "checkbox"),
            ].get(random.below(9)).expect("one of nine");
            format!("if (e.hasAttribute('{name}')) e.removeAttribute('{name}'); else e.setAttribute('{name}', '{value}');")
        }
        "style" => {
            let (name, value) = random
                .of(&[
                    "display:none", "display:", "display:inline-block", "display:flex", "width:120px", "width:50%", "height:33px",
                    "color:rgb(1, 2, 3)", "background-color:rgb(9, 8, 7)", "margin-top:13px", "padding-left:7px", "position:relative",
                    "position:absolute", "position:", "top:11px", "float:left", "float:", "font-size:19px", "overflow:hidden",
                    "z-index:2", "opacity:0.5", "white-space:nowrap",
                ])
                .split_once(':')
                .expect("a declaration");
            format!("e.style.setProperty('{name}', '{value}');")
        }
        "checked" => format!(
            "var c = document.querySelectorAll('input'); if (c.length) {{ var i = c[{m} % c.length]; i.checked = !i.checked; }}"
        ),
        "text" => format!("e.lastChild && e.lastChild.nodeType === 3 ? e.lastChild.data = T({m}) : e.append(T({m}));"),
        "insert" => format!("var x = document.createElement(G({m})); x.className = C({n}); x.textContent = T({n}); e.insertBefore(x, e.firstChild);"),
        "remove" => "if (e.children.length < 4) e.remove();".to_string(),
        "move" => "if (o && !e.contains(o)) o.appendChild(e);".to_string(),
        "html" => format!("if (e.children.length < 4) e.innerHTML = '<span class=\"' + C({m}) + '\">' + T({n}) + '</span><b>b</b>';"),
        "rule" => format!(
            "var s = document.getElementById('late') || document.head.appendChild(document.createElement('style')); s.id = 'late';
             s.textContent = '.' + C({n}) + '{{color:rgb(' + {m} % 256 + ', 0, 0)}} .' + C({m}) + ' > *{{margin-left:3px}}';"
        ),
        other => unreachable!("{other}"),
    };
    format!("{on}{body}}}")
}

/// The names the writes use, taken from the page before the first one, so that both runs have the same.
const NAMES: &str = "window.E = function (n) { var a = document.body.querySelectorAll('*:not(script):not(style)'); return a[n % a.length]; };
    (function () { var c = {}, i = {}; document.querySelectorAll('*').forEach(function (e) {
      (e.getAttribute('class') || '').split(/\\s+/).forEach(function (n) { if (n) c[n] = 1; }); if (e.id) i[e.id] = 1; });
      var classes = Object.keys(c).concat('none'), ids = Object.keys(i).concat('none');
      window.C = function (n) { return classes[n % classes.length]; }; window.I = function (n) { return ids[n % ids.length]; };
      window.T = function (n) { return 'some words to wrap in a line '.repeat(n % 7); };
      window.G = function (n) { return ['div', 'span', 'p', 'li', 'b', 'button', 'input'][n % 7]; }; })();";

/// No motion: it is compared at its own times, not here.
const STILL: &str = "<style>*, *::before, *::after { transition: none !important; animation: none !important; }</style>";

struct Page {
    engine: Engine,
    view: EngineViewId,
}

impl Page {
    fn new(html: &str) -> Page {
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
        engine.load_html(view, &format!("{html}{STILL}")).expect("load");
        let mut page = Page { engine, view };
        page.run(NAMES);
        page
    }

    fn run(&mut self, script: &str) -> String {
        self.engine.execute_script(self.view, script).expect("script")
    }

    /// [`Page::run`] of the partial run's: `partly` counts the layouts it made of a part of the page, or none.
    fn run_partly(&mut self, script: &str, partly: &mut usize) -> String {
        let patches = |page: &Page| {
            let lay = &page.engine.views[&page.view].lay;
            lay.background_patches.get() + lay.block_resizes.get()
        };
        let (spliced, patched) = (splices_for_test().0, patches(self));
        forced_reuse::take_outcomes();
        let answer = self.run(script);
        let reused = forced_reuse::take_outcomes().iter().filter(|o| **o == "hit").count();
        *partly += splices_for_test().0 - spliced + (patches(self) - patched) as usize + reused;
        answer
    }

    fn painted(&self) -> Vec<String> {
        let list = self.engine.views[&self.view].display_list.as_ref().expect("display list");
        list.commands.iter().map(|c| format!("{c:?}")).collect()
    }
}

/// The first line that differs, with the values in it that do.
fn difference(what: &str, partial: &str, whole: &str) -> Option<String> {
    if partial == whole {
        return None;
    }
    let (a, b): (Vec<&str>, Vec<&str>) = (partial.split("\\n").collect(), whole.split("\\n").collect());
    let Some((x, y)) = a.iter().zip(&b).find(|(x, y)| x != y) else {
        return Some(format!("{what}: {} lines, whole {}", a.len(), b.len()));
    };
    let name = x.split(" rect=").next().unwrap_or(x);
    let parts: Vec<String> =
        x.split(' ').zip(y.split(' ')).filter(|(x, y)| x != y).take(6).map(|(x, y)| format!("{x} whole {y}")).collect();
    Some(format!("{what}: {name}: {}", parts.join("; ")))
}

/// Writes `steps` times to `html` and returns where the partial builds first differ from builds of the whole page.
/// `lost`: the step whose write the partial run does not make, to show that the comparison sees one. `partly`: see
/// [`Page::run_partly`].
fn compare(html: &str, seed: u64, steps: usize, kinds: &[&str], lost: Option<usize>, partly: &mut usize) -> Option<String> {
    let ask = questions();
    let (mut partial, mut whole) = (Page::new(html), Page::new(html));
    let mut random = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut done = Vec::new();
    // Pages repeat one kind of write, or mix them. A kept tree serves the first better.
    let one = [random.of(kinds)];
    let kinds = if random.below(2) == 0 { &one } else { kinds };
    for step in 0..steps {
        let mut script = String::new();
        for _ in 0..=random.below(3) {
            let kind = random.of(kinds);
            script += &format!("(function () {{ {} }})();", write(&mut random, kind));
            done.push(kind);
        }
        whole.run(&script);
        whole.engine.relayout(whole.view).expect("relayout");
        let want = whole.run(&ask);
        let made = if lost == Some(step) { "" } else { script.as_str() };
        // A write that its own task reads is laid out there, one that it does not after the task.
        let in_task = if random.below(2) == 0 {
            partial.run_partly(&format!("{made}{ask}"), partly)
        } else {
            partial.run_partly(made, partly);
            want.clone()
        };
        let after = partial.run_partly(&ask, partly);
        let found = difference("read in the task", &in_task, &want)
            .or_else(|| difference("read after the task", &after, &want))
            .or_else(|| {
                let (a, b) = (partial.painted(), whole.painted());
                let at = a.iter().zip(&b).position(|(x, y)| x != y).or((a.len() != b.len()).then(|| a.len().min(b.len())))?;
                Some(format!("painted: command {at}: {:?} whole {:?}", a.get(at), b.get(at)))
            });
        if let Some(found) = found {
            return Some(format!("seed {seed}, step {step}, writes {done:?}\n    {found}\n    last script: {script}"));
        }
    }
    None
}

/// Pages whose rules find their icons through siblings, for the kept svg paint map (`svg_prepass::check_kept`): the
/// pages below have hardly any.
const WITH_ICONS: [&str; 2] = [
    "<!doctype html><style>path{fill:#111}.bar .on ~ .icon path{fill:#c00}[title] + .icon path{stroke:#00c}.icon:first-child path{fill:#080}\
     p:empty ~ .icon path{fill:#840}.hidden{display:none}</style><h1>Heading</h1><p>One</p><div class=bar><button title=t>a</button>\
     <span class=icon><svg width=16 height=16><path d='M0 0h9v9z'/></svg></span><button class=on>b</button><span class=icon><svg width=16 height=16>\
     <g><path d='M0 0h9v9z'/><path d='M2 2h9v9z'/></g></svg></span></div><ul><li>x</li><li>y <b>z</b></li></ul><p>Two</p>",
    "<!doctype html><style>:root{--c:#246}.row{color:#a00}.row:has(> .new) svg{--c:#b20}.row + .row path{fill:var(--c)}li:nth-child(2n) use{stroke:#00f}\
     #x ~ ul circle{fill:currentColor}</style><svg width=0 height=0><symbol id=s><circle r=4 cx=5 cy=5 /></symbol></svg><div id=x>text</div>\
     <div class=row><i>1</i><svg width=12 height=12><path d='M0 0h5v5z'/></svg></div><div class=row><i class=new>2</i><svg width=12 height=12>\
     <path d='M0 0h5v5z'/></svg></div><ul><li>q</li><li><svg width=12 height=12><use href='#s'/></svg></li><li>r</li></ul>",
];

/// The pages: the repository's own small ones and those of its css cases, or those of `RUSTKIT_PARTIAL_DIR`.
fn pages() -> Vec<(String, String)> {
    let own = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let other = std::env::var_os("RUSTKIT_PARTIAL_DIR").map(PathBuf::from);
    let mut files: Vec<PathBuf> = Vec::new();
    for root in other.clone().map_or_else(|| vec![own.join("websuite/micro"), own.join("websuite/cases")], |dir| vec![dir]) {
        for entry in std::fs::read_dir(&root).expect("a folder of pages") {
            let path = entry.expect("entry").path();
            files.push(if path.is_dir() { path.join("index.html") } else { path });
        }
    }
    files.retain(|f| f.extension().is_some_and(|e| e == "html") && f.is_file());
    files.sort();
    let mut pages: Vec<_> =
        files.iter().map(|f| (f.display().to_string(), std::fs::read_to_string(f).expect("page"))).collect();
    if other.is_none() {
        for file in ["css_lists_cases.json", "css_alias_cases.json"] {
            let text = std::fs::read_to_string(own.join("tools/parity_oracle").join(file)).expect("cases");
            let cases: serde_json::Value = serde_json::from_str(&text).expect("json");
            for case in cases["cases"].as_array().expect("a list of cases") {
                let text = |key: &str| case[key].as_str().expect("text").to_string();
                pages.push((format!("{file}: {}", text("name")), text("html")));
            }
        }
    }
    pages
}

/// Two of a run's settings: how many seeds, if they are given, and the kinds of write.
fn asked() -> (Option<u64>, Vec<String>) {
    let kinds = std::env::var("RUSTKIT_PARTIAL_KINDS").unwrap_or_else(|_| KINDS.join(","));
    (std::env::var("RUSTKIT_PARTIAL_SEEDS").ok().and_then(|n| n.parse().ok()), kinds.split(',').map(str::to_string).collect())
}

/// Every `nth` page with `seeds` seeds: none may differ.
fn check(nth: usize, seeds: u64) {
    let (asked, kinds) = asked();
    let kinds: Vec<&str> = kinds.iter().map(String::as_str).collect();
    // Seeds that are asked for are for every page.
    let (nth, seeds) = asked.map_or((nth, seeds), |seeds| (1, seeds));
    let mut wrong = Vec::new();
    let mut pages: Vec<_> = pages().into_iter().step_by(nth).collect();
    pages.extend(WITH_ICONS.iter().map(|html| ("icons".to_string(), html.to_string())));
    let mut partial = 0;
    crate::svg_prepass::KEPT_CHECKED.with(|c| c.set(Some((0, 0))));
    for (name, html) in &pages {
        for seed in 1..=seeds {
            if let Some(found) = compare(html, seed, 4, &kinds, None, &mut partial) {
                wrong.push(format!("{name}, {found}"));
            }
        }
    }
    let (maps, wrong_maps) = crate::svg_prepass::KEPT_CHECKED.with(|c| c.take()).unwrap_or_default();
    eprintln!("SVG {maps} kept paint maps checked, {wrong_maps} differ");
    assert_eq!(wrong_maps, 0, "a kept svg paint map differs from one worked out now");
    let drawn = pages.iter().filter(|(_, html)| html.contains("<svg") && html.contains("<style")).count();
    assert!(maps >= drawn * seeds as usize, "{maps} kept svg paint maps in {drawn} pages with svgs: too few were compared");
    eprintln!("PARTIAL {kinds:?}: {} pages, {seeds} seeds, {partial} layouts of a part, {} runs differ", pages.len(), wrong.len());
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
    assert!(partial > 0, "every layout was of the whole page: nothing was compared");
}

#[test]
fn partial_builds_answer_as_builds_of_the_whole_page() {
    check(7, 1);
}

/// The long form, by hand.
#[test]
#[ignore = "takes minutes"]
fn partial_builds_of_every_page_answer_as_builds_of_the_whole_page() {
    check(1, 5);
}

#[test]
fn the_comparison_sees_a_write_that_was_lost() {
    let page = "<!doctype html><style>.a{color:red}.b{display:none}</style><div class=a><p class=b>x</p><p>y</p></div>";
    assert_eq!(compare(page, 1, 4, &["style", "insert"], None, &mut 0), None);
    let found = (0..4).filter(|lost| compare(page, 1, 4, &["style", "insert"], Some(*lost), &mut 0).is_some()).count();
    assert!(found >= 2, "{found} of 4");
}

/// A counter's text keeps or loses its edge spaces by the text beside it, which a write may change.
#[test]
fn a_counters_edge_spaces_follow_the_text_beside_it() {
    let html = "<!doctype html><style>h2{float:left;counter-increment:c}h2::after{content:\" (\" counter(c) \") \"}</style><h2 id=h>x</h2>";
    set_retained_styles_for_test(Some(RetainedStyles::Boxes));
    let before = splices_for_test().0;
    for (first, then) in [("x", "x "), ("x ", "x"), ("x ", "")] {
        let (mut partial, mut whole) = (Page::new(html), Page::new(html));
        for text in [first, then] {
            let script = format!("var h = document.getElementById('h'); h.textContent = '{text}'; h.getBoundingClientRect().width");
            whole.run(&script);
            whole.engine.relayout(whole.view).expect("relayout");
            let want = whole.run("h.getBoundingClientRect().width");
            assert_eq!(partial.run_partly(&script, &mut 0), want, "{first:?} then {then:?}");
            assert_eq!(partial.painted(), whole.painted(), "{first:?} then {then:?}");
        }
    }
    set_retained_styles_for_test(None);
    assert!(splices_for_test().0 > before, "nothing was spliced: {:?}", splices_for_test().1);
}
