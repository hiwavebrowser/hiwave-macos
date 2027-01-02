//! `Array.prototype.sort` with a comparator that is exactly `return a - b` (or `b - a`) over its two plain
//! parameters compares two Numbers natively: the answers are Chrome's (Chrome for Testing 148.0.7778.216 and
//! node 22 agree on every line below), and the function is not called for such a pair. Any other comparator,
//! and any pair that is not two Numbers, is called as before.

use rustkit_js::{JsRuntime, JsValue};

fn run(src: &str) -> String {
    let mut rt = JsRuntime::new().unwrap();
    match rt.evaluate_script(src).unwrap() {
        JsValue::String(s) => s,
        other => format!("{other:?}"),
    }
}

const CASES: &str = r#"var r = [];
r.push([5,1,4,2,3,10,9].sort(function(a,b){return a-b;}).join());
r.push([5,1,4,2,3,10,9].sort(function(a,b){return b-a;}).join());
r.push([5,1,4,2,3].sort((a,b)=>a-b).join(), [5,1,4,2,3].sort((x,y)=>(y)-(x)).join());
r.push([Infinity,1,Infinity,-Infinity,NaN,3,-0,0].sort((a,b)=>a-b).map(String).join());
r.push(['10',9,'8',7,'x',1].sort((a,b)=>a-b).join());
r.push([3,1,2].toSorted((a,b)=>b-a).join());
r.push([3,,1,undefined,2].sort((a,b)=>a-b).map(String).join());
var n=0; var o=[{valueOf(){n++;return 3}},{valueOf(){n++;return 1}},{valueOf(){n++;return 2}}];
o.sort((a,b)=>a-b); r.push(o.map(Number).join(), n>0);
var calls=0; [3,1,2].sort(function(a,b){calls++;return a-b;}); r.push(calls>0);
var c2=0; [3,1,2].sort(function(a,b){return a-b+(c2++,0);}); r.push(c2>0);
r.push([3,1,2,10].sort((a,b=0)=>a-b).join(), [3,1,2,10].sort((a,b)=>b-b).join(), [3,1,2,10].sort((a,a2)=>a2-a2).join());
r.push([1n,3n,2n].sort((a,b)=>a-b<0n?-1:1).join());
r.push([3,1,2].sort((a,b)=>{return a-b;}).join(), [3,1,2].sort(function(a,b){ 'use strict'; return a-b; }).join());
r.push([0.5,0.25,2**53,2**53+2].sort((a,b)=>b-a).join());
r.join('|')
"#;

#[test]
fn numeric_difference_comparators_answer_as_chrome_does() {
    assert_eq!(
        run(CASES),
        "1,2,3,4,5,9,10|10,9,5,4,3,2,1|1,2,3,4,5|5,4,3,2,1|-Infinity,0,0,1,3,Infinity,Infinity,NaN|1,7,8,9,10,x|3,2,1|1,2,3,undefined,|1,2,3|true|true|true|1,2,3,10|3,1,2,10|3,1,2,10|1,2,3|1,2,3|1,2,3|9007199254740994,9007199254740992,0.5,0.25"
    );
}

/// Forms that look like `a - b` but are not an ordinary function: answers from Chrome for Testing 148.0.7778.216.
#[test]
fn comparators_that_are_not_plain_functions_answer_as_chrome_does() {
    let src = r#"var r = [];
function t(name, f) { try { r.push(name + '=' + f()); } catch (e) { r.push(name + '=' + e.constructor.name); } }
class C { constructor(a, b) { return a - b; } }
t('class', () => [3,1,2].sort(C).join());
t('bound', () => [3,1,2].sort(function(a,b){return a-b;}.bind(null)).join());
var calls = 0; var px = new Proxy(function(a,b){return a-b;}, { apply(t, th, args) { calls++; return Reflect.apply(t, th, args); } });
t('proxy', () => [3,1,2].sort(px).join() + ',' + (calls > 0));
var o = { m(a, b) { return a - b; } };
t('method', () => [3,1,2].sort(o.m).join());
function* g(a, b) { return a - b; }
t('generator', () => [3,1,2].sort(g).join());
async function as(a, b) { return a - b; }
t('async', () => [3,1,2].sort(as).join());
t('arrow-async', () => [3,1,2].sort(async (a, b) => a - b).join());
t('class-toSorted', () => [3,1,2].toSorted(C).join());
r.join('|')"#;
    assert_eq!(
        run(src),
        "class=TypeError|bound=1,2,3|proxy=1,2,3,true|method=1,2,3|generator=3,1,2|async=3,1,2|arrow-async=3,1,2|class-toSorted=TypeError"
    );
}
