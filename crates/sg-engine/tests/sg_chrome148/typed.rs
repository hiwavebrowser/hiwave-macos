//! The typed arrays: their elements, constructors and iterators.
use super::*;

/// Stands before each program. `T` prints what a function returns or throws and what was written down in `L`
/// meanwhile; `N` makes an object that writes its name down when it is converted.
pub(super) const PRELUDE: &str = r#"var L = [], TA = Object.getPrototypeOf(Uint8Array);
var K = [Uint8Array, Int8Array, Uint16Array, Int16Array, Uint32Array, Int32Array, Uint8ClampedArray, Float32Array, Float64Array, Float16Array];
function show(r) { return r === null || typeof r !== 'object' ? (Object.is(r, -0) ? '-0' : String(r)) : r instanceof ArrayBuffer ? 'AB(' + r.byteLength + ')' : r instanceof TA ? r[Symbol.toStringTag] + '[' + Array.prototype.join.call(r) + ']@' + r.byteOffset + '/' + r.byteLength : Array.isArray(r) ? '[' + r.map(show).join() + ']' : Object.prototype.toString.call(r); }
function T(f) { var r; try { r = show(f()); } catch (e) { r = e && e.name ? e.name + ': ' + e.message : 'threw ' + e; } print(r, '|', L.join(' ')); L = []; }
function N(n, v) { return {valueOf() { L.push(n); return typeof v === 'function' ? v() : v; }}; }
"#;

/// The constructors, prototypes, getters and what they say of anything else.
const SHAPE: &[&str] = &[
    r#"var built=['length','name','prototype','constructor','of','from','buffer','byteLength','byteOffset','entries','keys','values','at','BYTES_PER_ELEMENT','toString','0','1',Symbol.species,Symbol.toStringTag,Symbol.iterator];function d(w,o){Reflect.ownKeys(o).forEach(k=>{if(!built.includes(k))return print(w,String(k));var p=Object.getOwnPropertyDescriptor(o,k),f=x=>typeof x=='function'?x.name+'/'+x.length+('prototype'in x?' new':''):typeof x=='object'?'obj':String(x);print(w,String(k),(p.writable?'w':'')+(p.enumerable?'e':'')+(p.configurable?'c':''),'value'in p?f(p.value):'get '+f(p.get)+' set '+f(p.set))})}
d('TA',TA);d('TAP',TA.prototype);d('U8',Uint8Array);d('U8P',Uint8Array.prototype);d('F16',Float16Array);d('F16P',Float16Array.prototype);d('i',new Uint8Array(2));
print(TA.prototype[Symbol.iterator]===TA.prototype.values,TA.prototype.toString===Array.prototype.toString,Object.getPrototypeOf(TA)===Function.prototype,Object.getPrototypeOf(TA.prototype)===Object.prototype,K.map(k=>k.name+k.length+k.BYTES_PER_ELEMENT+Object.getPrototypeOf(k.prototype)[Symbol.toStringTag]).join());print(String(TA),TA.name)"#,
    r#"['buffer','byteLength','byteOffset','length',Symbol.toStringTag].forEach(k=>{var g=Object.getOwnPropertyDescriptor(TA.prototype,k).get;[TA.prototype,{},1,undefined,null,'s',[],new ArrayBuffer(1)].forEach(v=>{L.push(String(k));T(()=>g.call(v))})});
['entries','keys','values','at'].forEach(k=>[TA.prototype,{},1,undefined,'s'].forEach(v=>{L.push(k);T(()=>TA.prototype[k].call(v,1))}));var u=new Uint8Array(4);u.buffer.transfer();['entries','keys','values','at'].forEach(k=>{L.push(k);T(()=>u[k](1))});T(()=>[u.length,u.byteLength,u.byteOffset,u[0],u.buffer.detached]);T(()=>{u[0]=5;return u[0]});T(()=>Reflect.ownKeys(u).length);T(()=>0 in u);
var b=new ArrayBuffer(8,{maxByteLength:8}),w=new Uint16Array(b,4,2);b.resize(6);['entries','keys','values','at'].forEach(k=>{L.push(k);T(()=>w[k](1))});T(()=>[w.length,w.byteLength,w.byteOffset,w[0],1 in w]);T(()=>{w[0]=5});b.resize(8);T(()=>w)"#,
    r#"var u=new Uint8Array([5,6,7]);[0,1,-1,-3,-4,3,1.9,-0.5,NaN,undefined,'1',Infinity,-Infinity].forEach(v=>{L.push(v);T(()=>u.at(v))});T(()=>u.at());T(()=>u.at(Symbol()));T(()=>new Float32Array([1.5]).at(0));
var b=new ArrayBuffer(4,{maxByteLength:8}),w=new Uint8Array(b);w[0]=1;w[3]=4;T(()=>w.at(N('n',()=>{b.resize(2);return 3})));T(()=>w.at(N('n',()=>{b.resize(8);w[7]=9;return -1})));T(()=>w.at(N('n',()=>{b.resize(1);return -8})));T(()=>w.at(N('n',()=>{b.transfer();return 0})));T(()=>w.at(0));
T(()=>ArrayBuffer.isView(u));T(()=>ArrayBuffer.isView(TA.prototype));T(()=>u.toString===Array.prototype.toString);
K.forEach(k=>{T(()=>new k(2));T(()=>Object.prototype.toString.call(new k(1)));T(()=>Map.prototype.get.call(new k(1)));T(()=>Map.prototype.get.call(Object.setPrototypeOf(new k(1),null)));T(()=>Object.getPrototypeOf(k)===TA&&Object.getPrototypeOf(k.prototype)===TA.prototype&&k.prototype.constructor===k)})"#,
    r#"var rb=()=>new ArrayBuffer(8,{maxByteLength:16}),W={fixed:()=>new Int32Array(2),track:()=>new Int32Array(rb()),part:()=>new Int32Array(rb(),0,1),shrunk:()=>{var b=rb(),a=new Int32Array(b,4);b.resize(0);return a},det:()=>{var b=rb(),a=new Int32Array(b);b.transfer();return a},detf:()=>{var a=new Int32Array(1);a.buffer.transfer();return a}},g=a=>Map.prototype.get.call(a);
for(let w in W){print(w);T(()=>g(W[w]()));T(()=>Object.prototype.toString.call(W[w]()));T(()=>g(Object.setPrototypeOf(W[w](),null)));T(()=>{var a=W[w]();a.constructor=function Q(){};return g(a)});T(()=>{var a=W[w]();a[Symbol.toStringTag]='own';return g(a)});T(()=>{var a=W[w]();a.toString=Object.prototype.toString;return g(a)});T(()=>Object.defineProperty(W[w](),0,{get(){}}));T(()=>{'use strict';Object.freeze(W[w]())});T(()=>{'use strict';Object.seal(W[w]())})}
T(()=>g(rb()));class F extends Int32Array{};T(()=>g(new F(rb())));T(()=>g(new F(2)))"#,
];

