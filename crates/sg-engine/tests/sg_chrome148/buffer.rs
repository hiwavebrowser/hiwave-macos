//! `ArrayBuffer`, without what is in one: only a view shows that.
use super::*;

/// Stands before each program. `T` prints what a function returns or throws and what was written down in `L`
/// meanwhile; `N` makes an object that writes its name down when it is converted.
const PRELUDE: &str = r#"var L = [];
function show(r) { return r instanceof ArrayBuffer ? 'AB(' + (r.detached ? 'detached ' : '') + r.byteLength + (r.resizable ? '/' + r.maxByteLength : '') + ')' : String(r); }
function T(f) { var r; try { r = show(f()); } catch (e) { r = e && e.name ? e.name + ': ' + e.message : 'threw ' + e; } print(r, '|', L.join(' ')); L = []; }
function N(n, v) { return {valueOf() { L.push(n); return typeof v === 'function' ? v() : v; }}; }
"#;

/// The objects, their getters and methods on what is no buffer, and buffers as any other object.
const SHAPE: &[&str] = &[
    r#"function d(w,o){Reflect.ownKeys(o).forEach(k=>{var p=Object.getOwnPropertyDescriptor(o,k),f=x=>typeof x=='function'?x.name+'/'+x.length+('prototype'in x?' new':''):typeof x;print(w,String(k),(p.writable?'w':'')+(p.enumerable?'e':'')+(p.configurable?'c':''),'value'in p?f(p.value):'get '+f(p.get)+' set '+f(p.set))})}
d('AB',ArrayBuffer);d('P',ArrayBuffer.prototype);print(typeof SharedArrayBuffer,Reflect.ownKeys(new ArrayBuffer(1)).length,Object.prototype.toString.call(new ArrayBuffer(1)),new ArrayBuffer(1)+'')"#,
    r#"var P=ArrayBuffer.prototype;['byteLength','maxByteLength','resizable','detached'].forEach(k=>{var g=Object.getOwnPropertyDescriptor(P,k).get;[P,{},1,undefined,null,'s',[]].forEach(v=>{L.push(k);T(()=>g.call(v))})});
['slice','resize','transfer','transferToFixedLength'].forEach(k=>[P,{},1,undefined,null,'s',[]].forEach(v=>{L.push(k);T(()=>P[k].call(v,N('arg',1)))}));
T(()=>P.byteLength);[undefined,null,{},[],new ArrayBuffer(1),1].forEach(v=>T(()=>ArrayBuffer.isView(v)));T(()=>ArrayBuffer.isView())"#,
    r#"T(()=>{var b=new ArrayBuffer(3);b.x=1;Object.freeze(b);return b.transfer()});
T(()=>JSON.stringify(new ArrayBuffer(2)));T(()=>Object.keys(new ArrayBuffer(2)).length);T(()=>new ArrayBuffer(2)[0]);T(()=>{var b=new ArrayBuffer(2);b[0]=5;return b[0]});T(()=>'byteLength' in ArrayBuffer.prototype);
T(()=>{ArrayBuffer.prototype.byteLength});T(()=>ArrayBuffer.prototype.toString.call(1));T(()=>new ArrayBuffer(1).constructor===ArrayBuffer);T(()=>ArrayBuffer.length);T(()=>new ArrayBuffer(1)==new ArrayBuffer(1));
T(()=>new ArrayBuffer(1,function(){}));var f=function(){};f.maxByteLength=5;T(()=>new ArrayBuffer(1,f));T(()=>new ArrayBuffer(1,Object('x')));
function F(){}F.prototype=5;T(()=>Object.getPrototypeOf(Reflect.construct(ArrayBuffer,[1],F))===ArrayBuffer.prototype);T(()=>new ArrayBuffer(N('x',{})));T(()=>new ArrayBuffer({valueOf(){throw 7}}));T(()=>new ArrayBuffer(1,{get maxByteLength(){throw 8}}));
T(()=>new (ArrayBuffer.bind(null,6)));T(()=>new ArrayBuffer(1).slice.name)"#,
];

