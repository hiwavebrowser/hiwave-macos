//! A layout after script's writes may build and lay out only what the writes reached. Whatever script can ask, and what
//! is painted, must be what a build of the whole page gives.
//!
//! Each page is written to in steps, by a generator with a fixed seed. One run reads in the task that wrote or not, and
//! after it, as pages do. The other makes the same writes, builds the whole page, and reads then. Both must answer
//! alike after every step.
//!
//! `RUSTKIT_PARTIAL_SEEDS=<n>` runs every page with that many seeds, `RUSTKIT_PARTIAL_DIR=<dir>` other pages, `RUSTKIT_PARTIAL_KINDS=<a,b>`
//! only some kinds of write. A kind of write may use the kept box tree when this finds nothing for it.

use super::*;
use crate::restyle_plan::{set_retained_styles_for_test, splices_for_test, RetainedStyles};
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
        "(function () {{ var P = {properties:?}, out = [], all = [].slice.call(document.querySelectorAll('html, body, body *'));
        for (var i = 0; i < all.length; i++) if (all[i].shadowRoot) all.push.apply(all, all[i].shadowRoot.querySelectorAll('*'));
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
const KINDS: [&str; 13] =
    ["class", "id", "attribute", "style", "checked", "text", "insert", "remove", "move", "html", "rule", "motion", "split"];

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
        // Refused, as it should be, where `o` is in a shadow tree of `e`.
        "move" => "if (o && !e.contains(o)) try { o.appendChild(e); } catch (x) {}".to_string(),
        "html" => format!("if (e.children.length < 4) e.innerHTML = '<span class=\"' + C({m}) + '\">' + T({n}) + '</span><b>b</b>';"),
        "rule" => format!(
            "var s = document.getElementById('late') || document.head.appendChild(document.createElement('style')); s.id = 'late';
             s.textContent = '.' + C({n}) + '{{color:rgb(' + {m} % 256 + ', 0, 0)}} .' + C({m}) + ' > *{{margin-left:3px}}';"
        ),
        // Of values that stand still: the two runs do not read at one time.
        "motion" => match random.below(5) {
            0 if m % 3 == 0 => format!("e.animate([{{ backgroundColor: 'rgb({0}, 9, 3)' }}, {{ backgroundColor: 'rgb({0}, 9, 3)' }}], {{ duration: 1e7 }});", m % 200),
            0 if m % 3 == 1 => format!("e.animate([{{ opacity: 0.{0} }}, {{ opacity: 0.{0} }}], {{ duration: 1e7 }});", 1 + m % 9),
            0 | 1 => format!("e.animate([{{ color: 'rgb({0}, 90, 3)' }}, {{ color: 'rgb({0}, 90, 3)' }}], {{ duration: 1e7 }});", m % 200),
            2 => format!("e.animate([{{ fontSize: '{0}px' }}, {{ fontSize: '{0}px' }}], {{ duration: 1e7 }});", 15 + m % 9),
            3 => format!("var a = document.getAnimations(); if (a.length) a[{m} % a.length].cancel();"),
            _ => format!("var a = document.getAnimations(); if (a.length) a[{m} % a.length].finish();"),
        },
        // Most of these are restyled without a layout.
        "paint" => {
            let name = random.of(&["color", "background-color", "border-top-color", "outline-color", "opacity"]);
            let value = if name == "opacity" { format!("0.{}", 1 + m % 9) } else { format!("rgb({}, 9, 9)", m % 256) };
            format!("e.style.setProperty('{name}', '{value}');")
        }
        "part" => {
            let (target, change) = random
                .of(&[
                    ".f, .g|q.style.cssFloat = ['none', 'left', 'right', ''][v % 4]", ".f, .g|q.style.width = v % 90 + 'px'",
                    ".f, .g|q.classList.toggle('f')", ".c, .s, .d|q.style.containerType = ['normal', 'inline-size', 'size', ''][v % 4]",
                    ".c, .s, .d|q.style.width = ['', '90px', '210px', '60%'][v % 4]", ".c, .s, .d|q.classList.toggle(['c', 's', 'd'][v % 3])",
                    "div|q.style.display = ['', 'flow-root', 'flex', 'contents', 'none'][v % 5]", "div, p|q.style.overflow = ['', 'hidden'][v % 2]",
                    "div, p|q.style.clear = ['', 'both', 'left'][v % 3]", "div, p|q.style.position = ['', 'absolute', 'relative'][v % 3]",
                    "source|q.setAttribute('width', v % 60)", "source|q.setAttribute('media', ['all', 'print'][v % 2])", "source|q.remove()",
                    "img|q.setAttribute(['width', 'height', 'alt'][v % 3], v % 50)", "picture|q.prepend(Object.assign(document.createElement('source'), { srcset: q.lastElementChild.src, width: v % 40 }))",
                    "input, button|q.type = ['radio', 'checkbox', 'submit', 'text', 'button'][v % 5]", "input|q.name = ['n', 'm', ''][v % 3]",
                    "input, button, fieldset, select|q.disabled = !q.disabled", "input|q.required = !q.required", "input, textarea|q.value = ['', 'some value'][v % 2]",
                    "input|q.checked = !q.checked", "input|q.toggleAttribute('checked')", "input|q.indeterminate = !q.indeterminate", "form|q.reset()",
                    "option|q.selected = !q.selected", "option|q.textContent = T(v)", "option|q.remove()", "select|q.append(new Option(T(v)))",
                    "select|q.size = v % 3", "select|q.multiple = !q.multiple", "details|q.open = !q.open", "progress|q.toggleAttribute('value')",
                    "ol|q.start = v % 9", "ol|q.reversed = !q.reversed", "li|q.value = v % 9", "li|q.remove()", "td|q.colSpan = 1 + v % 2", "table|q.border = v % 2",
                    "x-a > *|q.slot = ['', 'n'][v % 2]", "x-a|q.toggleAttribute('on')", "x-a|q.append(E(v).cloneNode(true))", "slot|q.name = ['', 'n'][v % 2]",
                    "slot|q.remove()", "[part]|q.setAttribute('part', ['p', 'r'][v % 2])", "*|q.toggleAttribute('dir')", "*|q.style.setProperty('--v', v % 30 + 'px')",
                    "*|q.style.counterIncrement = ['', 'k 3'][v % 2]", "textarea|q.rows = 1 + v % 4", "*|q.hidden = !q.hidden", "input, button, [tabindex]|q.focus()",
                ])
                .split_once('|')
                .expect("a target and a change");
            format!("var q = S('{target}', {n}), v = {m}; try {{ {change}; }} catch (x) {{}}")
        }
        // Blocks and line breaks that enter inlines, which are split around them, and leave them; and children of blocks.
        "split" => {
            let (target, change) = random
                .of(&[
                    "I|q.append(B(v))", "I|q.prepend(B(v))", "I|q.append(B(v), T(v), B(v + 1))", "I|q.append(document.createElement('br'), T(v))",
                    "I|q.after(B(v))", "I|if (q.nextElementSibling) q.append(q.nextElementSibling)",
                    "I|if (q.previousElementSibling) q.prepend(q.previousElementSibling)", "I|q.textContent = ''", "I|q.className = C(v)",
                    "I|q.style.display = ['', 'block', 'contents', 'inline-block'][v % 4]", "N|q.remove()", "N|q.remove()", "N|q.parentNode.after(q)",
                    "N|q.parentNode.before(q)", "N|var i = q.parentNode; q.remove(); i.className = C(v)", "N|S(IN, v).append(q)",
                    "N|q.style.display = ['', 'inline', 'none'][v % 3]", "N|q.style.position = ['', 'absolute'][v % 2]", "I|q.remove()",
                    "div, section, p|q.append(B(v))", "div, section, p|q.prepend(B(v), B(v + 1))", "div > div, section > p, div > p|q.remove()",
                    "div, section|if (q.firstElementChild) q.append(q.firstElementChild)", "div, section|q.append(Object.assign(document.createElement('i'), { textContent: T(v) }))",
                ])
                .split_once('|')
                .expect("a target and a change");
            let target = match target {
                "I" => "IN".to_string(),
                "N" => "IN.replace(/,|$/g, ' > :not(span):not(i):not(b)$&')".to_string(),
                other => format!("'{other}'"),
            };
            format!("var IN = 'span, b, i, a, u, em', q = S({target}, {n}), v = {m}; try {{ {change}; }} catch (x) {{}}")
        }
        "focus" => format!("var q = S('input, button, [tabindex], textarea, select', {n}); if ({m} % 3) q.focus(); else document.activeElement.blur();"),
        other => unreachable!("{other}"),
    };
    format!("{on}{body}}}")
}