/// The constructors: from a length, a buffer, another array, an iterable and an array-like, what they refuse and in which order.
const MAKE: &[&str] = &[
    r#"T(()=>TA());T(()=>new TA());T(()=>Uint8Array());T(()=>Uint8Array(1));K.forEach(k=>T(()=>new k()));
[undefined,null,true,'3','x',1.9,-0.5,-1,NaN,Infinity,2**53,2**33,2**35,2**36,Symbol('s'),'0x10'].forEach(v=>{L.push(typeof v,String(v));T(()=>new Uint8Array(v))});[2**32,2**33-1,2**34,2**50].forEach(v=>T(()=>new Float64Array(v)))"#,
    r#"var b=new ArrayBuffer(16);[[],[0],[4],[3],[8,1],[8,2],[8,3],[16],[17],[20],[-4],['4','1'],[undefined,2],[4,undefined],[null,null],[1.9,1],[4,-1],[4,2**53],[2**53],[4,2**40],[12,1.9],[0,NaN],[Symbol()]].forEach(a=>{L.push(a.map(String).join());T(()=>new Uint32Array(b,...a));});
T(()=>new Uint32Array(new ArrayBuffer(7)));T(()=>new Uint32Array(new ArrayBuffer(7),4));T(()=>new Uint8Array(b,N('off',1),N('len',2)));b.transfer();T(()=>new Uint8Array(b));T(()=>new Uint8Array(b,N('off',1),N('len',2)));T(()=>new Uint8Array(b,-1));T(()=>new Uint32Array(b,1));
b=new ArrayBuffer(8);T(()=>new Uint8Array(b,N('off',()=>{b.transfer();return 0})));b=new ArrayBuffer(8,{maxByteLength:16});var u=new Uint8Array(b),w=new Uint8Array(b,4),x=new Uint8Array(b,2,4),y=new Uint32Array(b);T(()=>[u,w,x,y]);b.resize(13);T(()=>[u,w,x,y]);b.resize(5);T(()=>[u.length,w.length,x.length,y.length,x.byteLength,x.byteOffset,w.byteOffset]);b.resize(3);T(()=>[u.length,w.length,x.length,y.length,x.byteLength,x.byteOffset,w.byteOffset,w.byteLength]);b.resize(12);T(()=>[u,w,x,y])"#,
    r#"T(()=>new Uint8Array([1,2.7,-1,256,'5',NaN,Infinity,undefined,null,true,{},[9]]));T(()=>new Uint8Array({length:3,0:1,2:'7'}));T(()=>new Uint8Array({length:-1}));T(()=>new Uint8Array({length:2**33}));T(()=>new Uint8Array({length:2**53}));T(()=>new Uint8Array({length:Infinity}));T(()=>new Uint8Array({}));T(()=>new Uint8Array(function(a,b){}));T(()=>new Uint8Array(new Set([3,4])));T(()=>new Uint8Array([1,,3]));T(()=>new Uint8Array([Symbol()]));T(()=>new Uint8Array('12'));T(()=>new Uint8Array(new String('12')));
T(()=>new Uint8Array({get length(){L.push('len');return 2},get 0(){L.push('0');return N('v0',5)},get 1(){L.push('1');return N('v1',6)}}));
T(()=>new Uint8Array({get [Symbol.iterator](){L.push('iter');return undefined},get length(){L.push('len');return 1},0:4}));T(()=>new Uint8Array({[Symbol.iterator]:5}));T(()=>new Uint8Array({[Symbol.iterator](){return 5}}));
T(()=>new Uint8Array({[Symbol.iterator](){L.push('it');var i=0;return {next(){L.push('n');return {value:N('v'+i,i++),done:i>2}},return(){L.push('ret');return {}}}}}));
T(()=>new Uint8Array({[Symbol.iterator](){return {next(){return {value:1,done:false}},return(){L.push('ret');return {}},n:0}}}.x||[1]));
T(()=>new Int8Array(new Uint8Array([1,200,255])));T(()=>new Uint8ClampedArray(new Float64Array([-5,300,1.5,2.5,0.5,NaN,254.5,255.5])));T(()=>new Float32Array(new Float64Array([0.1,1e40,-1e-50,NaN])));T(()=>{var u=new Uint8Array(3);u.buffer.transfer();return new Int8Array(u)});T(()=>{var u=new Uint8Array(3);u.buffer.transfer();return new Uint8Array(u)});
var nt=function(){}.bind();Object.defineProperty(nt,'prototype',{get(){L.push('proto');return Array.prototype}});
[[2],[-1],[new ArrayBuffer(8),1],[[N('v',1)]],[new Uint8Array(1)],[{}]].forEach(a=>T(()=>Object.getPrototypeOf(Reflect.construct(Uint32Array,a,nt))===Array.prototype))"#,
    r#"var nt=function(){}.bind();Object.defineProperty(nt,'prototype',{get(){L.push('proto');return Array.prototype}});var det=new ArrayBuffer(8);det.transfer();var du=new Uint8Array(4);du.buffer.transfer();
[[],[2],[-1],[N('v',1)],[2**40],[2**33],[new ArrayBuffer(8),1],[new ArrayBuffer(8),N('o',4),N('l',1)],[new ArrayBuffer(8),0,-1],[new ArrayBuffer(8),0,9],[det],[[N('v',1)]],[new Uint8Array(1)],[du],[{}],[{[Symbol.iterator]:5}],[{length:-1}],[{get length(){L.push('len');return 2**40}}],[Symbol()]].forEach((a,i)=>{L.push(i);T(()=>{var r=Reflect.construct(Uint32Array,a,nt);return Object.getPrototypeOf(r)===Array.prototype})});
var bad=function(){}.bind();Object.defineProperty(bad,'prototype',{value:5});T(()=>Object.getPrototypeOf(Reflect.construct(Uint8Array,[1],bad))===Uint8Array.prototype);
['-1','-5.5',-5.5,-1.5,'-Infinity','1e20',1e21,-1e-7,2**53+2,{valueOf(){return -3}},'  -2 '].forEach(v=>{T(()=>new Uint8Array(v));T(()=>new Uint8Array(new ArrayBuffer(8),v));T(()=>new Uint8Array(new ArrayBuffer(8),0,v))});
T(()=>new Float64Array(2**32-1));T(()=>new Uint16Array(2**34));T(()=>new Uint16Array({length:2**34}));T(()=>new Uint16Array({length:2**32}));T(()=>new Uint32Array(new ArrayBuffer(8),4,2));T(()=>new Uint32Array(new ArrayBuffer(8),4,1.9));T(()=>new Uint8Array(new ArrayBuffer(8),9,0));T(()=>new Uint8Array(new ArrayBuffer(8),8,0));T(()=>new Uint8Array(new ArrayBuffer(8),9));T(()=>new Uint32Array(new ArrayBuffer(9),4));T(()=>new Uint32Array(new ArrayBuffer(9),4,1));T(()=>new Uint32Array(new ArrayBuffer(6,{maxByteLength:8}),4));T(()=>new Uint32Array(new ArrayBuffer(6,{maxByteLength:8}),8));T(()=>new Uint32Array(new ArrayBuffer(6,{maxByteLength:8}),3))"#,
    r#"var nt=function(){}.bind();Object.defineProperty(nt,'prototype',{get(){L.push('proto');return Array.prototype}});var e=2**35;
[-1,-0.5,2**32,e-1,e,2**40,2**53-1,2**53,2**60,Infinity,-Infinity].forEach(v=>{L.push('=',v);T(()=>{Reflect.construct(Uint8Array,[N('len',v)],nt)});T(()=>{Reflect.construct(Float64Array,[N('len',v)],nt)});
T(()=>{Reflect.construct(Uint32Array,[new ArrayBuffer(8),N('off',v),N('len',1)],nt)});T(()=>{Reflect.construct(Uint32Array,[new ArrayBuffer(8),N('off',v)],nt)});T(()=>{Reflect.construct(Uint32Array,[new ArrayBuffer(8),N('off',4),N('len',v)],nt)});T(()=>{Reflect.construct(Uint32Array,[new ArrayBuffer(8),N('off',v),N('len',v)],nt)});
T(()=>{Reflect.construct(Uint32Array,[{get length(){L.push('get length');return N('length',v)},get 0(){L.push('0')}}],nt)})});
T(()=>new Uint8Array('1e12'));T(()=>new Uint8Array(new ArrayBuffer(8),0,'1e12'));T(()=>new Uint8Array(new ArrayBuffer(8),'1e12'));T(()=>new Uint8Array(1e12+0.5));T(()=>new Uint8Array(new ArrayBuffer(8),0,9.5));T(()=>new Uint8Array(new ArrayBuffer(8),9.5));T(()=>new Uint8Array({length:'1e12'}));T(()=>new Uint8Array(new ArrayBuffer(8),0,{valueOf(){return 9}}));T(()=>new Uint8Array(true,1));T(()=>new Uint8Array([2**40].concat()));
T(()=>new Uint32Array(new ArrayBuffer(9),12));T(()=>new Uint32Array(new ArrayBuffer(8),12,1));T(()=>new Uint32Array(new ArrayBuffer(8),12,0));T(()=>new Uint32Array(new ArrayBuffer(8,{maxByteLength:8}),12,0));T(()=>new Uint32Array(new ArrayBuffer(8,{maxByteLength:8}),12));T(()=>new Uint32Array(new ArrayBuffer(8,{maxByteLength:8}),4,2));[-1,-0.5,2**32,e-1,e,2**40,2**53-1,2**53,2**60,Infinity,-Infinity,'1e12','-3'].forEach(v=>{L.push('=',v);T(()=>{Reflect.construct(Uint8Array,[v],nt)});T(()=>{Reflect.construct(Float64Array,[v],nt)});T(()=>{Reflect.construct(Uint32Array,[new ArrayBuffer(8),v,v],nt)});T(()=>{Reflect.construct(Uint32Array,[new ArrayBuffer(8),4,v],nt)})})"#,
    r#"var nt=function(){}.bind();Object.defineProperty(nt,'prototype',{get(){L.push('proto');return Array.prototype}});
T(()=>{Reflect.construct(Uint8Array,[{get [Symbol.iterator](){L.push('get it');return function(){L.push('it');var i=0;return {get next(){L.push('get next');return function(){L.push('n');return {get value(){L.push('v');return N('c'+i,i++)},get done(){L.push('d');return i>2}}}}}}}}],nt)});
T(()=>{Reflect.construct(Uint8Array,[{get [Symbol.iterator](){L.push('get it')},get length(){L.push('len');return 1},get 0(){L.push('0');return N('c',1)}}],nt)});
T(()=>{Reflect.construct(Uint8Array,[[N('a',1),N('b',2)]],nt)});T(()=>{Reflect.construct(Uint8Array,[new Set([N('a',1),N('b',2)])],nt)});
class S extends Array{[Symbol.iterator](){L.push('gen');return [7,8].values()}}T(()=>new Uint8Array(S.of(1,2,3)));var a=[1,2,3];a[Symbol.iterator]=function(){L.push('own');return [9].values()};T(()=>new Uint8Array(a));T(()=>Uint8Array.from(a));T(()=>Uint8Array.from(S.of(1)));
var s=[N('a',()=>{s.length=1;return 1}),N('b',2),3];T(()=>new Uint8Array(s));s=[N('a',()=>{s[1]=9;return 1}),N('b',2),3];T(()=>new Uint8Array(s));s={length:3,0:N('a',()=>{s[1]=9;return 1}),1:N('b',2),2:3};T(()=>new Uint8Array(s));
var u=new Uint8Array([1,2,3]);u[Symbol.iterator]=function(){L.push('own');return [9].values()};T(()=>new Uint8Array(u));T(()=>new Int16Array(u));T(()=>Uint8Array.from(u));var w=new Float32Array([1.5,-1,300,NaN]);K.forEach(k=>T(()=>new k(w)));T(()=>new Uint8Array(new Uint8ClampedArray([300,4])));var r=new ArrayBuffer(8,{maxByteLength:16}),q=new Uint16Array(r,2);T(()=>new Uint8Array(q));T(()=>new Uint16Array(q).buffer.resizable);r.resize(1);T(()=>new Uint8Array(q))"#,
];