/// The constructor: how it converts its arguments, in which order, and the lengths it refuses.
const MAKE: &[&str] = &[
    "T(()=>ArrayBuffer());T(()=>ArrayBuffer(1));T(()=>new ArrayBuffer());[undefined,null,true,'3','x',1.9,-0.5,-1,NaN,Infinity,-Infinity,2**53,2**53-1,2**33,Symbol('s'),{},[],[4],'0x10'].forEach(v=>{L.push(typeof v+' '+String(v));T(()=>new ArrayBuffer(v))})",
    "[undefined,null,1,'x',{},{maxByteLength:undefined},{maxByteLength:null},{maxByteLength:8},{maxByteLength:3},{maxByteLength:4},{maxByteLength:-1},{maxByteLength:'8.7'},{maxByteLength:NaN},{maxByteLength:2**53},{maxByteLength:2**37},{maxByteLength:Symbol()}].forEach((o,i)=>{L.push(i);T(()=>new ArrayBuffer(4,o))})",
    r#"var nt=function(){}.bind();Object.defineProperty(nt,'prototype',{get(){L.push('get prototype');return Array.prototype}});
T(()=>Object.getPrototypeOf(Reflect.construct(ArrayBuffer,[N('len',4),{get maxByteLength(){L.push('get max');return N('max',8)}}],nt))===Array.prototype);
T(()=>Reflect.construct(ArrayBuffer,[N('len',-1),{get maxByteLength(){L.push('get max');return N('max',8)}}],nt));
T(()=>Reflect.construct(ArrayBuffer,[N('len',9),{get maxByteLength(){L.push('get max');return N('max',8)}}],nt));
T(()=>Reflect.construct(ArrayBuffer,[N('len',4),{get maxByteLength(){L.push('get max');return N('max',-8)}}],nt));
T(()=>Reflect.construct(ArrayBuffer,[2**53-1],nt));T(()=>Reflect.construct(ArrayBuffer,[1,{maxByteLength:2**53-1}],nt));
class B extends ArrayBuffer{};var b=new B(3);print(b instanceof B,b.byteLength,b.slice(1)instanceof B,b.slice(1).byteLength);print(ArrayBuffer[Symbol.species]===ArrayBuffer,B[Symbol.species]===B)"#,
    r#"[2**33+1,2**34,2**36,2**37,2**40,2**45,2**48,2**50,2**52,2**53-8,2**53-2].forEach(v=>{L.push(Math.log2(v));T(()=>new ArrayBuffer(v))});
['transfer','resize'].forEach(k=>[2**33+1,2**34,2**37,2**40,2**48,2**52,2**53-8,Infinity,-Infinity,-1.5,-0.5].forEach(v=>{var b=new ArrayBuffer(4,k=='resize'?{maxByteLength:8}:undefined);L.push(k,v);T(()=>b[k](v));T(()=>b)}));
[2**35+1,2**36,2**37,2**48,2**53-1,Infinity,-Infinity].forEach(v=>{L.push('max',v);T(()=>new ArrayBuffer(4,{maxByteLength:v}))});
var nt=function(){}.bind();Object.defineProperty(nt,'prototype',{get(){L.push('proto');return Array.prototype}});[2**35,2**53-1,2**53,2**60,Infinity,-1,-Infinity].forEach(v=>{
L.push('long',v);T(()=>Reflect.construct(ArrayBuffer,[N('len',v)],nt));T(()=>Reflect.construct(ArrayBuffer,[N('len',v),{get maxByteLength(){L.push('get max');return N('max',8)}}],nt));
T(()=>Reflect.construct(ArrayBuffer,[N('len',4),{maxByteLength:N('max',v)}],nt));T(()=>Reflect.construct(ArrayBuffer,[N('len',v),{maxByteLength:N('max',v)}],nt));T(()=>Reflect.construct(ArrayBuffer,[N('len',v),{maxByteLength:N('max',2**61)}],nt))});
var e=2**35;[1,e-16384,e-16383,e-1,e].forEach(l=>[e-16383,e-1,e].forEach(m=>{L.push(e-l,e-m);T(()=>new ArrayBuffer(l,{maxByteLength:m}))}));T(()=>Map.prototype.get.call(Object.setPrototypeOf(new ArrayBuffer(3),null),1))"#,
    r#"[2**35,2**35+1].forEach(v=>{L.push(v);T(()=>new ArrayBuffer(v));T(()=>new ArrayBuffer(1).transfer(v));T(()=>new ArrayBuffer(1,{maxByteLength:2}).transfer(v));T(()=>new ArrayBuffer(1).transferToFixedLength(v))});
T(()=>new ArrayBuffer(2**36,{maxByteLength:2**37}));T(()=>new ArrayBuffer(2**35-1,{maxByteLength:2**37}));T(()=>new ArrayBuffer(2**35-1));T(()=>new ArrayBuffer(1,{maxByteLength:2**35-4096}));T(()=>new ArrayBuffer(1).transfer(2**35-1));
T(()=>new ArrayBuffer(2,{maxByteLength:2**34}));T(()=>new ArrayBuffer(2,{maxByteLength:2**34}).slice(0));T(()=>new ArrayBuffer(2,{maxByteLength:2**34}).transfer(5))"#,
];

