//! DOM-GAPS-WEB1000 A2 (Reduce's WEB-1000 cluster, via ZeuzGb #359): canvas hit tests and Path2D.
//! Bot-check scripts (AWS WAF style) run a winding test: two nested rects, then `isPointInPath(x, y,
//! 'evenodd')` inside the inner one must be false, and the same test on a `Path2D`. Expected
//! values: Chrome for Testing 148.0.7778.216, headless `--dump-dom` of the same script
//! (2026-12-09).
//!
//! Runs in the engine headless lib suite (gate stage 1).

use super::*;

const SCRIPT: &str = r#"(function () {
var r=[]; function rec(k,f){ try { r.push(k+'='+f()); } catch(e) { r.push(k+'=!'+e.name); } }
var c=document.createElement('canvas'); c.width=50; c.height=50; var x=c.getContext('2d');
// Current path: the fingerprint winding test.
x.beginPath(); x.rect(0,0,10,10); x.rect(2,2,6,6);
rec('cur.evenodd.in', function(){ return x.isPointInPath(5,5,'evenodd'); });
rec('cur.nonzero.in', function(){ return x.isPointInPath(5,5); });
rec('cur.evenodd.ring', function(){ return x.isPointInPath(1,1,'evenodd'); });
rec('cur.out', function(){ return x.isPointInPath(20,20); });
rec('cur.edge', function(){ return x.isPointInPath(10,5); });
x.beginPath(); x.arc(25,25,10,0,Math.PI*2);
rec('arc.in', function(){ return x.isPointInPath(25,25); });
rec('arc.corner', function(){ return x.isPointInPath(16,16); });
rec('stroke.on', function(){ x.lineWidth=4; return x.isPointInStroke(35,25); });
// Path2D.
rec('p2d.type', function(){ return typeof Path2D; });
rec('p2d.rect', function(){ var p=new Path2D(); p.rect(0,0,10,10); p.rect(2,2,6,6); return x.isPointInPath(p,5,5,'evenodd')+'/'+x.isPointInPath(p,5,5); });
rec('p2d.svg', function(){ var p=new Path2D('M0 0 L20 0 L20 20 Z'); return x.isPointInPath(p,15,5)+'/'+x.isPointInPath(p,5,15); });
rec('p2d.copy', function(){ var a=new Path2D(); a.rect(30,30,5,5); var b=new Path2D(a); return x.isPointInPath(b,32,32); });
rec('p2d.add', function(){ var a=new Path2D(), b=new Path2D(); b.rect(40,40,5,5); a.addPath(b); return x.isPointInPath(a,42,42); });
rec('p2d.fill', function(){ var p=new Path2D(); p.rect(0,0,4,4); x.fillStyle='#f00'; x.fill(p); return x.getImageData(1,1,1,1).data[0]; });
rec('p2d.stroke', function(){ var p=new Path2D(); p.moveTo(0,45); p.lineTo(50,45); x.lineWidth=2; x.strokeStyle='#0f0'; x.stroke(p); return x.getImageData(20,45,1,1).data[1]; });
rec('p2d.instroke', function(){ var p=new Path2D(); p.moveTo(0,45); p.lineTo(50,45); x.lineWidth=2; return x.isPointInStroke(p,20,45); });
rec('p2d.clip', function(){ x.save(); var p=new Path2D(); p.rect(10,10,2,2); x.clip(p); x.fillStyle='#00f'; x.fillRect(0,0,50,50); x.restore(); return x.getImageData(11,11,1,1).data[2]+','+x.getImageData(30,1,1,1).data[2]; });
rec('p2d.proto', function(){ return ['moveTo','lineTo','arc','arcTo','bezierCurveTo','quadraticCurveTo','ellipse','rect','roundRect','closePath','addPath'].filter(function(m){return typeof Path2D.prototype[m]!=='function';}).join(',')||'all'; });
rec('p2d.badenum', function(){ var p=new Path2D(); return x.isPointInPath(p,1,1,'bogus'); });
rec('p2d.notpath', function(){ return x.isPointInPath({},1,1); });
return r.join('|');
})()"#;

/// Every probe, in order, as Chrome 148 answers it.
const CHROME_148: &[&str] = &[
    "cur.evenodd.in=false",
    "cur.nonzero.in=true",
    "cur.evenodd.ring=true",
    "cur.out=false",
    "cur.edge=true",
    "arc.in=true",
    "arc.corner=false",
    "stroke.on=true",
    "p2d.type=function",
    "p2d.rect=false/true",
    "p2d.svg=true/false",
    "p2d.copy=true",
    "p2d.add=true",
    "p2d.fill=255",
    "p2d.stroke=255",
    "p2d.instroke=true",
    "p2d.clip=255,0",
    "p2d.proto=all",
    "p2d.badenum=!TypeError",
    "p2d.notpath=!TypeError",
];

#[test]
fn hit_tests_and_path2d_answer_as_chrome() {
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
