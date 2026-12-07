//! CQ-PROPS-CSSOM: `container`, `container-type` and `container-name` in an
//! element's `style` and in `getComputedStyle`, as Chrome for Testing
//! 148.0.7778.216 answers them: an invalid value is not kept, a valid one reads
//! back in its canonical spelling (`FOO/size` is `FOO / size`, `foo / normal` is
//! `foo`), the computed value is the canonical one (`none` / `normal` when unset),
//! and each name is in the computed style object. The values are WPT's
//! css/css-conditional/container-queries/container-{,type-,name-}parsing.html and
//! container-*computed.html, plus a few more. Each line is
//! `property|assigned|style read-back|computed`. `scroll-state` is left out: Chrome
//! accepts it, and the engine does not implement it. An escaped name (`\!escaped`) is
//! fix/css-supports-container's, where the name grammar lives.

use super::*;

const PROBE: &str = r#"(function () { var V = { 'container': ['initial','inherit','unset','revert','none','none / normal','inline-size','none / inline-size','size','block-size / size','inline-size / inline-size','size / size','foo','foo / normal','foo bar / size','foo bar / normal','FOO / size','FOO/size','  FOO  /size','normal / size','auto / size','none none','none inline-size','none / inline-size none','none / inline-size normal','none / none','none / auto','none / foo','#fff','1px','default','10px / inline-size','calc(3px) / inline-size','none / block-size','name / block-size','block-size / block-size','none / size style','foo /inline-size','foo/ inline-size','foo/inline-size','FoO / size'], 'container-type': ['initial','inherit','unset','revert','normal','size','inline-size','none','auto','block-size','normal normal','normal inline-size','inline-size normal','size inline-size','normal, normal','foo','"foo"','#fff','1px','default','size nonsense','style','inline-size style','style size','SIZE'], 'container-name': ['initial','inherit','unset','revert','none','foo','BAR','foo bar','foo foo','auto','normal','none none','foo, bar','#fff','1px','default','"initial"','"none"','"foo"','not','and','or','Not','aNd','oR','FoO','bar foo','foo foo bar','-foo','--foo','foo none'] }; var host = document.createElement('div'); document.body.appendChild(host); var out = []; ['container','container-type','container-name'].forEach(function (p) { out.push(p + ' in=' + (p in getComputedStyle(host))); V[p].forEach(function (v) { var d = document.createElement('div'); host.appendChild(d); d.style[p] = v; var s = d.style.getPropertyValue(p); out.push(p + '|' + v + '|' + s + '|' + getComputedStyle(d)[p]); d.remove(); }); }); return out.join('\n'); })()"#;

const CHROME: &str = r#"container in=true
container|initial|initial|none
container|inherit|inherit|none
container|unset|unset|none
container|revert|revert|none
container|none|none|none
container|none / normal|none|none
container|inline-size|inline-size|inline-size
container|none / inline-size|none / inline-size|none / inline-size
container|size|size|size
container|block-size / size|block-size / size|block-size / size
container|inline-size / inline-size|inline-size / inline-size|inline-size / inline-size
container|size / size|size / size|size / size
container|foo|foo|foo
container|foo / normal|foo|foo
container|foo bar / size|foo bar / size|foo bar / size
container|foo bar / normal|foo bar|foo bar
container|FOO / size|FOO / size|FOO / size
container|FOO/size|FOO / size|FOO / size
container|  FOO  /size|FOO / size|FOO / size
container|normal / size|normal / size|normal / size
container|auto / size|auto / size|auto / size
container|none none||none
container|none inline-size||none
container|none / inline-size none||none
container|none / inline-size normal||none
container|none / none||none
container|none / auto||none
container|none / foo||none
container|#fff||none
container|1px||none
container|default||none
container|10px / inline-size||none
container|calc(3px) / inline-size||none
container|none / block-size||none
container|name / block-size||none
container|block-size / block-size||none
container|none / size style||none
container|foo /inline-size|foo / inline-size|foo / inline-size
container|foo/ inline-size|foo / inline-size|foo / inline-size
container|foo/inline-size|foo / inline-size|foo / inline-size
container|FoO / size|FoO / size|FoO / size
container-type in=true
container-type|initial|initial|normal
container-type|inherit|inherit|normal
container-type|unset|unset|normal
container-type|revert|revert|normal
container-type|normal|normal|normal
container-type|size|size|size
container-type|inline-size|inline-size|inline-size
container-type|none||normal
container-type|auto||normal
container-type|block-size||normal
container-type|normal normal||normal
container-type|normal inline-size||normal
container-type|inline-size normal||normal
container-type|size inline-size||normal
container-type|normal, normal||normal
container-type|foo||normal
container-type|"foo"||normal
container-type|#fff||normal
container-type|1px||normal
container-type|default||normal
container-type|size nonsense||normal
container-type|style||normal
container-type|inline-size style||normal
container-type|style size||normal
container-type|SIZE|size|size
container-name in=true
container-name|initial|initial|none
container-name|inherit|inherit|none
container-name|unset|unset|none
container-name|revert|revert|none
container-name|none|none|none
container-name|foo|foo|foo
container-name|BAR|BAR|BAR
container-name|foo bar|foo bar|foo bar
container-name|foo foo|foo foo|foo foo
container-name|auto|auto|auto
container-name|normal|normal|normal
container-name|none none||none
container-name|foo, bar||none
container-name|#fff||none
container-name|1px||none
container-name|default||none
container-name|"initial"||none
container-name|"none"||none
container-name|"foo"||none
container-name|not||none
container-name|and||none
container-name|or||none
container-name|Not||none
container-name|aNd||none
container-name|oR||none
container-name|FoO|FoO|FoO
container-name|bar foo|bar foo|bar foo
container-name|foo foo bar|foo foo bar|foo foo bar
container-name|-foo|-foo|-foo
container-name|--foo|--foo|--foo
container-name|foo none||none"#;

