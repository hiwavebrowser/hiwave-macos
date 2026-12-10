//! DOM-GAPS-WEB1000 B2 (Reduce's WEB-1000 cluster, via ZeuzGb #359): getElementsByTagName,
//! getElementsByClassName and querySelector(All) on an element that is not in the document. jQuery
//! 1.8's support tests build a detached `<div>` with innerHTML and read
//! `div.getElementsByTagName("*")` / `("a")[0]`; when those come back empty, jQuery's setup
//! throws and the site's script stops.
//!
//! A GUARD, green on develop 1b6b31279: tag and class queries on a detached scope walk its own
//! subtree since 7f79f13e9 (IFRAME-BLANK-DOC-HEAD), and querySelector(All) goes through the
//! engine's selector matcher, which walks the scope. Run through the engine, not the bindings
//! alone: without the engine's matcher the bindings query the document and a detached scope
//! finds nothing, which no page sees.
//!
//! Expected values: Chrome for Testing 148.0.7778.216, headless `--dump-dom` of the same script
//! (2026-12-09). Not here: live collections (Chrome's getElementsBy* lists update after an
//! append; RustKit's are snapshots, attached or not), a separate row.
//!
//! Runs in the engine headless lib suite (gate stage 1).

use super::*;

const SCRIPT: &str = r#"(function () {
var r = [];
function rec(k, v) { r.push(k + '=' + v); }
// jQuery 1.8 support tests: a detached div with innerHTML.
var div = document.createElement('div');
div.innerHTML = "  <link/><table></table><a href='/a'>a</a><input type='checkbox'/>";
rec('all', div.getElementsByTagName('*').length);
rec('a', div.getElementsByTagName('a').length);
rec('a0.href.end', div.getElementsByTagName('a')[0] ? div.getElementsByTagName('a')[0].getAttribute('href') : 'none');
rec('tbody', div.getElementsByTagName('tbody').length);
rec('link', div.getElementsByTagName('link').length);
rec('input', div.getElementsByTagName('input').length);
// Class, selector queries, nested.
var d2 = document.createElement('div');
d2.innerHTML = '<p class="a b"><span class="a">x</span><span>y</span></p><i class="b"></i>';
rec('cls.a', d2.getElementsByClassName('a').length);
rec('cls.a_b', d2.getElementsByClassName('a b').length);
rec('cls.b', d2.getElementsByClassName('b').length);
rec('qs.span', d2.querySelector('span') ? d2.querySelector('span').textContent : 'null');
rec('qsa.span', d2.querySelectorAll('span').length);
rec('qsa.p_span', d2.querySelectorAll('p > span').length);
rec('qsa.scope', d2.querySelectorAll(':scope > p').length);
rec('qs.self', d2.querySelector('div') === null);
// A deeper detached tree built with appendChild.
var root = document.createElement('section'), mid = document.createElement('ul');
for (var i = 0; i < 3; i++) { var li = document.createElement('li'); li.className = 'it'; mid.appendChild(li); }
root.appendChild(mid);
rec('built.li', root.getElementsByTagName('li').length);
rec('built.qsa', root.querySelectorAll('.it').length);
// A fragment.
var frag = document.createDocumentFragment();
frag.appendChild(d2.cloneNode(true));
rec('frag.qsa.span', frag.querySelectorAll('span').length);
rec('frag.qs.i', frag.querySelector('i.b') ? 'i' : 'null');
// An element removed from the document.
var att = document.createElement('div');
att.innerHTML = '<b>1</b><b>2</b>';
document.body.appendChild(att);
document.body.removeChild(att);
rec('removed.b', att.getElementsByTagName('b').length);
rec('removed.qsa', att.querySelectorAll('b').length);
return r.join('|');
})()"#;

/// Every query of the probe, in order, as Chrome 148 answers it.
const CHROME_148: &[&str] = &[
    "all=4",
    "a=1",
    "a0.href.end=/a",
    "tbody=0",
    "link=1",
    "input=1",
    "cls.a=2",
    "cls.a_b=1",
    "cls.b=2",
    "qs.span=x",
    "qsa.span=2",
    "qsa.p_span=2",
    "qsa.scope=1",
    "qs.self=true",
    "built.li=3",
    "built.qsa=3",
    "frag.qsa.span=2",
    "frag.qs.i=i",
    "removed.b=2",
    "removed.qsa=2",
];

#[test]
fn queries_on_detached_elements_fragments_and_removed_elements_answer_as_chrome() {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
    engine.load_html(view, "<html><head></head><body></body></html>").expect("load_html");
    let got = engine.execute_script(view, SCRIPT).expect("probe");
    let got = got.trim_start_matches("String(\"").trim_end_matches("\")");
    let got: Vec<&str> = got.split('|').collect();
    let wrong: Vec<String> = CHROME_148
        .iter()
        .zip(got.iter().chain(std::iter::repeat(&"<missing>")))
        .filter(|(want, got)| want != got)
        .map(|(want, got)| format!("{got} (Chrome 148: {want})"))
        .collect();
    assert!(wrong.is_empty(), "{} of {} differ from Chrome 148:\n  {}", wrong.len(), CHROME_148.len(), wrong.join("\n  "));
}