/// `of` and `from`, also on constructors that are no typed array's.
const FROM: &[&str] = &[
    r#"T(()=>Uint8Array.of(1,2.5,'300'));T(()=>Uint8Array.of());T(()=>Uint8Array.of.call(undefined,1));T(()=>Uint8Array.of.call(Array,1,2));T(()=>TA.of(1));T(()=>Uint8Array.of.call({}));T(()=>Uint8Array.of.call(function(n){L.push('n'+n);return new Uint8Array(n+1)},4,5));T(()=>Uint8Array.of.call(function(n){return new Uint8Array(1)},4,5));T(()=>Uint8Array.of.call(function(n){var u=new Uint8Array(n);u.buffer.transfer();return u},4,5));T(()=>Uint8Array.of(N('a',1),N('b',2)));
T(()=>{var t;return Uint8Array.of.call(function(n){return t=new Uint8Array(n)},N('a',()=>{t.buffer.transfer();return 1}),N('b',2))});
T(()=>Uint8Array.from([1,2,3]));T(()=>Uint8Array.from([1,2,3],function(v,i){L.push(v,i,arguments.length,this===globalThis);return v*2}));T(()=>Uint8Array.from([1],function(){'use strict';L.push(String(this));return 7},'me'));T(()=>Uint8Array.from('123'));T(()=>Uint8Array.from({length:2,0:5,1:6}));T(()=>Uint8Array.from(null));T(()=>Uint8Array.from());T(()=>Uint8Array.from(5));T(()=>Uint8Array.from([1],5));T(()=>Uint8Array.from([1],null));T(()=>Uint8Array.from([1],{}));T(()=>Uint8Array.from([1],undefined));
T(()=>Uint8Array.from.call(undefined,[1]));T(()=>Uint8Array.from.call(Array,[1]));T(()=>TA.from([1]));T(()=>Uint8Array.from.call({},[1]));T(()=>Uint8Array.from({[Symbol.iterator]:5}));T(()=>Uint8Array.from({[Symbol.iterator](){L.push('it');var i=0;return {next(){L.push('n');return {value:N('v'+i,i++),done:i>2}}}}},x=>{L.push('m');return x}));
T(()=>Uint8Array.from({get [Symbol.iterator](){L.push('iter')},get length(){L.push('len');return 2},get 0(){L.push('0');return N('v0',5)},get 1(){L.push('1');return N('v1',6)}},x=>{L.push('m');return x}));T(()=>Uint8Array.from.call(function(n){L.push('n'+n);return new Uint8Array(1)},[4,5]));T(()=>Uint8Array.from(new Uint8Array([1,2]),x=>x+1));T(()=>Uint8Array.from(new Map([[1,2]])));T(()=>Uint8Array.from({length:-1}));T(()=>Uint8Array.from({length:Infinity}));T(()=>{var u;return Uint8Array.from.call(function(n){return u=new Uint8Array(n)},[1,2,3],(v,i)=>{if(i==1)u.buffer.transfer();return v})})"#,
    r#"var g=(o,...a)=>()=>TA.from.call(o,...a);T(g(1,null,5));T(g(Uint8Array,null,5));T(g({},[1],5));T(g(Uint8Array,[1],Symbol()));T(g(Uint8Array,[1],'x'));T(()=>Uint8Array.from('a'.repeat(3)));T(g(Uint8Array,{[Symbol.iterator](){return 1}}));T(g(Uint8Array,{[Symbol.iterator](){return {}}}));T(g(Uint8Array,{[Symbol.iterator](){return {next(){return 1}}}}));T(g(Uint8Array,{[Symbol.iterator](){var i=0;return {next(){return {value:i++,done:i>3}},return(){L.push('ret');return {}}}}},x=>{throw new Error('m')}));
T(g(function(n){L.push('new'+n);return new Uint8Array(n)},{get length(){L.push('len');return 2},0:1,1:2}));T(g(function(n){L.push('new'+n);return new Uint8Array(n+2)},[1,2]));T(g(function(n){return {}},[1,2]));T(g(function(n){return new ArrayBuffer(9)},[1,2]));T(()=>TA.of.call(function(){return {}},1));T(()=>TA.of.call(1));T(()=>TA.of.call(null));T(()=>TA.of.call('s'));T(()=>TA.of.call(Symbol()));
T(()=>Uint8Array.from({length:3}));T(()=>Uint8Array.from({length:2**33}));T(()=>Uint8Array.from([,1]));T(()=>Uint8Array.from(new Uint8Array([1,2])));T(()=>Float32Array.from([0.1]));T(()=>{var d=new Uint8Array(2);d.buffer.transfer();return Uint8Array.from(d)});T(()=>Uint8Array.from(true));T(()=>Uint8Array.from(new String('45')));T(()=>Uint8Array.from.call(function(n){var u=new Uint8Array(n);u.buffer.transfer();return u},[4]));T(()=>Uint8Array.from.length)"#,
];

/// What each kind makes of a number, and of any bits.
const VALUES: &[&str] = &[
    r#"var v=[0,-0,0.5,-0.5,1.5,2.5,127,128,-128,-129,255,256,-1,65535,65536,2147483647,2147483648,4294967295,4294967296,4294967297,-2147483649,9007199254740993,1e20,-1e20,1e300,NaN,Infinity,-Infinity,0.1,65504,65519,65520,-65520,5e-8,2.98e-8,2.99e-8,6.1e-5,1.00048828125,1.0004882812500002,1.00146484375,3.4028235e38,3.4028236e38,1.401298464324817e-45,7e-46,5e-324];
K.forEach(k=>{var a=new k(1);print(k.name,v.map(x=>{a[0]=x;return show(a[0])}).join())})"#,
    r#"var v=[1.5,-2.5,NaN,1e10,-1e10,65504.1,2**-24,2**-25,3*2**-25,2**-14-2**-25,1-2**-12,0.1,1/3,-0,2**31,2**32-0.5];K.forEach(k=>{var a=new k(v),b=new Uint8Array(a.buffer);print(k.name,show(a),show(b))});
var u=new Uint8Array(8),f=new Float64Array(u.buffer),g=new Float32Array(u.buffer),h=new Float16Array(u.buffer);for(var i=0;i<256;i++){for(var j=0;j<8;j++)u[j]=(i*37+j*91+(j>5?i:0))%256;print(f[0],g[0],g[1],h[0],h[1],h[2],h[3])}
for(j=0;j<8;j++)u[j]=255;print(f[0],g[0],h[0],f[0]===f[0]);u[7]=127;print(typeof f[0],String(f[0]));f[0]=NaN;print(show(u));g[0]=NaN;h[3]=NaN;print(show(u));[true,false,null,undefined,'12','x',''].forEach(x=>K.forEach(k=>{var a=new k([7]);a[0]=x;print(k.name,x,show(a))}))"#,
];