/// `slice`: its two places, and constructors from `Symbol.species` that return, detach or shrink something else.
const SLICE: &[&str] = &[
    "var b=new ArrayBuffer(10);[[],[2],[2,5],[-3],[-3,-1],[5,2],[20],[0,20],[NaN,3],['1','4'],[1.9,3.9],[-Infinity,Infinity],[undefined,undefined],[0,null]].forEach(a=>{L.push(a.join());T(()=>b.slice(...a))});T(()=>b.slice(N('a',1),N('b',5)));T(()=>b.slice(Symbol()))",
    r#"function S(v,n){var b=new ArrayBuffer(8);b.constructor=v;return ()=>b.slice(...(n||[2,6]))}
[undefined,null,1,'s',{},{[Symbol.species]:undefined},{[Symbol.species]:null},{[Symbol.species]:1},{[Symbol.species]:{}},{[Symbol.species]:()=>1}].forEach((c,i)=>{L.push(i);T(S(c))});
function sp(f){return {get[Symbol.species](){L.push('species');return function(n){L.push('new '+arguments.length+' '+n);return f(n)}}}}
[n=>new ArrayBuffer(n),n=>new ArrayBuffer(n+5),n=>new ArrayBuffer(n-1),n=>({}),n=>[],n=>new ArrayBuffer(n,{maxByteLength:20}),n=>{var x=new ArrayBuffer(n);x.transfer();return x}].forEach((f,i)=>{L.push(i);T(S(sp(f)))});
var b=new ArrayBuffer(8);b.constructor=sp(n=>b);T(()=>b.slice(2,6));T(()=>b.slice(0));
b=new ArrayBuffer(8);b.constructor=sp(n=>{b.transfer();return new ArrayBuffer(n)});T(()=>b.slice(2,6));
b=new ArrayBuffer(8,{maxByteLength:8});b.constructor=sp(n=>{b.resize(3);return new ArrayBuffer(n)});T(()=>b.slice(2,6));T(()=>b);
b=new ArrayBuffer(8,{maxByteLength:8});b.constructor=sp(n=>{b.resize(1);return new ArrayBuffer(n)});T(()=>b.slice(2,6));
b=new ArrayBuffer(8);T(()=>b.slice(N('a',()=>{b.transfer();return 1}),N('b',4)));T(()=>b.slice(N('a',1),N('b',4)))
b=new ArrayBuffer(8,{maxByteLength:8});T(()=>b.slice(N('a',()=>{b.resize(2);return 1}),N('b',4)))"#,
    r#"function sp(f){return {[Symbol.species]:function(n){return f(n)}}}
function G(f,o){var b=new ArrayBuffer(8,o);b.constructor=sp(n=>f(b,n));T(()=>b.slice(2,6))}
G((b,n)=>{b.transfer();return b});G((b,n)=>{b.transfer();return new ArrayBuffer(1)});G((b,n)=>{b.transfer();return {}});G((b,n)=>{var x=new ArrayBuffer(1);x.transfer();return x});G((b,n)=>{b.resize(2);return b},{maxByteLength:8});G((b,n)=>{b.resize(2);return new ArrayBuffer(3)},{maxByteLength:8});G((b,n)=>{b.resize(0);return new ArrayBuffer(n)},{maxByteLength:8});
var b=new ArrayBuffer(8);Object.defineProperty(b,'constructor',{get(){L.push('ctor');return undefined}});T(()=>b.slice(N('a',1),N('b',3)));
b=new ArrayBuffer(8);b.constructor={get [Symbol.species](){L.push('sp');b.transfer();return undefined}};T(()=>b.slice(1,3));
b=new ArrayBuffer(8);b.transfer();b.constructor={get [Symbol.species](){L.push('sp');return undefined}};T(()=>b.slice(N('a',1)));
class B extends ArrayBuffer{constructor(n){super(n+1);L.push('B'+n)}}T(()=>new B(4).slice(1));T(()=>new B(4).slice(1)instanceof B);
class R extends ArrayBuffer{static get [Symbol.species](){return ArrayBuffer}}T(()=>new R(4).slice(1)instanceof R);
T(()=>new ArrayBuffer(8,{maxByteLength:16}).slice(2));b=new ArrayBuffer(4);ArrayBuffer.prototype.constructor=1;T(()=>b.slice(0));"#,
];