/// A CSS-wide keyword in `style` over a sheet's `container: foo bar / size`, under a parent with
/// `container-name: par; container-type: inline-size`: each line is
/// `property=keyword|containerName|containerType|container`, Chrome for Testing 148.0.7778.216.
const WIDE_PROBE: &str = r#"(function () { var st = document.createElement('style'); st.textContent = '.s{container: foo bar / size} .p{container-name: par; container-type: inline-size}'; document.head.appendChild(st); var out = []; ['container', 'container-type', 'container-name'].forEach(function (p) { ['initial', 'unset', 'revert', 'revert-layer', 'inherit', 'none'].forEach(function (v) { var par = document.createElement('div'); par.className = 'p'; document.body.appendChild(par); var d = document.createElement('div'); d.className = 's'; par.appendChild(d); d.style.setProperty(p, v); var cs = getComputedStyle(d); out.push(p + '=' + v + '|' + cs.containerName + '|' + cs.containerType + '|' + cs.container); par.remove(); }); }); return out.join('\n'); })()"#;

const WIDE_CHROME: &str = r#"container=initial|none|normal|none
container=unset|none|normal|none
container=revert|none|normal|none
container=revert-layer|foo bar|size|foo bar / size
container=inherit|par|inline-size|par / inline-size
container=none|none|normal|none
container-type=initial|foo bar|normal|foo bar
container-type=unset|foo bar|normal|foo bar
container-type=revert|foo bar|normal|foo bar
container-type=revert-layer|foo bar|size|foo bar / size
container-type=inherit|foo bar|inline-size|foo bar / inline-size
container-type=none|foo bar|size|foo bar / size
container-name=initial|none|size|none / size
container-name=unset|none|size|none / size
container-name=revert|none|size|none / size
container-name=revert-layer|foo bar|size|foo bar / size
container-name=inherit|par|size|par / size
container-name=none|none|size|none / size"#;

fn run(probe: &str) -> Vec<String> {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 })
        .expect("view");
    engine.load_html(view, "<!doctype html><body></body>").expect("load");
    let v = engine.execute_script(view, probe).expect("script");
    v.strip_prefix("String(\"")
        .and_then(|s| s.strip_suffix("\")"))
        .unwrap_or(&v)
        .replace("\\\"", "\"")
        .replace("\\n", "\n")
        .replace("\\\\", "\\")
        .split('\n')
        .map(str::to_string)
        .collect()
}

fn differences(want: &str, got: &[String]) -> Vec<String> {
    let want: Vec<&str> = want.split('\n').collect();
    let mut wrong: Vec<String> = want
        .iter()
        .zip(got.iter())
        .filter(|(w, g)| *w != g)
        .map(|(w, g)| format!("chrome {w}\n  here {g}"))
        .collect();
    if want.len() != got.len() {
        wrong.push(format!("{} lines from Chrome, {} here", want.len(), got.len()));
    }
    wrong
}

#[test]
fn css_wide_keywords_on_the_container_properties_cascade_as_chrome() {
    let wrong = differences(WIDE_CHROME, &run(WIDE_PROBE));
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn container_properties_parse_serialize_and_compute_as_chrome() {
    let wrong = differences(CHROME, &run(PROBE));
    assert!(wrong.is_empty(), "{} lines differ:\n{}", wrong.len(), wrong.join("\n"));
}

/// `name in getComputedStyle(el)` is true exactly for properties whose declarations the engine
/// applies. Chrome for Testing 148 answers true for every name below except `foo`, `--x` and
/// `fooBar`; the `false` rows here are properties RustKit reads back but does not apply (measured
/// 12-07: a sheet value left the computed value as on an unstyled element), so a page that
/// feature-detects with `in` keeps its fallback for them.
#[test]
fn in_computed_style_is_true_only_for_applied_properties() {
    let probe = "String(['container', 'containerType', 'container-name', 'color', 'display', 'gridTemplateColumns', \
                 'marginInlineStart', 'cssFloat', 'webkitMaskImage', 'webkitLineClamp', 'maskImage', 'aspectRatio', \
                 'webkitTransform', 'webkitFlexGrow', 'webkitBoxShadow', 'webkitAnimation', 'flexFlow', \
                 'backgroundPositionX', 'background-position-y', 'foo', '--x', 'fooBar'] \
                 .map(function (n) { return n + '=' + (n in getComputedStyle(document.body)); }).join(' '))";
    let got = run(probe).join("\n");
    assert_eq!(
        got,
        "container=true containerType=true container-name=true color=true display=true gridTemplateColumns=true \
         marginInlineStart=true cssFloat=true webkitMaskImage=true webkitLineClamp=true maskImage=true aspectRatio=true \
         webkitTransform=false webkitFlexGrow=false webkitBoxShadow=false webkitAnimation=false flexFlow=false \
         backgroundPositionX=false background-position-y=false foo=false --x=false fooBar=false"
    );
}