/// Which names stand for elements, and what every operation on properties does with them.
const KEYS: &[&str] = &[
    r#"'use strict';var u=new Uint8Array([1,2,3]);TA.prototype[7]='proto';TA.prototype['-0']='proto';TA.prototype['1.5']='proto';TA.prototype.foo='foo';
['0','2','3','7','-0','-1','1.5','NaN','Infinity','1e3','1e21','1E3','00','01','+1','0.0','foo','9007199254740993','4294967295','4294967296','-Infinity','1e-7','0.0000001'].forEach(k=>{L.push(k);T(()=>[u[k],k in u,Reflect.has(u,k),delete Object.create(u)[k]].map(String).join());
T(()=>{try{return delete u[k]}catch(e){return e.message}});T(()=>{u[k]=9;return Object.keys(u).join()});T(()=>Reflect.set(u,k,5));T(()=>Reflect.defineProperty(u,k,{value:6}));T(()=>Reflect.defineProperty(u,k,{value:6,configurable:true,enumerable:true,writable:true}));T(()=>JSON.stringify(Object.getOwnPropertyDescriptor(u,k)))});
T(()=>u);T(()=>Reflect.ownKeys(u).join())"#,
    r#"'use strict';var u=new Uint8Array([1,2,3]),o=Object.create(u);T(()=>o[0]);T(()=>o[5]);T(()=>5 in o);T(()=>{o[0]=9;return [Object.keys(o).length,u[0],o[0]]});T(()=>{o[5]=9;return [Object.keys(o).length,u[5],o[5]]});T(()=>Reflect.set(u,0,7,{}));T(()=>{var r={};return [Reflect.set(u,0,7,r),r[0],u[0]]});T(()=>{var r={};return [Reflect.set(u,9,7,r),r[9]]});T(()=>{var r=new Uint8Array(1);return [Reflect.set(u,0,N('v',7),r),r[0]]});T(()=>{var r=new Uint8Array(1);return [Reflect.set(u,1,7,r),r[1]]});T(()=>{var r=new Uint8Array(1);return [Reflect.set([],0,8,r),r[0]]});T(()=>{var r=new Uint8Array(1);return [Reflect.set({},3,8,r),r[3]]});T(()=>Reflect.get(u,0,{}));T(()=>{u[0]=Symbol()});T(()=>{u[9]=Symbol()});T(()=>{u[9]=N('v',1)});T(()=>{u['-0']=N('v',1)});T(()=>{u['1.5']=Symbol()});
T(()=>Object.freeze(new Uint8Array(1)));T(()=>Object.freeze(new Uint8Array(0)));T(()=>Object.seal(new Uint8Array(1)));T(()=>Object.isFrozen(new Uint8Array(1)));T(()=>Object.isSealed(Object.preventExtensions(new Uint8Array(1))));T(()=>Object.isFrozen(Object.preventExtensions(new Uint8Array(0))));T(()=>Object.preventExtensions(new Uint8Array(1)));var bb=new ArrayBuffer(2,{maxByteLength:4});T(()=>Object.freeze(new Uint8Array(bb)));T(()=>Object.seal(new Uint8Array(bb)));T(()=>Object.preventExtensions(new Uint8Array(bb)));T(()=>Reflect.preventExtensions(new Uint8Array(bb)));T(()=>Object.preventExtensions(new Uint8Array(bb,0,1)));T(()=>Reflect.preventExtensions(new Uint8Array(new ArrayBuffer(2,{maxByteLength:4}),0,1)));
T(()=>Object.defineProperty(u,0,{get(){}}));T(()=>Object.defineProperty(u,0,{enumerable:false}));T(()=>Object.defineProperty(u,0,{configurable:false}));T(()=>Object.defineProperty(u,0,{writable:false}));T(()=>Object.defineProperty(u,9,{value:1}));T(()=>Object.defineProperty(u,'-0',{value:1}));T(()=>Object.defineProperty(u,'1.5',{value:1}));T(()=>Object.defineProperty(u,0,{}));T(()=>Object.defineProperty(u,0,{value:N('v',300)}));T(()=>u);T(()=>delete u[0]);T(()=>delete u[9]);T(()=>delete u['-0']);T(()=>JSON.stringify(u));T(()=>Object.entries(u).join(';'));T(()=>Object.assign({},u)[1]);T(()=>Object.getOwnPropertyNames(u));T(()=>Array.isArray(u));T(()=>[].concat(u).length);T(()=>[].slice.call(u,1));T(()=>[].push.call(u,1));T(()=>[].fill.call(u,4));T(()=>[].reverse.call(new Uint8Array([1,2,3])));T(()=>Array.from(u));T(()=>Math.max(...u));T(()=>Math.max.apply(null,u));T(()=>Object.prototype.toString.call(u));T(()=>u.hasOwnProperty(0)+','+u.hasOwnProperty(7)+u.propertyIsEnumerable(1))"#,
    r#"var f=(n,o)=>{T(()=>Object[n](o));T(()=>[Object.isExtensible(o),Object.isSealed(o),Object.isFrozen(o)])};
['freeze','seal','preventExtensions'].forEach(n=>{L.push(n);f(n,new Uint8Array(2));f(n,new Uint8Array(0));f(n,new Uint8Array(new ArrayBuffer(2,{maxByteLength:4})));f(n,new Uint8Array(new ArrayBuffer(0,{maxByteLength:4})));f(n,new Uint8Array(new ArrayBuffer(4,{maxByteLength:4}),0,0));var d=new Uint8Array(2);d.buffer.transfer();f(n,d);var r=new ArrayBuffer(4,{maxByteLength:4}),o=new Uint8Array(r,2,2);r.resize(1);f(n,o);var x=new Uint8Array(2);x.foo=1;f(n,x);T(()=>JSON.stringify(Object.getOwnPropertyDescriptor(x,'foo')));var y=new Uint8Array(0);y.foo=1;f(n,y);T(()=>JSON.stringify(Object.getOwnPropertyDescriptor(y,'foo')))});
T(()=>Object.isFrozen(Object.preventExtensions(new Uint8Array(1))));T(()=>{var x=Object.preventExtensions(new Uint8Array(1));x.foo=1;return x.foo});T(()=>{'use strict';var x=Object.preventExtensions(new Uint8Array(1));x[0]=7;return x[0]});T(()=>{var x=Object.preventExtensions(new Uint8Array(0));return Reflect.defineProperty(x,'a',{value:1})})"#,
];

/// Iterators, `for-in`, patterns, subclasses, and arrays that share a buffer.
const ITERATE: &[&str] = &[
    r#"var u=new Uint8Array([5,6,7]);T(()=>[...u]);T(()=>[...u.keys()]);T(()=>[...u.entries()]);var i=u.values();T(()=>Object.prototype.toString.call(i)+(Object.getPrototypeOf(i)===Object.getPrototypeOf([].values())));T(()=>i.next().value);u.buffer.transfer();T(()=>i.next().value);T(()=>i.next().value);
var b=new ArrayBuffer(4,{maxByteLength:8}),w=new Uint8Array(b);i=w.values();T(()=>i.next().value);b.resize(6);T(()=>[...i].length);b.resize(8);T(()=>i.next().done);i=w.entries();b.resize(0);T(()=>i.next().done);b.resize(4);T(()=>i.next().done);var x=new Uint8Array(b,2,2);i=x.values();T(()=>i.next().done);b.resize(3);T(()=>i.next().done);b.resize(4);T(()=>i.next().done);
T(()=>[].values.call(new Uint8Array([8,9])).next().value);x=new Uint8Array(new ArrayBuffer(4));i=[].values.call(x);x.buffer.transfer();T(()=>i.next().done);T(()=>[...[].keys.call(new Uint8Array(3))]);T(()=>{var r=[];for(var v of new Uint8Array([1,2]))r.push(v);return r});T(()=>{var r=[];for(var k in new Uint8Array(3))r.push(k,typeof k);return r})"#,
    r#"var i=v=>()=>Object.getOwnPropertyDescriptor(TA.prototype,'length').get.call(v);var q=Object.setPrototypeOf(new Uint8Array(1),null);T(()=>ArrayBuffer.prototype.slice.call(q));T(()=>ArrayBuffer.prototype.slice.call(new Uint8Array(1)));T(()=>ArrayBuffer.prototype.slice.call(new Float16Array(1)));T(()=>Map.prototype.get.call(new Uint8Array(1)));T(()=>Object.prototype.toString.call(q));T(()=>i(q)());T(()=>q[0]);T(()=>TA.prototype.values.call(q).next().value);
T(()=>{var u=new Uint8Array(2),k=u.keys();u.buffer.transfer();return k.next()});T(()=>{var u=new Uint8Array(2),k=u.entries();u.buffer.transfer();return k.next()});T(()=>{var b=new ArrayBuffer(4,{maxByteLength:4}),u=new Uint8Array(b,2,2),k=u.keys();b.resize(3);return k.next()});T(()=>{var u=new Uint8Array(0),k=u.values();k.next();u.buffer.transfer();return k.next().done});T(()=>{var u=new Uint8Array(2),k=Object.assign(u.values());Object.defineProperty(u,'length',{value:1});return [...k].length});T(()=>{var u=new Uint8Array(2);Object.setPrototypeOf(u,Array.prototype);return [...[].values.call(u)].length});
T(()=>Uint8Array.prototype[0]);T(()=>Uint8Array.prototype.length);T(()=>TA.prototype.buffer);
var b=new ArrayBuffer(4),u=new Uint8Array(b);T(()=>u.buffer===b);b.foo=1;T(()=>u.buffer.foo);T(()=>{var c=new Uint8Array(b.transfer());return [u.length,u.buffer===b,u.buffer.detached,c.length]});T(()=>{class M extends ArrayBuffer{}var m=new M(4);return new Uint8Array(m).buffer===m});T(()=>{var u=new Uint8Array(4),w=new Uint8Array(u);return u.buffer===w.buffer});T(()=>{var u=new Uint8Array(4);u.buffer.transfer();return u.buffer.byteLength});
T(()=>{var a=[1,2,3],u=new Uint8Array(3);a.forEach((x,i)=>u[i]=x);u.length=9;return Object.keys(u).concat(u.length)});T(()=>{'use strict';return delete new Uint8Array(1)[1]});T(()=>{var o={__proto__:new Uint8Array([7,8])};var r=[];for(var k in o)r.push(k);return r});T(()=>{var [a,b,c]=new Uint8Array([7,8]);return [a,b,c]});T(()=>{var {0:a,length:n,...r}=new Uint8Array([7,8]);return [a,n,JSON.stringify(r)]});T(()=>Math.max(...new Float32Array([1.5,2])));T(()=>({...new Uint8Array([7,8])})[1]);T(()=>[0,...new Uint8Array([7,8])])"#,
    r#"class B extends Uint8Array{constructor(...a){super(...a);L.push('B'+a.length)}}T(()=>new B(2));T(()=>new B([1,2]).length);T(()=>B.of(1,2)instanceof B);T(()=>B.from([1])instanceof B);T(()=>B.BYTES_PER_ELEMENT);T(()=>new B(1)[0]);T(()=>{var b=new B(1);b.x=1;return Object.keys(b)});T(()=>new B(1)[Symbol.toStringTag]);
class D extends TA{}T(()=>new D());T(()=>new D(1));T(()=>Reflect.construct(TA,[],Uint8Array));T(()=>{var u=new Uint8Array(2);return u.buffer===u.buffer});T(()=>new Uint8Array(3).buffer);T(()=>Object.getPrototypeOf(new Uint8Array(new (class X extends ArrayBuffer{})(4)).buffer)===ArrayBuffer.prototype);T(()=>ArrayBuffer.isView(new Uint8Array(1)));T(()=>{var u=new Uint8Array([1,2,3,4]);var v=new Uint32Array(u.buffer);u[0]=255;return v});T(()=>{var u=new Uint8Array([1,2,3,4]);return new Uint8Array(u.buffer.slice(1,3))});T(()=>{var u=new Uint8Array([1,2,3,4]);return new Uint8Array(u.buffer.transfer(6))});T(()=>new Uint8Array(new Float64Array([1.5,-0]).buffer));T(()=>new Uint8Array(new Float16Array([1.5,NaN]).buffer));T(()=>new Uint8Array(new Float32Array([NaN,-Infinity]).buffer));T(()=>new Uint8Array(new Float64Array([NaN]).buffer));T(()=>{var f=new Float64Array(new Uint8Array([1,2,3,4,5,6,0xf7,0xff]).buffer);return [f[0],f[0]===f[0]]});
T(()=>{var u=new Uint8Array(3);u.foo=1;u[5]=1;return Reflect.ownKeys(u)});T(()=>{var u=new Uint8Array(2),r=0;u[0]=250;u[0]+=10;u[1]--;u[1]>>=1;return u});T(()=>{var u=new Int32Array(1);u[0]=2147483647;u[0]++;return u});T(()=>{var u=new Uint8Array(1);return [u[0]=300,u[0]]});T(()=>{var u=new Uint8Array(1);return [u[0]++,++u[0],u[5]++]})"#,
];

