//! STYLE-IN: `'transform' in el.style` is the web's CSS feature test. With no `has` trap on the style
//! Proxies it was false for every property, so GSAP found no transform property on github.com and every
//! tween threw (`null.replace`), leaving the hero blank. The answers for `in`, hasOwnProperty,
//! Object.keys and for...in on element.style, getComputedStyle(), a rule's .style and
//! CSSStyleDeclaration.prototype are pinned to the pinned Chromium (tools/parity_oracle/style_in_cases.json,
//! written by style_in_log.mjs). A property the engine does not parse is a `gap`: claiming it would be a
//! faked API (scripts/tests/test_css_parsed_properties.py keeps the parsed list equal to the engine's arms).
use super::*;

fn cases() -> serde_json::Value {
    serde_json::from_str(include_str!("../../../tools/parity_oracle/style_in_cases.json")).unwrap()
}

/// One case's script on the case file's page, its completion value as a string, or the exception.
fn answer(page: &str, js: &str) -> String {
    let bindings = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    bindings.set_document(Rc::new(Document::parse_html(page).unwrap())).unwrap();
    match bindings.evaluate(js) {
        Ok(JsValue::String(s)) => s,
        Ok(JsValue::Boolean(b)) => b.to_string(),
        Ok(other) => format!("{other:?}"),
        Err(e) => format!("THREW {e}"),
    }
}