/// The names the writes use, taken from the page before the first one, so that both runs have the same.
const NAMES: &str = "window.S = function (s, n) { var all = document.body, a = [].slice.call(all.querySelectorAll(s));
      all.querySelectorAll('*').forEach(function (e) { if (e.shadowRoot) a.push.apply(a, e.shadowRoot.querySelectorAll(s)); });
      return a[n % a.length] || document.createElement('i'); };
    window.E = function (n) { return S('*:not(script):not(style)', n); };
    (function () { var c = {}, i = {}; document.querySelectorAll('*').forEach(function (e) {
      (e.getAttribute('class') || '').split(/\\s+/).forEach(function (n) { if (n) c[n] = 1; }); if (e.id) i[e.id] = 1; });
      var classes = Object.keys(c).concat('none'), ids = Object.keys(i).concat('none');
      window.C = function (n) { return classes[n % classes.length]; }; window.I = function (n) { return ids[n % ids.length]; };
      window.T = function (n) { return 'some words to wrap in a line '.repeat(n % 7); };
      window.B = function (n) { var b = document.createElement(['div', 'p'][n % 2]); b.className = C(n); b.textContent = ['', 'block'][n % 3 ? 1 : 0]; return b; };
      window.G = function (n) { return ['div', 'span', 'p', 'li', 'b', 'button', 'input'][n % 7]; }; })();";