/// Typed arrays given to `JSON` and to the methods of arrays, and as the prototype of an array with holes.
const MIXED: &[&str] = &[
    r#"var u=new Uint8Array([7,8]);function up(o,p){return Object.setPrototypeOf(o,p)}
T(()=>JSON.stringify([u,{a:u},[]]));T(()=>JSON.stringify(up([,1],u)));T(()=>JSON.stringify(up([,1,,],up([],u))));T(()=>JSON.stringify({a:up([,1],new Uint8Array(0))}));T(()=>JSON.stringify(up({},u)));T(()=>JSON.stringify(Object.assign(new Uint8Array(1),{x:1})));T(()=>JSON.stringify(up(new Uint8Array(1),null)));T(()=>JSON.stringify({b:new Uint8Array(2)},null,1));T(()=>JSON.stringify({0:1,1:2,a:3},new Uint8Array([1])));
T(()=>JSON.stringify([1,2,3],(k,v)=>k==='2'?u:v));T(()=>JSON.parse('[1,2]',function(k,v){return k==='0'?u:v}));T(()=>{var a=up([,1],u);var A=[];return [a[0],0 in a,A.indexOf.call(a,7),A.includes.call(a,7),A.join.call(a),A.slice.call(a),A.concat.call(a,[]),[...A.values.call(a)]]});T(()=>{var a=up([,1],u);var r=[];for(var k in a)r.push(k);return r});T(()=>{var a=up([,,3],u);a[0]=5;return [Object.keys(a),u[0],a[0]]});T(()=>{var a=up([],u);a[5]=1;return [a.length,Object.keys(a)]});T(()=>{var a=up([],u);[].push.call(a,9);return [a.length,Object.keys(a),u[0]]});
T(()=>[].slice.call(u));T(()=>[].concat(u).length);T(()=>[].map.call(u,x=>x*2));T(()=>[].indexOf.call(u,8));T(()=>[].push.call(u,1));T(()=>[].pop.call(u));T(()=>[].splice.call(u,0,1));T(()=>[].sort.call(new Uint8Array([3,1,2])));T(()=>[].filter.call(u,x=>x>7));T(()=>[].flat.call([u]).length);T(()=>[].with.call(u,0,5));T(()=>[].copyWithin.call(new Uint8Array([1,2,3]),0,1));T(()=>[].shift.call(new Uint8Array(1)));
T(()=>Math.max.apply(null,u));T(()=>Object.fromEntries(Object.entries(u)).a);T(()=>JSON.stringify({...u}));T(()=>{var [a,...b]=u;return [a,b]});T(()=>Reflect.apply(Math.max,null,u));T(()=>new Set(u).size);T(()=>JSON.stringify(Object.getOwnPropertyDescriptors(new Uint8Array([1]))));T(()=>Object.groupBy(u,x=>x).a);T(()=>Object.is(u.toString,[].toString))"#,
];