/// `resize`, `transfer` and `transferToFixedLength`, also on buffers changed meanwhile; then 400 random steps.
const CHANGE: &[&str] = &[
    r#"var b=new ArrayBuffer(4,{maxByteLength:10});[0,10,11,-1,'5',undefined,NaN,2**53,1.9,Symbol()].forEach(v=>{L.push(String(v));T(()=>b.resize(v));T(()=>b)});T(()=>b.resize());T(()=>new ArrayBuffer(4).resize(N('n',4)));T(()=>new ArrayBuffer(4).resize(N('n',-4)));
b=new ArrayBuffer(4,{maxByteLength:10});T(()=>b.resize(N('n',()=>{b.transfer();return 2})));T(()=>b.resize(N('n',2)));T(()=>b);T(()=>b.maxByteLength);T(()=>b.resizable);b=new ArrayBuffer(4);b.transfer();T(()=>b.maxByteLength);T(()=>b.resize(1));T(()=>b.byteLength)"#,
    r#"['transfer','transferToFixedLength'].forEach(k=>{[[],[undefined],[2],[9],[0],[-1],[2**53],[2**53-1],[NaN],['3'],[null]].forEach(a=>{[undefined,{maxByteLength:12}].forEach(o=>{var b=new ArrayBuffer(4,o);L.push(k,a.join());T(()=>b[k](...a));T(()=>b)})});
var b=new ArrayBuffer(4,{maxByteLength:12});T(()=>b[k](13));T(()=>b);T(()=>b[k](N('n',()=>{b.transfer();return 1})));T(()=>b[k](N('n',1)));b=new ArrayBuffer(4);b.constructor={get[Symbol.species](){L.push('species')}};T(()=>b[k]());T(()=>Object.getPrototypeOf(b)===ArrayBuffer.prototype);class B extends ArrayBuffer{};T(()=>new B(3)[k]()instanceof B)});
var b=new ArrayBuffer(8,{maxByteLength:12});T(()=>b[k='transfer'](N('n',()=>{b.resize(2);return 1})));var k"#,
    r#"var d=new ArrayBuffer(4,{maxByteLength:9});d.transfer();['resize','transfer','transferToFixedLength'].forEach(k=>[-1,2**53,Infinity,20,3,undefined].forEach(v=>{L.push(k,v);T(()=>d[k](v))}));
var e=new ArrayBuffer(4);e.transfer();['resize','transfer','transferToFixedLength','slice'].forEach(k=>[-1,2**53,3,undefined].forEach(v=>{L.push(k,v);T(()=>e[k](v))}));
[d,e].forEach(b=>print(b.byteLength,b.maxByteLength,b.resizable,b.detached))"#,
    r#"var seed=7;function R(n){seed=(seed*1103515245+12345)%2147483648;return Math.floor(seed/65536)%n}
var b=new ArrayBuffer(5,{maxByteLength:40}),all=[b];
for(var i=0;i<400;i++){var k=R(6),n=R(60)-5,m=R(60)-5,o=all[R(all.length)];L.push(i,k,n,m);
T(()=>k==0?o.slice(n,m):k==1?(o.resize(n),o):k==2?o.transfer(R(3)?n:undefined):k==3?o.transferToFixedLength(n):k==4?new ArrayBuffer(Math.abs(n)):new ArrayBuffer(Math.abs(n),{maxByteLength:Math.abs(m)+10}));
all.push(new ArrayBuffer(R(30),R(2)?{maxByteLength:R(30)+30}:undefined));if(all.length>8)all.shift()}
print(all.map(show).join())"#,
];

fn check(list: &str, programs: &[&str]) {
    as_chrome(list, programs.iter().map(|p| format!("{PRELUDE}{p}")).collect());
}

#[test]
fn the_objects_are_chromes() {
    check("BUFFER_SHAPE", SHAPE);
}

#[test]
fn the_constructor_answers_as_chromes_does() {
    check("BUFFER_MAKE", MAKE);
}

#[test]
fn slice_answers_as_chromes_does() {
    check("BUFFER_SLICE", SLICE);
}

#[test]
fn what_changes_a_buffer_answers_as_chromes_does() {
    check("BUFFER_CHANGE", CHANGE);
}