/// No motion: it is compared at its own times, not here.
const STILL: &str = "<style>*, *::before, *::after { transition: none !important; animation: none !important; }</style>";

/// In place of [`STILL`]: what the random writes change moves over 100 ms. The time is the page's own, which stands while
/// script runs and builds are made, so both runs read at the same times. An inherited property moves on leaves alone: a
/// child that follows its moving parent would depend on how many frames there were.
const MOVING: &str = "<style>div, .f, .g, .q { transition: opacity .1s linear, background-color .1s linear, width .1s linear, margin-top .1s linear; }\
    .q { transition: opacity .1s linear, color .1s linear, padding-left .1s linear; }</style>";

/// On the pages that get turns of the pointer: the pointer and the focus change only what is painted, of the element
/// under it, of one beside it and of what is in it.
const POINTED: &str = "<style>.q:hover{background-color:rgb(0,90,90)}.f:hover ~ *{border-top-color:rgb(90,0,90)}div:hover{color:rgb(9,9,200)}\
    .c:active{background-color:rgb(200,200,0)}:focus{background-color:rgb(0,200,0)}</style>";

/// Few places, so that the pointer comes back to one.
fn turn_of_the_pointer(random: &mut Random) -> (usize, f32, f32) {
    (random.below(7), [20.0, 60.0, 140.0, 700.0][random.below(4)], [10.0, 30.0, 60.0, 110.0, 500.0][random.below(5)])
}

struct Page {
    engine: Engine,
    view: EngineViewId,
}