/// Buffers and arrays that change in the middle: while a value, an argument or a key is converted, while a getter runs,
/// between two steps of an iterator.
const MIDWAY: &[&str] = &[
    r#"function mk(n,m){var b=new ArrayBuffer(n===undefined?8:n,{maxByteLength:m||16});return [b,new Uint8Array(b)]}
T(()=>{var [b,u]=mk();u[3]=N('v',()=>{b.transfer();return 5});return [u.length,u[3]]});T(()=>{var [b,u]=mk();u[3]=N('v',()=>{b.resize(2);return 5});b.resize(8);return u});T(()=>{var [b,u]=mk(2);u[3]=N('v',()=>{b.resize(8);return 5});return u});T(()=>{var u=new Uint8Array(4),c;u[1]=N('v',()=>{c=u.buffer.transfer();return 5});return [u.length,new Uint8Array(c)]});
T(()=>{var [b,u]=mk();u[1]+=N('v',()=>{b.transfer();return 5});return u.length});T(()=>{var [b,u]=mk();return Reflect.set(u,1,N('v',()=>{b.transfer();return 5}))});T(()=>{var [b,u]=mk(),o={};return [Reflect.set(o,1,N('v',5),u),u[1],o[1]]});T(()=>{var [b,u]=mk();return Reflect.set({},1,N('v',()=>{b.resize(1);return 5}),u)});T(()=>{'use strict';var [b,u]=mk();u[1]=N('v',()=>{b.resize(0);return 5});return u.length});T(()=>{var [b,u]=mk();u['-0']=N('v',()=>{b.transfer();return 5});return b.detached})"#,
    r#"function mk(n,m){var b=new ArrayBuffer(n===undefined?8:n,{maxByteLength:m||16});return [b,new Uint8Array(b)]}
T(()=>{var [b,u]=mk();Object.defineProperty(u,1,{value:N('v',()=>{b.transfer();return 5})});return u.length});T(()=>{var [b,u]=mk();return Reflect.defineProperty(u,1,{value:N('v',()=>{b.resize(1);return 5})})});T(()=>{var [b,u]=mk();return Reflect.defineProperty(u,1,{get value(){L.push('get');b.transfer();return 5}})});T(()=>{var [b,u]=mk(1);return [Reflect.defineProperty(u,1,{get value(){L.push('get');b.resize(4);return 5}}),u[1]]})"#,
    r#"function mk(n,m){var b=new ArrayBuffer(n===undefined?8:n,{maxByteLength:m||16});return [b,new Uint8Array(b)]}
T(()=>{var [b]=mk();return new Uint8Array(b,0,N('len',()=>{b.transfer();return 1}))});T(()=>{var [b]=mk();return new Uint8Array(b,0,N('len',()=>{b.resize(2);return 4}))});T(()=>{var [b]=mk(2);return new Uint8Array(b,0,N('len',()=>{b.resize(8);return 4}))});T(()=>{var [b]=mk();return new Uint8Array(b,N('off',()=>{b.resize(2);return 4}))});T(()=>{var [b]=mk();return new Uint8Array(b,N('off',()=>{b.resize(2);return 2}))});T(()=>{var b=new ArrayBuffer(8);return new Uint32Array(b,N('off',()=>{b.transfer();return 2}))})"#,
    r#"function mk(n,m){var b=new ArrayBuffer(n===undefined?8:n,{maxByteLength:m||16});return [b,new Uint8Array(b)]}
function nt(f){var t=function(){}.bind();Object.defineProperty(t,'prototype',{get(){L.push('proto');f();return Uint8Array.prototype}});return t}
T(()=>{var [b]=mk();return Reflect.construct(Uint8Array,[b],nt(()=>b.transfer()))});T(()=>{var [b]=mk();return Reflect.construct(Uint8Array,[b,0,4],nt(()=>b.resize(2)))});T(()=>{var [b]=mk();return Reflect.construct(Uint8Array,[b],nt(()=>b.resize(2)))});T(()=>{var [b,u]=mk();return Reflect.construct(Uint8Array,[u],nt(()=>b.transfer()))});T(()=>{var [b,u]=mk();return Reflect.construct(Int16Array,[u],nt(()=>b.resize(3))).length});T(()=>{var a=[1,2,3];return Reflect.construct(Uint8Array,[a],nt(()=>{a.length=1}))});T(()=>{var a={length:2,0:1,1:2};return Reflect.construct(Uint8Array,[a],nt(()=>{a.length=5}))})"#,
    r#"function mk(n,m){var b=new ArrayBuffer(n===undefined?8:n,{maxByteLength:m||16});return [b,new Uint8Array(b)]}
T(()=>{var [b,u]=mk();return [u[3],u[N('k',()=>{b.transfer();return 3})]]});T(()=>{var [b,u]=mk();u[{toString(){L.push('k');b.resize(1);return '3'}}]=N('v',5);b.resize(8);return u});T(()=>{var [b,u]=mk(),r=[];for(var k in u){r.push(k);if(k==='2')b.resize(5)}return r});T(()=>{var [b,u]=mk(4),r=[];for(var x of u){r.push(x);if(r.length===2)b.resize(3)}return r});T(()=>{var [b,u]=mk(4),r=0;for(var x of u){r++;if(r===2)b.transfer()}return r});
T(()=>{var [b,u]=mk(2),[c,w]=mk(4);return [].map.call(u,(x,i)=>{if(!i)b.resize(1);return i})});T(()=>JSON.stringify([1,2],(k,v)=>v));T(()=>{var [b,u]=mk(4);return JSON.stringify(u,(k,v)=>{if(k==='1')b.resize(2);return v})});T(()=>{var [b,u]=mk(4),n=0;return Object.entries(u).length});T(()=>{var [b,u]=mk(4);return Object.assign({},u,{get x(){b.transfer();return 1}},u)[3]})"#,
    r#"function nt(f){var t=function(){}.bind();Object.defineProperty(t,'prototype',{get(){L.push('proto');f&&f();return Uint8Array.prototype}});return t}
function R(a,f,k){T(()=>Reflect.construct(k||Uint8Array,[a],nt(f)))}
var a=[1,2,3];R(a,()=>{a[1]=9});a=[1,2,3];R(a,()=>{a.push(4)});a=[1,,3];R(a);a=[1,,3];R(a,()=>{a[1]=5});a=[1,2,3];Object.defineProperty(a,1,{get(){L.push('g1');return 7}});R(a);a=[1,2,3];R(a,()=>{Object.defineProperty(a,1,{get(){L.push('g1');return 7}})});
a=[N('a',()=>{a[2]=9;return 1}),N('b',2),3];R(a);a=[N('a',()=>{a[2]=9;return 1}),,3];R(a);a=[1,2];a.x=1;R(a,()=>{a[0]=4});a=[1,2,3];a.__proto__={__proto__:Array.prototype,1:8};delete a[1];R(a);a=[1,2,3];class S extends Array{}R(S.of(1,2),()=>{});var s=S.of(1,2);R(s,()=>{s[0]=5});a=[1.5,2.5];R(a,()=>{a[0]=4.5},Float64Array);a=Object.freeze([1,2]);R(a);
a=[1,2,3];Array.prototype[5]=1;R(a,()=>{a[0]=6});delete Array.prototype[5];Array.prototype[1]=8;a=[1,,3];R(a);a=[1,,3];R(a,()=>{a[1]=5});delete Array.prototype[1];
a=[Symbol()];R(a);a=[1,2];T(()=>new Uint8Array(a));var e=[1,2,3];T(()=>Uint8Array.from.call(function(n){e[0]=9;e.length=2;return new Uint8Array(n)},e));e=[1,2,3];T(()=>Uint8Array.from.call(function(n){e[1]=9;return new Uint8Array(n)},e));e=[1,2,3];T(()=>Uint8Array.from(e,(v,i)=>{e[2]=50;return v}));var st=new Set([1,2]);R(st,()=>{st.add(3)});R('abc'.split(''));
a=[1,2,3];R(a,()=>{a[Symbol.iterator]=function(){L.push('own');return [7].values()}});"#,
    r#"function mk(n,m){var b=new ArrayBuffer(n===undefined?8:n,{maxByteLength:m||16}),u=new Uint8Array(b);for(var i=0;i<n;i++)u[i]=i+1;return [b,u]}
function nt(f){var t=function(){}.bind();Object.defineProperty(t,'prototype',{get(){L.push('proto');f();return Uint8Array.prototype}});return t}
[Uint8Array,Int8Array,Uint8ClampedArray,Int16Array,Float32Array,Float64Array].forEach(k=>[0,3,8,12].forEach(to=>{L.push(k.name,to);T(()=>{var [b,u]=mk(8);return Reflect.construct(k,[u],nt(()=>{b.resize(to);if(to==12)u[9]=99}))});T(()=>{var [b]=mk(8),u=new Uint8Array(b,2,4);return Reflect.construct(k,[u],nt(()=>b.resize(to)))});T(()=>{var [b]=mk(8),u=new Uint16Array(b);return Reflect.construct(k,[u],nt(()=>b.resize(to)))});T(()=>{var [b,u]=mk(8);return Reflect.construct(k,[u],nt(()=>{b.resize(to);b.resize(8)}))});T(()=>{var u=new Uint8Array(4);return Reflect.construct(k,[u],nt(()=>u.buffer.transfer()))})}));
T(()=>{var u=new Uint8Array(4);u.buffer.transfer();return Reflect.construct(Uint8Array,[u],nt(()=>{}))});T(()=>{var [b]=mk(8),u=new Uint8Array(b,2,4);b.resize(3);return Reflect.construct(Uint8Array,[u],nt(()=>{}))});T(()=>{var [b]=mk(8),u=new Uint8Array(b,2,4);b.resize(3);return Reflect.construct(Uint8Array,[u],nt(()=>{b.resize(8)}))})"#,
    r#"function nt(f){var t=function(){}.bind();Object.defineProperty(t,'prototype',{get(){L.push('proto');f();return Uint8Array.prototype}});return t}
var F=[Float32Array,Float64Array,Float16Array,Uint8Array];
F.forEach(from=>F.forEach(k=>{L.push(from.name,k.name);T(()=>{var z=from.BYTES_PER_ELEMENT,b=new ArrayBuffer(4*z,{maxByteLength:8*z}),u=new from(b);for(var i=0;i<4;i++)u[i]=i+1.5;return Reflect.construct(k,[u],nt(()=>b.resize(2*z)))})}));
T(()=>{var b=new ArrayBuffer(32,{maxByteLength:64}),u=new Float64Array(b);u[1]=5;return Reflect.construct(Float64Array,[u],nt(()=>b.resize(12)))});T(()=>{var b=new ArrayBuffer(32,{maxByteLength:64}),u=new Float64Array(b);return Reflect.construct(Float64Array,[u],nt(()=>b.resize(0)))});T(()=>{var b=new ArrayBuffer(4,{maxByteLength:64}),u=new Uint8Array(b);return Reflect.construct(Float64Array,[u],nt(()=>{throw 1}))})"#,
    r#"function nt(f){var t=function(){}.bind();Object.defineProperty(t,'prototype',{get(){L.push('proto');f();return Uint8Array.prototype}});return t}
function B(make){for(let map of [undefined,x=>x]){let a=make();T(()=>Uint8Array.from.call(function(n){L.push('n'+n);a[0]=5;return new Uint8Array(n)},a,map))}
let a=make();T(()=>Reflect.construct(Uint8Array,[a],nt(()=>{a[0]=6})));let c=make();T(()=>Uint8Array.from.call(function(n){L.push('n'+n);c.length=1;return new Uint8Array(n)},c))}
B(()=>(['1','2',3]));B(()=>(['7',2]));B(()=>([1,undefined]));B(()=>([undefined,2]));B(()=>([undefined,undefined]));B(()=>([1,null]));B(()=>([1,true]));B(()=>([1,-0,1e300,NaN,1.5]));B(()=>([]));B(()=>([,,1]));B(()=>(new Array(3).fill(1)));B(()=>([1,[2]]));B(()=>([1,{}]));B(()=>(Object.preventExtensions([1,2])));B(()=>(Object.seal([1,2])));B(()=>(Object.freeze([1,2])));B(()=>(Array.of(1,2)));B(()=>([1,2,3].map(x=>x)));B(()=>([1,N('v',3),4]));B(()=>(Object.defineProperty([1,2,3],1,{get(){L.push('g');return 7},configurable:true})));B(()=>(Object.defineProperty([1,2,3],0,{value:4,writable:true,enumerable:false})));B(()=>(Object.setPrototypeOf([1,,3],{__proto__:Array.prototype,1:8})));B(()=>(Object.setPrototypeOf([1,,3],Object.defineProperty({__proto__:Array.prototype},1,{get(){L.push('g');return 7},configurable:true}))));B(()=>((class extends Array{}).of(1,2,3)));B(()=>(new Uint8Array([1,2,3])));B(()=>(new Float64Array([1.5,2.5])));B(()=>({length:3,0:1,1:2,2:3}));
var b=new ArrayBuffer(4,{maxByteLength:8}),u=new Uint8Array(b);for(var to of [2,8])T(()=>{b.resize(4);u[0]=1;u[3]=4;return Uint8Array.from.call(function(n){L.push('n'+n);b.resize(to);return new Uint8Array(n)},u)});T(()=>Uint8Array.from.call(function(n){L.push('n'+n);b.transfer();return new Uint8Array(n)},u));T(()=>Uint8Array.from(u));
Array.prototype[1]=8;T(()=>{var a=[1,2,3];return Reflect.construct(Float64Array,[a],nt(()=>{a.length=1}))});B(()=>[1,,3]);delete Array.prototype[1];B(()=>[1,,3]);
var z=Uint8Array.prototype.__proto__,old=z[Symbol.iterator];z[Symbol.iterator]=function(){L.push('own');return [7].values()};B(()=>new Uint8Array([1,2]))"#,
];