#[test]
fn style_declarations_answer_in_as_chrome_does() {
    let data = cases();
    let page = data["page"].as_str().unwrap();
    let cases = data["cases"].as_array().unwrap();
    assert!(cases.len() >= 204, "the case file lost cases: {}", cases.len());
    let (mut wrong, mut gaps) = (Vec::new(), 0);
    for case in cases {
        let (name, js) = (case["name"].as_str().unwrap(), case["js"].as_str().unwrap());
        let chrome = case["chrome"].as_str().expect("run style_in_log.mjs --write");
        // A gap (a CSS property the engine does not parse, or one of the R1/R2 sequences where Chrome's
        // named-property model throws or hides a name): `engine` is the answer pinned for it.
        // `inline for-in has transform, cssText, 0` is a Boa-only Proxy `for...in` gap; SG matches Chrome.
        let expected = match case.get("gap") {
            Some(_) if name == "inline for-in has transform, cssText, 0" => chrome,
            Some(_) => {
                gaps += 1;
                case["engine"].as_str().expect("a gap names the engine's answer")
            }
            None => chrome,
        };
        let ours = answer(page, js);
        if ours != expected {
            wrong.push(format!("{name}\n    chrome: {chrome}\n    want:   {expected}\n    ours:   {ours}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {} cases differ:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
    assert!(gaps <= 13, "the known differences grew to {gaps}");
}

/// CSS.supports and `in` read one list: a drawn property is supported (an SVG paint property too); one
/// the engine drops, or parses and does not draw (`perspective`, masks, `contain`), is not.
#[test]
fn css_supports_and_in_agree_on_property_names() {
    let page = cases()["page"].as_str().unwrap().to_string();
    let js = "var s = document.getElementById('d').style; \
              ['transform', 'background-color', 'float', '-webkit-line-clamp', 'fill', 'mask-image', 'contain', \
               '-webkit-transform', 'background-position-x', 'background-position-y', 'perspective', 'mask-mode', 'frob'].map(function (n) { \
                 return n + ':' + CSS.supports(n, 'inherit') + '/' + (n in s); }).join(' ')";
    assert_eq!(
        answer(&page, js),
        "transform:true/true background-color:true/true float:true/true -webkit-line-clamp:true/true \
         fill:true/true mask-image:false/false contain:false/false -webkit-transform:true/true \
         background-position-x:true/true background-position-y:true/true perspective:false/false mask-mode:false/false frob:false/false"
    );
}

/// Property names read and write through each declaration's Proxy as before STYLE-IN.
#[test]
fn property_names_read_and_write_through_every_declaration() {
    let page = cases()["page"].as_str().unwrap().to_string();
    let js = "var el = document.getElementById('d'), s = el.style; \
              s.backgroundColor = 'red'; s['z-index'] = '3'; s.cssFloat = 'left'; s.webkitLineClamp = '2'; \
              s.setProperty('--x', '5'); \
              var r = document.getElementById('st').sheet.cssRules[0].style; r.zIndex = '4'; \
              var c = getComputedStyle(el), threw = 'no'; \
              try { c.zIndex = '9'; } catch (e) { threw = e.name; } \
              [el.getAttribute('style'), s.backgroundColor, s['background-color'], s.cssFloat, s.float, \
               s.WebkitLineClamp, r.zIndex, r.cssText, c.zIndex, c['z-index'], c.cssFloat, threw].join('|')";
    assert_eq!(
        answer(&page, js),
        "color: blue; --x: 5; background-color: red; z-index: 3; float: left; -webkit-line-clamp: 2;\
         |red|red|left|left|2|4|color: red; --y: 2; z-index: 4;|3|3|left|NoModificationAllowedError"
    );
}

/// R2: a frozen declaration, or one holding a non-configurable property of its own, answers as its target
/// does instead of breaking a Proxy invariant (a TypeError from hasOwnProperty, Object.keys or
/// Object.freeze). Develop did not throw, and frameworks freeze objects.
/// Chrome 148 differs on purpose (case file `seq frozen or pinned declaration`): its freeze throws, and
/// a data define on a name writes the declaration.
#[test]
fn frozen_or_pinned_declarations_do_not_throw() {
    let page = cases()["page"].as_str().unwrap().to_string();
    let js = "var a = document.getElementById('d').style, b = document.body.style, r = []; \
              function t(f) { try { r.push(String(f())); } catch (e) { r.push('THREW ' + e.name); } } \
              t(function () { Object.defineProperty(a, 'x', { value: 1, enumerable: true }); \
                              Object.defineProperty(a, 'transform', { value: 2, enumerable: true }); return 'ok'; }); \
              t(function () { return [a.hasOwnProperty('transform'), a.hasOwnProperty('x'), a.hasOwnProperty('color'), a.transform].join('/'); }); \
              t(function () { var k = Object.keys(a); \
                              return [k.indexOf('x') >= 0, k.filter(function (n) { return n === 'transform'; }).length, k.indexOf('color') >= 0].join('/'); }); \
              t(function () { Object.freeze(b); return Object.isFrozen(b); }); \
              t(function () { return [Object.keys(b).length, b.hasOwnProperty('color'), 'color' in b, '0' in b].join('/'); }); \
              r.join('|')";
    assert_eq!(answer(&page, js), "ok|true/true/true/2|true/1/true|true|0/false/true/false");
}

/// R2: `cssFloat` is an attribute of the prototype, not an own property of a declaration (Chromium's
/// own names leave it out, style_in_cases.json `inline own names include dashed`).
#[test]
fn css_float_is_the_prototypes() {
    let page = cases()["page"].as_str().unwrap().to_string();
    let js = "var el = document.getElementById('d'), s = el.style, c = getComputedStyle(el), \
              r = document.getElementById('st').sheet.cssRules[0].style; \
              [s.hasOwnProperty('cssFloat'), 'cssFloat' in s, c.hasOwnProperty('cssFloat'), 'cssFloat' in c, \
               r.hasOwnProperty('cssFloat'), 'cssFloat' in r, Object.keys(s).indexOf('cssFloat'), \
               CSSStyleDeclaration.prototype.hasOwnProperty('cssFloat')].join()";
    assert_eq!(answer(&page, js), "false,true,false,true,false,true,-1,true");
}

/// R2: listing a computed declaration's keys reads no value: a name's descriptor there is an accessor,
/// so `Object.keys(getComputedStyle(el))` does not compute every property (see READS for its cost).
/// Chrome 148 reports a data descriptor (case file `seq computed keys and descriptor`).
#[test]
fn listing_computed_keys_reads_no_value() {
    let page = cases()["page"].as_str().unwrap().to_string();
    let js = "var c = getComputedStyle(document.getElementById('d')), k = Object.keys(c), \
              d = Object.getOwnPropertyDescriptor(c, 'color'); \
              [k.indexOf('color') >= 0, typeof d.get, 'value' in d, d.enumerable, d.get() === c.color].join()";
    // The getter reads what `c.color` reads (this harness has no layout, so that is the declared value).
    assert_eq!(answer(&page, js), "true,function,false,true,true");
}

/// R1: a page that takes a property over (defineProperty, configurable or not), patches the prototype,
/// seals, freezes or derives from a declaration gets no TypeError, on element.style and a rule's .style.
/// Each sequence runs in strict mode, where a refused write throws. (Chromium: a defined property is
/// listed once, and two writes past a patched prototype both work.)
/// Chrome 148 throws on seal and freeze, and its patched prototype accessor hides the name (case file
/// `seq pages take over declarations`); here no page sequence throws.
#[test]
fn pages_that_take_over_declarations_get_no_type_error() {
    let page = cases()["page"].as_str().unwrap().to_string();
    let js = "(function () { 'use strict'; \
      var out = []; \
      function t(name, f) { try { out.push(name + '=' + f()); } catch (e) { out.push(name + '=THREW ' + e.name); } } \
      function fresh(kind) { var d = document.createElement('div'); d.style.color = 'red'; document.body.appendChild(d); \
        if (kind === 'inline') return d.style; \
        var st = document.createElement('style'); st.textContent = '.q' + out.length + ' { color: red }'; \
        document.head.appendChild(st); return st.sheet.cssRules[0].style; } \
      ['inline', 'rule'].forEach(function (k) { \
        t(k + ' define-configurable', function () { var s = fresh(k), v = 'x'; \
          Object.defineProperty(s, 'color', { get: function () { return v; }, set: function (n) { v = n; }, configurable: true, enumerable: true }); \
          s.color = 'y'; var keys = Object.keys(s); \
          return [s.color, keys.filter(function (n) { return n === 'color'; }).length, s.hasOwnProperty('color')].join('/'); }); \
        t(k + ' define-fixed', function () { var s = fresh(k); \
          Object.defineProperty(s, 'width', { value: '5px', enumerable: true }); \
          return [s.width, Object.keys(s).filter(function (n) { return n === 'width'; }).length, s.hasOwnProperty('width')].join('/'); }); \
        t(k + ' sealed', function () { var s = fresh(k); Object.seal(s); s.color = 'blue'; \
          return [Object.isSealed(s), Object.keys(s).length, s.color].join('/'); }); \
        t(k + ' frozen', function () { var s = fresh(k); Object.freeze(s); \
          return [Object.isFrozen(s), Object.keys(s).length, 'color' in s].join('/'); }); \
        t(k + ' derived', function () { var o = Object.create(fresh(k)); \
          return ['color' in o, o.hasOwnProperty('color'), Object.keys(o).length, o.color].join('/'); }); \
      }); \
      CSSStyleDeclaration.prototype.width = 'proto'; \
      Object.defineProperty(CSSStyleDeclaration.prototype, 'height', { get: function () { return 'proto'; }, set: function () {}, configurable: true }); \
      ['inline', 'rule'].forEach(function (k) { \
        t(k + ' patched-data', function () { var s = fresh(k); s.width = '1px'; s.width = '2px'; \
          return [s.width, s.hasOwnProperty('width'), Object.keys(s).indexOf('width') >= 0].join('/'); }); \
        t(k + ' patched-getter', function () { var s = fresh(k); s.height = '3px'; \
          return [s.height, s.getPropertyValue('height'), Object.keys(s).indexOf('height') >= 0].join('/'); }); \
      }); \
      delete CSSStyleDeclaration.prototype.width; delete CSSStyleDeclaration.prototype.height; \
      return out.join('|'); })()";
    assert_eq!(
        answer(&page, js),
        "inline define-configurable=y/1/true|inline define-fixed=5px/1/true|inline sealed=true/0/blue|\
         inline frozen=true/0/true|inline derived=true/false/0/red|\
         rule define-configurable=y/1/true|rule define-fixed=5px/1/true|rule sealed=true/0/blue|\
         rule frozen=true/0/true|rule derived=true/false/0/red|\
         inline patched-data=2px/true/true|inline patched-getter=3px/3px/true|\
         rule patched-data=2px/true/true|rule patched-getter=3px/3px/true"
    );
}

/// `env()` and `var()` make any property's value supported, unknown names and `display` too; iOS 11's
/// `constant()` never is (Chrome 148, as @supports: tools/parity_oracle/css_env_cases.json).
#[test]
fn css_supports_takes_env_and_var_and_refuses_constant() {
    let page = cases()["page"].as_str().unwrap().to_string();
    let js = "[CSS.supports('padding', 'env(safe-area-inset-top)'), CSS.supports('padding', 'max(0px, env(safe-area-inset-top))'), \
              CSS.supports('padding', 'env(nope)'), CSS.supports('display', 'env(nope)'), CSS.supports('display', 'var(--d)'), \
              CSS.supports('position', 'var(--p, sticky)'), CSS.supports('padding', 'constant(safe-area-inset-top)'), \
              CSS.supports('(padding: env(safe-area-inset-top))'), CSS.supports('(padding: constant(safe-area-inset-top))')].join()";
    assert_eq!(answer(&page, js), "true,true,true,true,true,true,false,true,false");
}

/// R1: the name tables are built on a page's first style access, so building them (and `in`, index
/// tests, key lists) must leave the page's `RegExp.$1` alone: `if (/(\d+)/.test(x)) el.style.left =
/// RegExp.$1 + 'px'` would otherwise write `px` once per page.
#[test]
fn the_first_style_access_keeps_the_pages_regexp_match() {
    let page = cases()["page"].as_str().unwrap().to_string();
    let js = "var el = document.getElementById('d'); /(\\d+)/.test('x42'); \
              var s = el.style, a = ['transform' in s, '0' in s, '5' in s, s.hasOwnProperty('1'), \
                                     Object.keys(s).length > 200, s.hasOwnProperty('zIndex')].join('/'); \
              s.left = RegExp.$1 + 'px'; [a, RegExp.$1, el.style.left].join()";
    assert_eq!(answer(&page, js), "true/true/false/true/true/true,42,42px");
}

/// R1: the first style access calls no built-in a page can replace (split, replace, sort, push, ...),
/// and the descriptors the traps report take no inherited `get` from a polluted Object.prototype.
/// (Polluting `get` before the first access breaks `styleFor`'s own defineProperty: listed, not here.)
#[test]
fn the_name_tables_call_nothing_a_page_replaced() {
    let page = cases()["page"].as_str().unwrap().to_string();
    let js = "var ran = []; function spy(name) { return function () { ran.push(name); throw new Error(name); }; } \
              var keep = Array.prototype.push; \
              [[String.prototype, 'split'], [String.prototype, 'replace'], [String.prototype, 'indexOf'], \
               [String.prototype, 'slice'], [String.prototype, 'toUpperCase'], [Array.prototype, 'sort'], \
               [Array.prototype, 'concat']].forEach(function (b) { b[0][b[1]] = spy(b[1]); }); \
              Array.prototype.push = function () { if (this !== ran) ran[ran.length] = 'push'; return keep.apply(this, arguments); }; \
              var s = document.getElementById('d').style; \
              Object.defineProperty(Object.prototype, 'get', { get: function () { ran[ran.length] = 'proto.get'; }, configurable: true }); \
              var out = ['transform' in s, s.hasOwnProperty('backgroundColor'), \
                Object.keys(s).indexOf('zIndex') >= 0, typeof Object.getOwnPropertyDescriptor(s, 'color').value].join('/'); \
              delete Object.prototype.get; Array.prototype.push = keep; out + '|' + ran.join()";
    assert_eq!(answer(&page, js), "true/true/true/string|");
}

/// Opcodes one execution of `op` costs, net of the empty loop.
fn per_op(op: &str) -> f64 {
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    b.set_document(Rc::new(
        Document::parse_html(
            "<html><head><style>.r { color: red }</style></head>\
             <body><div id=t class=r style='left: 1px; top: 2px; background-color: red'></div></body></html>",
        )
        .unwrap(),
    ))
    .unwrap();
    b.evaluate("var el = document.getElementById('t'), s = el.style, c = getComputedStyle(el), x; c.width; 'ok'")
        .unwrap();
    let total = |rep: String| -> u64 {
        let l = rep.lines().find_map(|l| l.strip_prefix("vm stats: ").map(str::to_string)).unwrap();
        l.split_whitespace().next().unwrap().parse().unwrap()
    };
    let run = |body: &str| -> u64 {
        let before = total(rustkit_js::vm_stats_report());
        b.evaluate(&format!("(function(){{ for (var i = 0; i < 1000; i++) {{ {body} }} return 'ok' }})()"))
            .unwrap();
        total(rustkit_js::vm_stats_report()) - before
    };
    let empty = run("");
    (run(op) as f64 - empty as f64) / 1000.0
}

/// (name, loop body, budget in opcodes): style reads are hot, and the property names must not make a
/// read dearer. Measured on develop 21eb4b104 / with STYLE-IN: s.left 117.3 / 117.3, s.backgroundColor
/// 117.8 / 117.8, s.getPropertyValue 120.0 / 120.0, c.color 252.8 / 252.8, c.backgroundColor 94.9 / 94.9,
/// c.getPropertyValue 264.8 / 267.8, `'transform' in s` 5.0 (always false) / 41.0 (the `has` trap).
/// `Object.keys(getComputedStyle(el))`: 339 on develop, 29,993 with STYLE-IN (5eda78251: every name
/// gets its accessor) for 242 names; the budget is that per name for the 327 there are with the aliases,
/// plus 10%.
const READS: &[(&str, &str, f64)] = &[
    ("x = s.left", "x = s.left", 130.0),
    ("x = s.backgroundColor", "x = s.backgroundColor", 130.0),
    ("x = s.getPropertyValue('left')", "x = s.getPropertyValue('left')", 135.0),
    ("x = c.color", "x = c.color", 280.0),
    ("x = c.backgroundColor", "x = c.backgroundColor", 105.0),
    ("x = c.getPropertyValue('color')", "x = c.getPropertyValue('color')", 295.0),
    ("x = 'transform' in s", "x = 'transform' in s", 50.0),
    // A fresh computed declaration each time, so nothing is cached between runs.
    ("x = Object.keys(getComputedStyle(el)).length", "x = Object.keys(getComputedStyle(el)).length", 44500.0),
];

/// The measuring half, run in a child process (the VM's counter switch is read once per process).
#[test]
#[ignore]
fn style_read_cost_child() {
    for (name, op, _) in READS {
        println!("COST|{name}|{:.1}", per_op(op));
    }
}

#[test]
fn style_reads_stay_cheap() {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "style_in_tests::style_read_cost_child", "--ignored", "--nocapture", "--test-threads=1"])
        .env("RUSTKIT_VM_STATS", "1")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    let (mut over, mut seen) = (Vec::new(), 0);
    for l in text.lines().filter_map(|l| l.find("COST|").map(|i| &l[i + 5..])) {
        let mut p = l.splitn(2, '|');
        let name = p.next().unwrap();
        let n: f64 = p.next().unwrap().parse().unwrap();
        let budget = READS.iter().find(|o| o.0 == name).unwrap().2;
        println!("COST {name:<36} {n:>9.1} (budget {budget})");
        seen += 1;
        if n > budget {
            over.push(format!("{name}: {n:.1} > {budget}"));
        }
    }
    assert_eq!(seen, READS.len(), "the child measured every read:\n{text}");
    assert!(over.is_empty(), "style reads over budget (opcodes per read): {over:?}");
}

#[test]
fn modern_white_space_supports_keyword_pairs() {
    let js = "[CSS.supports('white-space', 'preserve nowrap'), CSS.supports('white-space', 'wrap preserve'), \
        CSS.supports('white-space', 'wrap wrap'), CSS.supports('white-space', 'pre wrap'), \
        CSS.supports('white-space-collapse', 'preserve-breaks'), CSS.supports('text-wrap-mode', 'nowrap'), \
        CSS.supports('text-wrap-mode', 'balance')].join()";
    assert_eq!(answer("<!doctype html><body>", js), "true,true,false,false,true,true,false");
}

#[test]
fn modern_white_space_requires_css_separators() {
    let js = "[CSS.supports('white-space', 'preserve-breaks nowrap'), \
        CSS.supports('white-space', 'preserve-breaks\\u00a0nowrap')].join()";
    assert_eq!(answer("<!doctype html><body>", js), "true,false");
}