impl Page {
    fn new(html: &str) -> Page {
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
        let still = if html.contains(MOVING) { "" } else { STILL };
        engine.load_html(view, &format!("{html}{still}")).expect("load");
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

    /// Moves the pointer, takes it out of the view, presses, or lets go where nothing is clicked.
    fn point(&mut self, (what, x, y): (usize, f32, f32)) {
        match what {
            0..=3 => self.engine.mouse_move_at_point(self.view, x, y),
            4 => self.engine.mouse_leave(self.view),
            5 => {
                self.engine.mouse_move_at_point(self.view, x, y);
                self.engine.mouse_down_at_point(self.view, x, y);
            }
            _ => {
                self.engine.mouse_move_at_point(self.view, 790.0, 590.0);
                self.engine.release_at_point(self.view, 790.0, 590.0);
            }
        }
    }

    /// Lets time pass, in frames.
    fn wait(&mut self, ms: u64) {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        for _ in 0..ms.div_ceil(16) {
            runtime.block_on(self.engine.pump_live(self.view, 16));
        }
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
        let pointed = html.contains(POINTED);
        if pointed {
            let turn = turn_of_the_pointer(&mut random);
            partial.point(turn);
            whole.point(turn);
        }
        whole.run(&script);
        whole.engine.relayout(whole.view).expect("relayout");
        let want = whole.run(&ask);
        let made = if lost == Some(step) { "" } else { script.as_str() };
        // A write that its own task reads is laid out there, one that it does not after the task. In every mode `:focus`
        // follows a script's `focus()` after the task, so one with a `focus()` is not read in it. Nor with the pointer
        // there: what is under it is found after the task.
        let in_task = if random.below(2) == 0 && !made.contains(".focus()") && !pointed {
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
        // In the middle of what moves, or past its end; what the frames paint is not compared, only what comes after.
        let ms = if html.contains(MOVING) { [0, 48, 160][random.below(3)] } else { 0 };
        partial.wait(ms);
        whole.wait(ms);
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

/// What one element gives to others that no box says: floats beside size containers, a picture's sources, the buttons and
/// groups of a form, lists, a table, shadow trees, and blocks in inlines. Each page's first part is its own, and all of them share the rest.
const WITH_PARTS: [&str; 5] = [
    "<div class=o><div><div id=x><b class=f>f</b></div></div><div class=c><p class=q>t</p></div><div><div class=s><p class=q>t</p><i class=w>w</i></div></div>\
     <b class=g>g</b><div class=c><div class=d><p class=q>t</p></div></div></div><div class=pf>u</div><div class=c><p class=q>t <i class=w>w</i></p></div>",
    "<form><fieldset><legend>l</legend><input type=radio name=n><input type=radio name=n checked><button>one</button><i class=q>t</i></fieldset>\
     <input type=checkbox><input required placeholder=p><select><option>a<option selected>b c d</select><button>two</button><progress value=.5></progress>\
     <textarea>t</textarea></form><p class=q>t</p><input type=radio name=n form=x><details><summary>s</summary><p>d</p></details>",
    "<x-a><b>t</b><i slot=n class=q>n</i></x-a><p class=q>t</p><x-a class=k><div class=c><p class=q>t</p></div>text</x-a><div class=f>f</div><x-a></x-a>",
    "<ol><li>a<li class=q>b<li>c<ol><li>d</ol></ol><table><tr><td>a<td class=q>b<tr><td>c<td><b class=f>f</b></table><div class=c><ol start=3><li>e<li>f</ol></div>",
    "<div>x <span>y<div>1</div></span></div><div><b></b><p>2</p></div><section><p>3</p><i><u>z<div>4</div></u></i><p>5</p></section><div><a><div>6</div></a><div>7</div></div>\
     <div><em><em></em></em><div>8</div><div>9</div></div><span>w<br>v</span><p class=q>t</p>",
];

/// The part the pages share.
fn with_parts(own: &str) -> String {
    let image = "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";
    format!(
        "<!doctype html><style>.f{{float:left;width:50px;height:25px}}.g{{float:right;width:40px;height:25px}}.o{{display:flow-root}}.pf::before{{content:'b';float:left;height:30px}}\
         .c{{container-type:inline-size;min-height:9px}}.s{{container:z / size;height:20px}}.d{{container-type:inline-size;width:50%}}.w{{display:block;width:10cqw;padding-left:var(--v)}}\
         @container (min-width:1px){{.q{{z-index:7;color:#060}}}}@container (min-width:300px){{.q{{margin-left:9px}}}}@container z (max-height:30px){{.q{{top:3px}}}}\
         :default{{margin-left:4px}}:indeterminate{{margin-right:5px}}:checked + *{{color:#600}}:disabled{{color:#999}}:invalid{{border-top-width:3px}}\
         form:has(:checked) p, fieldset:disabled ~ *{{padding-left:2px}}:placeholder-shown{{width:77px}}details[open] + *{{color:#006}}[dir]{{margin-top:1px}}\
         li{{counter-increment:k}}li::after{{content:counter(k) '/' counters(k, '.')}}.k::part(p){{padding-left:6px}}:focus{{color:#a0a}}</style>\
         <body>{own}<picture><source srcset='{image}' width=30 height=12><img src='{image}' width=10></picture><div class=c><p class=q>t</p></div><script>\
         document.querySelectorAll('x-a').forEach(function (e) {{ e.attachShadow({{ mode: 'open' }}).innerHTML = '<style>:host{{display:block}}:host([on]){{color:#a50}}\
         ::slotted(*){{margin-left:3px}}::slotted(.q){{padding-top:2px}}.c{{container-type:inline-size}}@container (min-width:100px){{.q{{z-index:5}}}}.f{{float:left}}</style>\
         <div class=c><p class=q part=p>s</p><slot></slot></div><b class=f>f</b><slot name=n>fallback</slot>'; }});</script>"
    )
}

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

/// Random turns on one of [`WITH_PARTS`]: nothing that a build of a part leaves out keeps what the writes changed of it.
fn check_parts(page: usize, seeds: u64) {
    let (asked, mut kinds) = asked();
    kinds.extend(["part", "part", "split"].map(str::to_string));
    let kinds: Vec<&str> = kinds.iter().map(String::as_str).collect();
    let (html, seeds, mut partial) = (with_parts(WITH_PARTS[page]), asked.unwrap_or(seeds), 0);
    let found = |seed| {
        // Half of the seeds with the pointer, and half of those with transitions.
        let pointed = matches!(seed % 4, 1 | 2);
        let kinds = match seed % 3 {
            _ if pointed => &["paint", "paint", "part", "focus", "style", "class"][..],
            0 => kinds.as_slice(),
            1 if seed % 2 == 0 || page == 4 => &["split"][..],
            1 => &["part"][..],
            _ => &["part", "motion", "motion", "style", "text", "split"][..],
        };
        // Every other seed with transitions.
        let mut html = if seed % 2 == 0 { format!("{html}{MOVING}") } else { html.clone() };
        if pointed {
            html += POINTED;
        }
        compare(&html, seed, 9, kinds, None, &mut partial)
    };
    let elsewhere = || crate::kept_records::PATCHED_ELSEWHERE.with(std::cell::Cell::get);
    let before = elsewhere();
    let wrong: Vec<String> = (1..=seeds).filter_map(found).collect();
    let elsewhere = elsewhere() - before;
    eprintln!("PARTS page {page}: {seeds} seeds, {partial} layouts of a part, {elsewhere} restyles in other surroundings, {} runs differ", wrong.len());
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
    assert!(partial > seeds as usize, "only {partial} layouts were of a part");
}

/// For one of [`WITH_PARTS`].
const SEEDS: u64 = 18;

/// `cargo test -p rustkit-engine --features headless --lib partial_build_tests::sixty -- --ignored`
#[test]
#[ignore = "takes half an hour"]
fn sixty_turns_on_each_page_with_parts_answer_as_builds_of_the_whole_page() {
    (0..WITH_PARTS.len()).for_each(|page| check_parts(page, 60));
}

#[test]
fn floats_and_size_containers_answer_as_in_builds_of_the_whole_page() {
    check_parts(0, SEEDS);
}

#[test]
fn form_controls_answer_as_in_builds_of_the_whole_page() {
    check_parts(1, SEEDS);
}

#[test]
fn shadow_trees_answer_as_in_builds_of_the_whole_page() {
    check_parts(2, SEEDS);
}

#[test]
fn lists_and_tables_answer_as_in_builds_of_the_whole_page() {
    check_parts(3, SEEDS);
}

#[test]
fn blocks_in_inlines_answer_as_in_builds_of_the_whole_page() {
    check_parts(4, SEEDS);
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