fn check(list: &str, programs: &[&str]) {
    as_chrome(list, programs.iter().map(|p| format!("{PRELUDE}{p}")).collect());
}

#[test]
fn the_objects_are_chromes() {
    check("TYPED_SHAPE", SHAPE);
}

#[test]
fn the_constructors_answer_as_chromes_do() {
    check("TYPED_MAKE", MAKE);
}

#[test]
fn of_and_from_answer_as_chromes_do() {
    check("TYPED_FROM", FROM);
}

#[test]
fn elements_hold_what_chromes_hold() {
    check("TYPED_VALUES", VALUES);
}

#[test]
fn elements_are_properties_as_in_chrome() {
    check("TYPED_KEYS", KEYS);
}

#[test]
fn going_through_one_is_as_in_chrome() {
    check("TYPED_ITERATE", ITERATE);
}

#[test]
fn json_and_array_methods_take_them_as_in_chrome() {
    check("TYPED_MIXED", MIXED);
}

#[test]
fn what_changes_midway_is_seen_as_in_chrome() {
    check("TYPED_MIDWAY", MIDWAY);
}

/// Before [`HOT`] and the random programs: one function that reads and one that writes, called often enough to run as
/// machine code with every kind of array in one place.
const HOT_HELP: &str = r#"function rd(a, i) { return a[i]; } function wr(a, i, v) { a[i] = v; } function strict(a, i, v) { 'use strict'; a[i] = v; return a[i]; }
function E(f) { T(function () { try { return f(); } catch (e) { return e.name; } }); }
var BK = [BigInt64Array, BigUint64Array]; function all(a) { var s = []; for (var i = 0; i < a.length + 1; i++) s.push(show(rd(a, i))); return s.join(); }
for (var n = 0; n < 60; n++) { var w = new Uint8Array(2); wr(w, n % 3, n); rd(w, n % 3); strict([1, 2], 1, 2); strict(w, 0, 1); }
"#;

/// Elements read and written over and over at one place of the program.
const HOT: &[&str] = &[
    // Every kind of array with every kind of value.
    r#"var V = [0, -0, 1, -1, 1.5, 2.5, -1.5, 0.5, 254.5, 255.5, 127, 128, 255, 256, 257, -128, -129, 32767, 32768, 65535, 65536, 2147483647, 2147483648, -2147483648, -2147483649, 4294967295, 4294967296, 1e10, -1e10, 1e300, -1e300, 5e-324, 1e-7, 65504, 65519.99, 65520, 16777217, 0.1, 9007199254740993, NaN, Infinity, -Infinity, true, false, null, undefined, '7', ' 0x10 ', 'x', '', '-0'];
K.forEach(function (k) { var a = new k(1), s = []; V.forEach(function (v) { wr(a, 0, v); s.push(show(rd(a, 0))); }); print(k.name, s.join()); });
BK.forEach(function (k) { var a = new k(2), s = []; [0n, 1n, -1n, 2n ** 63n, 2n ** 64n + 5n, '7', true].forEach(function (v) { wr(a, 0, v); s.push(typeof rd(a, 0) + rd(a, 0)); }); print(k.name, s.join(), rd(a, 1), rd(a, 2)); E(function () { wr(a, 0, 1); }); E(function () { wr(a, 5, 1); }); E(function () { wr(a, 5, undefined); }); });
K.forEach(function (k) { var a = new k(1); wr(a, 0, 1); T(function () { wr(a, 0, 1n); }); T(function () { wr(a, 9, Symbol()); }); T(function () { wr(a, 0, Symbol('q')); }); T(function () { return rd(a, 0); }); });"#,
    // A value whose conversion runs code, which takes the buffer away or changes its length.
    r#"K.slice(0, 3).concat(Float64Array).forEach(function (k) { var b = new ArrayBuffer(16, {maxByteLength: 32}), a = new k(b), f = new k(b, 0, 2), all2 = function () { return [a.length, f.length, rd(a, 0), rd(a, 1), rd(f, 0), rd(f, 1)].map(show).join(); };
T(function () { wr(a, 0, N('plain', 5)); return all2(); }); T(function () { wr(a, 1, N('shrink', function () { b.resize(k.BYTES_PER_ELEMENT); return 6; })); return all2(); }); T(function () { wr(f, 0, N('grow', function () { b.resize(32); return 7; })); return all2(); }); T(function () { wr(a, 1, {toString: function () { L.push('text'); return '8'; }}); return all2(); }); T(function () { wr(a, 99, N('beyond', 1)); return all2(); }); T(function () { wr(a, 0, N('throws', function () { throw new RangeError('stop'); })); }); T(function () { wr(a, 0, N('gone', function () { b.transfer(); return 9; })); return all2(); }); T(function () { wr(a, 0, N('after', 1)); return all2(); }); T(function () { return strict(a, 0, 1); }); });"#,
    // Buffers that change under arrays the place has seen: detached, shorter, longer, shared and growable.
    r#"function state(as) { return as.map(function (a) { return a.length + ':' + show(rd(a, 0)) + ',' + show(rd(a, 1)) + ',' + show(rd(a, 2)) + ',' + (1 in a); }).join(' '); } K.concat(BK).forEach(function (k) { var z = k.BYTES_PER_ELEMENT, one = BK.includes(k) ? 1n : 1, b = new ArrayBuffer(4 * z, {maxByteLength: 8 * z}), as = [new k(b), new k(b, z), new k(b, z, 1), new k(b, 0, 4)], r = [];
as.forEach(function (a, i) { wr(a, 1, one); wr(a, i, one); }); r.push(state(as)); b.resize(3 * z); r.push(state(as)); as.forEach(function (a) { wr(a, 0, one); wr(a, 3, one); }); b.resize(z); r.push(state(as)); as.forEach(function (a) { wr(a, 0, one); wr(a, 1, one); }); b.resize(2 * z - 1); r.push(state(as)); b.resize(0); r.push(state(as)); as.forEach(function (a) { wr(a, 0, one); }); b.resize(8 * z); r.push(state(as)); wr(as[0], 7, one); r.push(show(rd(as[0], 7)), show(rd(as[1], 6)), show(rd(as[0], 8))); b.transfer(); r.push(state(as)); as.forEach(function (a) { wr(a, 0, one); }); r.push(state(as)); print(k.name, r.join(' / ')); });
if (typeof SharedArrayBuffer === 'function') { var sb = new SharedArrayBuffer(4, {maxByteLength: 8}), u = new Uint16Array(sb), v = new Uint16Array(sb, 0, 2); wr(u, 1, 700); wr(u, 2, 5); print(rd(v, 1), rd(u, 2), u.length); sb.grow(8); wr(u, 2, 6); print(rd(u, 2), rd(v, 2), u.length, v.length); }"#,
    // Keys that are not indices, and what the prototype has: a typed array never looks there.
    r#"Object.prototype[5] = 'up'; Uint8Array.prototype[6] = 'proto'; Object.defineProperty(TA.prototype, 7, {get: function () { print('asked'); }, set: function () { print('told'); }, configurable: true}); var a = new Uint8Array([1, 2, 3]), o = Object.create(a);
[0, 2, 3, 5, 6, 7, -1, -0, 1.5, 2.0, '1', '01', '-0', '1.5', '3', 4294967294, 4294967295, 4294967296, 1e21, NaN, 'NaN', Infinity, 'x', null, undefined, true, Symbol.iterator].forEach(function (k) { T(function () { wr(a, k, 9); var r = rd(a, k); return typeof r === 'function' ? 'f' : r; }); }); print(Reflect.ownKeys(a).map(String).join(), all(a)); wr(o, 1, 77); print(rd(o, 1), rd(a, 1), Object.keys(o).join()); wr(o, 5, 4); print(rd(o, 5), Object.keys(o).join()); delete Object.prototype[5]; delete Uint8Array.prototype[6]; delete TA.prototype[7];
T(function () { return strict(a, 9, 1); }); T(function () { return strict(a, -1, 1); }); T(function () { return strict(a, 'NaN', 1); }); a.length = 1; a.extra = 4; T(function () { return strict(a, 2, 200); }); Object.preventExtensions(a); T(function () { return strict(a, 2, 201); }); T(function () { return strict(a, 7, 201); }); var bare = Object.setPrototypeOf(new Int8Array([5, 6, 7]), null); T(function () { return [rd(bare, 2), rd(bare, 3)].join('|'); }); T(function () { return Object.freeze(new Uint8Array(1)); });
print(Reflect.set({}, 5, 1, new Uint8Array(2)), Reflect.set({}, 1, 1, new Uint8Array(2)), Reflect.set(new Uint8Array(2), 5, 1), Reflect.set(new Uint8Array(2), 5, 1, {}), Reflect.defineProperty(new Uint8Array(2), 5, {value: 1}));
T(function () { return Array.prototype.push.call(new Uint8Array(2), 1); }); T(function () { var p = new Uint8Array(3); Object.defineProperty(p, 'length', {value: 1, writable: true}); return [Array.prototype.push.call(p, 5, 6, 7), p.length, Array.prototype.join.call(p)].join('|'); }); E(function () { return Array.from.call(Uint8Array, [1, 2, 300]); }); T(function () { return Array.prototype.concat.call([], new Uint8Array(2)).length; }); class Short extends Array { constructor() { return new Uint8Array(1); } } E(function () { return Short.from([1, 2]); }); E(function () { return Short.of(1, 2); });"#,
    // One place, many kinds: more shapes than it remembers, subclasses, arrays of another make, and what is no array.
    r#"class Sub extends Float32Array { get 9() { return 'nine'; } } var things = K.map(function (k) { return new k([1, 2, 3]); }).concat([new Sub([1.5, 2.5]), [7, 8, 9], {1: 'one', 2: 'two'}, 'str', Object('str'), [1, , 3], new BigInt64Array(3), new Proxy(new Uint8Array([4, 5]), {get: function (t, k) { return 'p' + String(k); }}), function () { return arguments; }(5, 6), 12, new DataView(new ArrayBuffer(4))]); for (var round = 0; round < 30; round++) { var s = []; for (var i = 0; i < things.length; i++) { s.push(show(rd(things[i], round % 4))); } if (round < 4 || round > 27) print(s.join()); } E(function () { return rd(null, 0); }); E(function () { return rd(undefined, 1); });
var m = [new Float64Array([1, 2]), new Uint8Array([3, 4])]; function cell(m, i, j) { return m[i][j]; } function bump(m, i, j) { m[i][j] += 1.5; return m[i][j]++; } for (n = 0; n < 50; n++) { cell(m, n & 1, n % 3); bump(m, n & 1, n & 1); } print(all(m[0]), all(m[1]), cell(m, 0, 2)); var self = new Array(3); function own(a, i) { a = a[i]; return a; } for (n = 0; n < 40; n++) own(new Uint8Array([n]), 0); print(own(new Uint8Array([8]), 0), own(new Float32Array([0.1]), 0)); function keyed(a, k) { k = a[k]; return k; } for (n = 0; n < 40; n++) keyed(new Uint16Array([n, 1]), n & 1); print(keyed(new Uint16Array([513]), 0));
function sum(a) { var t = 0; for (var i = 0; i < a.length; i++) t += a[i]; return t; } var big = new Float64Array(3000); for (n = 0; n < 3000; n++) big[n] = n / 2; print(sum(big), sum(big.subarray(2990)), sum(new Int16Array(big)));"#,
    // Any bits that are a NaN come out as NaN.
    r#"var b = new ArrayBuffer(16), d = new DataView(b), f8 = new Float64Array(b), f4 = new Float32Array(b), f2 = new Float16Array(b), u4 = new Uint32Array(b); [[0x7ff80000, 1], [0xfff80000, 5], [0x7ff00000, 1], [0xfff8dead, 0xbeef], [0xfffe0000, 7], [0x80000000, 0], [0x7ff00000, 0], [1, 0]].forEach(function (p) { wr(u4, 1, p[0]); wr(u4, 0, p[1]); print(show(rd(f8, 0)), typeof rd(f8, 0), show(rd(f4, 0)), show(rd(f4, 1)), show(rd(f2, 3)), rd(u4, 1)); wr(f8, 1, rd(f8, 0)); var c = rd(f8, 1); print(c !== c ? 'a NaN again' : rd(u4, 3) + ' ' + rd(u4, 2)); });"#,
];

/// Arrays over a few buffers, read, written, resized and given away at random, all at the same places. A NaN is read
/// back and written over: which bits it has is the engine's choice, and another array over the buffer would show them.
fn hot_random_programs() -> Vec<String> {
    let body = r#"function dice(n) { seed ^= seed << 13; seed ^= seed >>> 17; seed ^= seed << 5; return (seed >>> 0) % n; } var V = [0, -0, 1, 255, 256, -1, 1.5, -2.5, 65536, 4294967296, NaN, Infinity, true, null, undefined, '12', 0.1], B = [], A = [], out = [];
function size(b, n) { if (b.resizable && !b.detached) b.resize(n); }
function buffer() { return [new ArrayBuffer(32), new ArrayBuffer(16, {maxByteLength: 48}), new ArrayBuffer(3000), new ArrayBuffer(3000, {maxByteLength: 5000})][dice(4)]; } function array() { var b = B[dice(3)], k = K[dice(K.length)], z = k.BYTES_PER_ELEMENT; try { return dice(2) ? new k(b, z * dice(4)) : dice(3) ? new k(b, z * dice(2), dice(5)) : new k(dice(6)); } catch (e) { return new k(3); } }
for (var i = 0; i < 3; i++) B.push(buffer()); for (i = 0; i < 6; i++) A.push(array());
for (var step = 0; step < 900; step++) { var a = A[dice(6)], at = dice(8) ? dice(7) : dice(3000); switch (dice(16)) { case 0: A[dice(6)] = array(); break; case 1: B[dice(3)] = buffer(); break; case 2: i = dice(3); size(B[i], dice(4) ? dice(49) : 3000 > B[i].maxByteLength ? 0 : 3000 + dice(2000)); break; case 3: if (!dice(12)) { try { B[dice(3)].transfer(); } catch (e) {} } break; case 4: case 5: case 6: case 7: case 8: var v = V[dice(V.length)]; wr(a, at, v); if (v === undefined || v !== v) { out.push(show(rd(a, at))); wr(a, at, 0); } break; case 9: wr(a, at, {valueOf: function () { size(B[dice(3)], dice(33)); return 3.5; }}); break; default: out.push(a.length, show(rd(a, at))); } }
print(out.join()); A.forEach(function (a) { print(a[Symbol.toStringTag], a.length, a.length < 60 ? all(a) : ''); });"#;
    (1..=24).map(|n| format!("var seed = {};\n{body}", n * 15_485_863)).collect()
}

fn hot(list: &[impl AsRef<str>]) -> Vec<String> {
    list.iter().map(|program| format!("{PRELUDE}{HOT_HELP}{}", program.as_ref())).collect()
}

#[test]
fn elements_read_and_written_often_are_chromes() {
    as_chrome("TYPED_HOT", hot(HOT));
}

#[test]
fn random_reads_and_writes_while_buffers_change_are_chromes() {
    as_chrome("TYPED_HOT_RANDOM", hot(&hot_random_programs()));
}

/// Answers that were not Chrome's before elements had a way of their own in machine code, and have nothing to do with it.
const TYPED_GAPS: &[Gap] = &[
    Gap {
        program: "BK.forEach(function (k) { var a = new k(2); T(function () { wr(a, 0, 1); }); T(function () { wr(a, 5, 1); }); T(function () { wr(a, 5, undefined); }); });",
        engine: Ok("TypeError: Cannot convert value to a BigInt | \nTypeError: Cannot convert value to a BigInt | \nTypeError: Cannot convert value to a BigInt | \nTypeError: Cannot convert value to a BigInt | \nTypeError: Cannot convert value to a BigInt | \nTypeError: Cannot convert value to a BigInt | \n# ok\n"),
        why: "the error does not name the value",
    },
    Gap {
        program: "class Short extends Array { constructor() { return new Uint8Array(1); } } T(function () { return Array.from.call(Uint8Array, [1, 2, 300]); }); T(function () { return Short.from([1, 2]); }); T(function () { return Short.of(1, 2); });",
        engine: Ok("TypeError: Cannot set property length of [object Object] which has only a getter | \nTypeError: Cannot set property length of [object Object] which has only a getter | \nTypeError: Cannot set property length of [object Object] which has only a getter | \n# ok\n"),
        why: "an element that a typed array has no place for is passed over, and the array's length is what fails; in Chrome the element does",
    },
    Gap {
        program: "T(function () { return rd(null, 0); }); T(function () { return rd(undefined, 1); });",
        engine: Err("a built-in that is not there yet"),
        why: "the words of this error come from the browser's side, which these tests run without",
    },
];

#[test]
fn what_differed_before_is_a_known_gap() {
    known_gaps("TYPED_GAPS", &format!("{PRELUDE}{HOT_HELP}"), TYPED_GAPS);
}
