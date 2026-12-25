//! The methods of typed arrays.
use super::typed::PRELUDE;
use super::*;

/// Every method: what it answers, what it refuses, and on what.
const METHODS: &[&str] = &[
    "Number.prototype.toLocaleString=function(){return 'n'};var P=TA.prototype;for(var m of ['copyWithin', 'every', 'fill', 'filter', 'find', 'findIndex', 'findLast', 'findLastIndex', 'forEach', 'includes', 'indexOf', 'join', 'lastIndexOf', 'map', 'reverse', 'reduce', 'reduceRight', 'set', 'slice', 'some', 'sort', 'subarray', 'toReversed', 'toSorted', 'with', 'toLocaleString']){var f=P[m];print(m,f.length,f.name,Object.hasOwn(f,'prototype'));T(()=>f.call([1]));T(()=>f.call());T(()=>f.call(5,1));var d=new Uint8Array(2);d.buffer.transfer();T(()=>f.call(d,()=>1));T(()=>f.call(new Uint8Array(2)));T(()=>new f())}",
    r#"var a=()=>new Int16Array([5,-3,8,1,-3,0]),b=()=>new Float64Array([1.5,NaN,-0,0,Infinity,-Infinity,2]);
for(let k of [a,b]){T(()=>k().copyWithin(1,3));T(()=>k().copyWithin(-2,0,3));T(()=>k().copyWithin(0,2,-1));T(()=>k().fill(7));T(()=>k().fill('3',1,-1));T(()=>k().fill(1.5,-2));T(()=>k().filter(x=>x>0));T(()=>k().find(x=>x<0));T(()=>k().findIndex(x=>x<0));T(()=>k().findLast(x=>x<0));T(()=>k().findLastIndex(x=>x<0));T(()=>k().find(x=>x===99));T(()=>k().every(x=>x<9));T(()=>k().some(x=>x===8));
T(()=>k().includes(NaN));T(()=>k().includes(-0));T(()=>k().includes(-3,-2));T(()=>k().includes('5'));T(()=>k().indexOf(NaN));T(()=>k().indexOf(0));T(()=>k().indexOf(-3));T(()=>k().indexOf(-3,2));T(()=>k().lastIndexOf(-3));T(()=>k().lastIndexOf(-3,3));T(()=>k().lastIndexOf(0,-9));T(()=>k().lastIndexOf(5,undefined));T(()=>k().join());T(()=>k().join(''));T(()=>k().join('--'));T(()=>k().map(x=>x*2));T(()=>k().reverse());T(()=>k().reduce((p,c)=>p+c));T(()=>k().reduceRight((p,c)=>p+'|'+c));T(()=>k().reduce((p,c,i)=>p+i,'s'));T(()=>k().slice());T(()=>k().slice(1,-1));T(()=>k().slice(4,2));T(()=>k().sort());T(()=>k().sort((x,y)=>y-x));T(()=>k().subarray(1));T(()=>k().subarray(-3,-1));T(()=>k().subarray(4,1));T(()=>k().toReversed());T(()=>k().toSorted());T(()=>k().toSorted((x,y)=>y-x));T(()=>k().with(1,9));T(()=>k().with(-1,'4'));T(()=>k().with(7,1));T(()=>k().with(-8,1));T(()=>k().with(NaN,1));T(()=>k().toString())}
T(()=>new Uint8Array(0).reduce((a,b)=>a));T(()=>new Uint8Array(0).reduceRight((a,b)=>a));T(()=>new Uint8Array(0).join());T(()=>new Uint8Array([1,2]).sort(null));T(()=>new Uint8Array([1,2]).sort(undefined));T(()=>new Uint8Array([1,2]).toSorted({}));T(()=>new Uint8Array([1,2]).sort(5));T(()=>new Uint8Array(3).with(5,{valueOf(){L.push('v');return 1}}));T(()=>new Uint8Array([1,2,3]).join(undefined));T(()=>new Uint8Array([1,2,3]).join(null));T(()=>new Uint8Array(2).join(Symbol()))"#,
    r#"T(()=>{var A=[1,2];Q.toString=null;return Q.join({toString(){return Q.join('+')}})});T(()=>{var a=[Q,1];return a.join({toString(){return a.join('.')}})});
T(()=>{class X extends Uint8Array{}var x=new X(3);x.constructor=undefined;var r=x.slice();return [r instanceof X,x.subarray(1) instanceof X,x.toReversed() instanceof X,x.with(0,1) instanceof X,x.toSorted() instanceof X,x.map(y=>y) instanceof X]});
T(()=>new Uint8Array(3).map(()=>1n));T(()=>new Uint8Array(3).fill(1n));T(()=>new Uint8Array(3).fill(Symbol()));T(()=>new Uint8Array(3).with(0,1n));T(()=>new Uint8Array(3).fill());T(()=>new Float32Array(2).fill());T(()=>new Uint8Array(3).with());T(()=>new Uint8Array([1,0,2]).includes());T(()=>new Uint8Array([1,0,2]).indexOf());T(()=>new Uint8Array([1,0,2]).indexOf('1'));T(()=>new Uint8Array([1,0,2]).indexOf(1n));T(()=>new Uint8Array([1,0,2]).lastIndexOf());T(()=>new Uint8Array([1,2]).subarray(undefined,null));T(()=>new Uint8Array([1,2]).reduce(5));T(()=>new Uint8Array(0).reduce(5));T(()=>new Uint8Array(0).reduce((a,b)=>1,undefined));T(()=>new Uint8Array(2).forEach({}));T(()=>new Uint8Array(2).map(function(v,i,o){L.push(this+'',arguments.length);return i},7))"#,
    r#"var j=0;Number.prototype.toLocaleString=function(){return j++<3?'<'+Q.toLocaleString()+'>':'z'};var Q=new Uint8Array([1,2]);T(()=>Q.toLocaleString());j=0;T(()=>[Q].toLocaleString());Number.prototype.toLocaleString=()=>undefined;T(()=>Q.toLocaleString());Number.prototype.toLocaleString=()=>null;T(()=>Q.toLocaleString());Number.prototype.toLocaleString=5;T(()=>Q.toLocaleString());
Number.prototype.toLocaleString=function(...a){L.push(typeof this,this+'',a.length,a[0],a[1]);return 'n'};T(()=>Q.toLocaleString('en',7));T(()=>Q.toLocaleString());T(()=>new Uint8Array(0).toLocaleString())"#,
];

/// `set`, from an array-like and from another typed array, also of the same buffer.
const SET: &[&str] = &[
    r#"var u=()=>new Uint8Array([1,2,3,4]);T(()=>{var a=u();a.set([9,8],1);return a});T(()=>{var a=u();a.set([9,8],3);return a});T(()=>{var a=u();a.set([9,8],-1);return a});T(()=>{var a=u();a.set([9],Infinity);return a});T(()=>{var a=u();a.set(new Int8Array([-1,-2]),2);return a});T(()=>{var a=u();a.set(new Int8Array(5));return a});T(()=>{var a=u();a.set(a.subarray(0,3),1);return a});T(()=>{var a=u();a.set(new Int8Array(a.buffer,1,3));return a});T(()=>{var a=u(),w=new Uint16Array(a.buffer);w.set(a.subarray(2));return a});T(()=>{var a=u(),w=new Uint16Array(a.buffer);w.set(a.subarray(0,2));return a});
T(()=>{var a=u();return a.set(5)});T(()=>{var a=u();a.set('78',1);return a});T(()=>{var a=u();a.set({length:2,0:7});return a});T(()=>u().set(null));T(()=>u().set());T(()=>{var a=u();a.set([N('x',5),N('y',6)],N('o',1));return a});T(()=>{var a=u();a.set({get length(){L.push('len');return 2},get 0(){L.push('g0');return 1},get 1(){L.push('g1');return 2}},N('o',0));return a});T(()=>{var a=u();a.set({length:5},0)});T(()=>{var a=u();a.set({length:-1},9)});T(()=>{var a=u();a.set([],4);a.set([],5)});T(()=>u().set([1],NaN));T(()=>u().set([1n]));T(()=>u().set([Symbol()]));T(()=>{var a=u();try{a.set([7,Symbol(),8])}catch(e){}return a});
T(()=>{var a=u();a.set([N('d',()=>{a.buffer.transfer();return 5}),6]);return a.length});T(()=>{var b=new ArrayBuffer(4,{maxByteLength:8}),a=new Uint8Array(b);a.set([N('d',()=>{b.resize(2);return 5}),6,7]);return a});T(()=>{var a=u();a.set([1],N('d',()=>{a.buffer.transfer();return 0}))});T(()=>{var a=u();a.set({get length(){a.buffer.transfer();return 1},0:N('v',3)})});T(()=>{var a=u();a.buffer.transfer();a.set([1])});T(()=>{var a=u(),s=u();s.buffer.transfer();a.set(s)});T(()=>{var a=u(),s=u();a.buffer.transfer();a.set(s,N('o',0))});T(()=>{var a=u();a.set([1,,3]);return a});T(()=>{var a=u(),s=u();a.set(s,N('d',()=>{s.buffer.transfer();return 0}))})"#,
];

/// What makes a new array, with constructors of the program and between any two kinds.
const SPECIES: &[&str] = &[
    r#"function sp(f){var a=new Uint8Array([4,3,2,1]);a.constructor={[Symbol.species]:f};return a}
for(var m of ['slice','subarray','map','filter']){var g=(a,...r)=>m==='map'?a.map(x=>x+1):m==='filter'?a.filter(x=>x>1):a[m](1,3);print(m);
T(()=>g(sp(undefined)));T(()=>g(sp(null)));T(()=>g(sp(5)));T(()=>g(sp({})));T(()=>g(sp(()=>1)));T(()=>g(sp(Array)));T(()=>g(sp(Int16Array)));T(()=>g(sp(Uint8Array)));T(()=>g(sp(Float32Array)));T(()=>g(sp(function(...r){L.push('n'+r.length+':'+r.map(x=>x instanceof ArrayBuffer?'AB':x));return new Uint8Array(1)})));T(()=>g(sp(function(...r){L.push('n'+r.length);return new Uint8Array(9).fill(6)})));T(()=>g(sp(function(...r){return new ArrayBuffer(8)})));T(()=>{var a=new Uint8Array(4);a.constructor=undefined;return g(a)});T(()=>{var a=new Uint8Array(4);a.constructor=1;return g(a)});T(()=>{var a=new Uint8Array(4);Object.defineProperty(a,'constructor',{get(){L.push('c');return Uint16Array}});return g(a)});
T(()=>{class X extends Uint8Array{};var x=g(new X([5,6,7,8]));return [x instanceof X,x]});T(()=>{var a=sp(function(n){a.buffer.transfer();return new Uint8Array(4)});return g(a)});T(()=>{var o,a=sp(function(n){o=new Uint8Array(4);o.buffer.transfer();return o});return g(a)});T(()=>{var b=new ArrayBuffer(4,{maxByteLength:8}),a=new Uint8Array(b);a.fill(9);a.constructor={[Symbol.species]:function(n){b.resize(2);return new Uint8Array(4)}};return g(a)});T(()=>{var b=new ArrayBuffer(4,{maxByteLength:8}),a=new Uint8Array(b);var s=a.subarray(1);b.resize(8);return [s.length,a.subarray(1,3).length,a.subarray(1,undefined).length,g(a).length]});T(()=>{var a=sp(function(...r){return a});return g(a)})}
T(()=>{var a=new Uint8Array([1,2,3,4,5]);a.constructor={[Symbol.species]:function(n){return new Uint8Array(a.buffer,1,4)}};return [a.slice(0,4),a]});T(()=>{var a=new Uint8Array([1,2,3,4,5]);a.constructor={[Symbol.species]:function(n){return new Uint16Array(a.buffer.slice(0,4))}};return [a.slice(0,2),a]});T(()=>new Uint8Array(4).subarray(N('b',1),N('e',3)));T(()=>{var a=new Uint8Array(4);return a.subarray(N('b',()=>{a.buffer.transfer();return 1}))});T(()=>{var a=new Uint8Array(4);a.buffer.transfer();return a.subarray(0)});T(()=>{var a=new Uint8Array(4);a.buffer.transfer();return a.slice(0)});T(()=>{var a=new Uint8Array(4);return a.slice(N('b',()=>{a.buffer.transfer();return 1}))});T(()=>{var a=new Uint8Array(4);return a.slice(N('b',()=>{a.buffer.transfer();return 4}))})"#,
    r#"T(()=>{var u=new Uint8Array([1,2,3,4,5,6,7,8]),w=new Uint16Array(u.buffer);w.constructor={[Symbol.species]:function(n){return new Uint16Array(u.buffer,2,3)}};w.slice(0,3);return u});T(()=>{var u=new Uint8Array([1,2,3,4,5,6,7,8]),w=new Uint16Array(u.buffer,2);w.constructor={[Symbol.species]:function(n){return new Uint16Array(u.buffer,0,3)}};w.slice(0,3);return u});T(()=>{var u=new Uint8Array([1,2,3,4,5,6,7,8]);u.constructor={[Symbol.species]:function(n){return new Uint8ClampedArray(u.buffer,1)}};u.slice(0,5);return u});T(()=>{var u=new Uint8Array([1,2,3,4,5,6,7,8]);u.constructor={[Symbol.species]:function(n){return new Uint16Array(u.buffer,0,4)}};u.slice(0,4);return u});
T(()=>{var b=new ArrayBuffer(8,{maxByteLength:16}),a=new Uint8Array(b,2);var s=a.subarray(1);b.resize(10);return [s.length,s.byteOffset]});T(()=>{var b=new ArrayBuffer(8,{maxByteLength:16}),a=new Uint8Array(b,2,4);b.resize(3);return a.subarray(1)});T(()=>{var b=new ArrayBuffer(8,{maxByteLength:16}),a=new Uint8Array(b,2);b.resize(1);return a.subarray(0)});T(()=>{var b=new ArrayBuffer(8,{maxByteLength:16}),a=new Uint8Array(b,2);b.resize(1);return a.subarray(0,0)});T(()=>{var a=new Uint8Array(4);return a.subarray(1).buffer===a.buffer})"#,
    "K.forEach(k=>K.forEach(j=>{T(()=>{var a=new k([1.5,-2,300,NaN]),b=new j(6).fill(1);b.set(a,1);return b});T(()=>{var a=new k([1.5,-2,300,NaN]);a.constructor={[Symbol.species]:j};return [a.slice(1),a.map(x=>x+1),a.filter(x=>x>0)]});T(()=>{var b=new ArrayBuffer(24),a=new k(b),c=new j(b,8);for(var i=0;i<a.length;i++)a[i]=i*3-4;c.set(a.subarray(0,2));return a})}))",
];

/// Buffers that become shorter, longer or detached while a method is at work.
const MIDDLE: &[&str] = &[
    r#"function rz(f,n,to,max){var b=new ArrayBuffer(n,{maxByteLength:max||16}),a=new Uint8Array(b);for(var i=0;i<n;i++)a[i]=i+1;return f(a,to===-1?()=>b.transfer():()=>b.resize(to))}
for(var to of [2,-1,8]){print('to',to);for(var m of ['every','filter','find','findIndex','findLast','findLastIndex','forEach','map','some'])T(()=>rz((a,cut)=>{var s=[],r=a[m](function(v,i,o){if(i===(m.startsWith('findL')?3:1))cut();s.push(i+':'+v+(o===a?'':'!'));return m==='every'||m==='map'||(m==='filter'&&i<4)});return [r,s.join(' ')]},5,to));
for(var m of ['reduce','reduceRight'])T(()=>rz((a,cut)=>{var s=[];var r=a[m]((p,v,i)=>{if(i===(m==='reduce'?2:3))cut();s.push(i+':'+v);return p+'|'+v});return [r,s.join(' ')]},5,to));
for(var m of ['fill','copyWithin','slice','subarray'])T(()=>rz((a,cut)=>[a[m](m==='fill'?9:0,m==='copyWithin'?1:N('s',()=>{cut();return 1})),a],5,to));
T(()=>rz((a,cut)=>[a.fill(N('v',()=>{cut();return 9})),a],5,to));T(()=>rz((a,cut)=>[a.fill(9,1,N('e',()=>{cut();return 4})),a],5,to));T(()=>rz((a,cut)=>[a.copyWithin(1,0,N('e',()=>{cut();return 4})),a],5,to));T(()=>rz((a,cut)=>[a.copyWithin(N('t',()=>{cut();return 1}),0),a],5,to));T(()=>rz((a,cut)=>[a.copyWithin(0,N('f',()=>{cut();return 3})),a],5,to));
T(()=>rz((a,cut)=>a.includes(undefined,N('f',()=>{cut();return 0})),5,to));T(()=>rz((a,cut)=>a.includes(4,N('f',()=>{cut();return 0})),5,to));T(()=>rz((a,cut)=>a.indexOf(undefined,N('f',()=>{cut();return 0})),5,to));T(()=>rz((a,cut)=>a.indexOf(2,N('f',()=>{cut();return 0})),5,to));T(()=>rz((a,cut)=>a.lastIndexOf(2,N('f',()=>{cut();return 9})),5,to));T(()=>rz((a,cut)=>a.lastIndexOf(undefined,N('f',()=>{cut();return 9})),5,to));T(()=>rz((a,cut)=>a.join({toString(){cut();return '-'}}),5,to));
T(()=>rz((a,cut)=>[a.with(1,N('v',()=>{cut();return 9})),a],5,to));T(()=>rz((a,cut)=>[a.with(4,N('v',()=>{cut();return 9})),a],5,to));T(()=>rz((a,cut)=>[a.with(N('i',()=>{cut();return 4}),3),a],5,to));T(()=>rz((a,cut)=>[a.with(6,N('v',()=>{cut();return 9})),a],5,to));T(()=>rz((a,cut)=>[a.with(-1,N('v',()=>{cut();return 9})),a],5,to));
T(()=>rz((a,cut)=>{var k=0;return [a.sort((x,y)=>{if(k++===1)cut();return y-x}),a]},5,to));T(()=>rz((a,cut)=>{var k=0;return [a.toSorted((x,y)=>{if(k++===1)cut();return y-x}),a]},5,to));T(()=>rz((a,cut)=>a.slice(1,N('e',()=>{cut();return 5})),5,to));T(()=>rz((a,cut)=>a.set([1,2],N('o',()=>{cut();return 1})),5,to));
T(()=>rz((a,cut)=>{Number.prototype.toLocaleString=function(){L.push(typeof this+this);if(this==2)cut();return 'x'+this};return a.toLocaleString('en',{a:1})},5,to));T(()=>rz((a,cut)=>a.at(N('i',()=>{cut();return -1})),5,to))}"#,
    r#"function oob(f,n,to){var b=new ArrayBuffer(8,{maxByteLength:16}),a=new Uint8Array(b,2,4);for(var i=0;i<8;i++)new Uint8Array(b)[i]=i;return f(a,()=>b.resize(to),b)}
for(var to of [3,5,1]){print('oob',to);for(var m of ['fill','copyWithin','slice','subarray','with','set','includes','indexOf','lastIndexOf','join','at','toSorted','sort','reverse','toReversed','map'])T(()=>oob((a,cut)=>{var c=N('c',()=>{cut();return 1});switch(m){case 'fill':return a.fill(c);case 'copyWithin':return a.copyWithin(c,0);case 'slice':return a.slice(c);case 'subarray':return a.subarray(c);case 'with':return a.with(c,5);case 'set':return a.set([9],c);case 'join':return a.join({toString(){cut();return '-'}});case 'at':return a.at(c);case 'toSorted':case 'sort':var k=0;return [a[m]((x,y)=>{if(!k++)cut();return y-x}),k];case 'reverse':case 'toReversed':cut();return a[m]();case 'map':cut();return a.map(x=>x);default:return a[m](3,c)}},8,to))}
function dt(n){var u=new Uint8Array(n);return [u,v=>N('c',()=>{u.buffer.transfer();return v})]}
T(()=>{var [u,c]=dt(4);return u.copyWithin(c(4),0)});T(()=>{var [u,c]=dt(4);return u.copyWithin(0,c(4))});T(()=>{var [u,c]=dt(4);return u.copyWithin(0,0,c(0))});T(()=>{var [u,c]=dt(4);return u.fill(1,c(4))});T(()=>{var [u,c]=dt(0);return u.fill(c(1))});T(()=>{var [u,c]=dt(0);return u.copyWithin(c(1),0)});T(()=>{var [u,c]=dt(0);return u.includes(undefined,c(1))});T(()=>{var [u,c]=dt(0);return u.indexOf(1,c(1))});T(()=>{var [u,c]=dt(0);return u.lastIndexOf(1,c(1))});T(()=>{var [u,c]=dt(0);return u.slice(c(1))});T(()=>{var [u,c]=dt(4);return u.slice(c(4))});T(()=>{var [u,c]=dt(4);return u.set([],c(-1))});T(()=>{var [u,c]=dt(4);return u.set([],c(0))});T(()=>{var [u,c]=dt(4);u.set(new Uint8Array(9),c(0))});T(()=>{var [u,c]=dt(4);u.buffer.transfer();u.set([],-1)});"#,
];

/// `sort` and `toSorted`: every call of the function with its two arguments, up to 200 elements, also where the function
/// is no order, throws or changes the buffer. A sum stands for the calls of a long one.
const SORT: &[&str] = &[
    r#"function run(k,n,seed,cmp){var h=0,c=0,a=new k(n);for(var i=0;i<n;i++)a[i]=seed=(seed*1103+12345)%65521%251;a.sort((x,y)=>{c++;h=(Math.imul(h,31)+x*257+y)|0;return cmp(x,y)});return c+':'+h+':'+a.join('').length+':'+a.reduce((p,x)=>(Math.imul(p,31)+x)|0,0)}
var C=[(x,y)=>x-y,(x,y)=>y-x,()=>0,(x,y)=>x>y,(x,y)=>x<y,()=>-1,()=>1,()=>NaN,(x,y)=>(x*7+y*3)%5-2,()=>undefined,(x,y)=>String(x-y),(x,y)=>x&1?-1:x-y];
for(var n=0;n<=200;n+=n<40?1:23)print(n,C.map((c,i)=>run(i&1?Uint8Array:Float64Array,n,n+i,c)).join(' '))"#,
    r#"var v=[3,NaN,-0,0,-1,Infinity,NaN,-Infinity,0,-0,1.5,-2.5,0,-0];for(let k of [Float64Array,Float32Array,Float16Array]){T(()=>{var a=new k(v).sort();return [...a].map(x=>Object.is(x,-0)?'-0':x)});T(()=>{var a=new k(v).toSorted();return [...a].map(x=>Object.is(x,-0)?'-0':x)});T(()=>{var a=new k(v).sort((x,y)=>{L.push(Object.is(x,-0)?'-0':x,Object.is(y,-0)?'-0':y,'/');return x-y});return [...a].map(x=>Object.is(x,-0)?'-0':x)})}
K.forEach(k=>{T(()=>new k([200,-3,70000,5,-1,3e9,0,9]).sort());T(()=>new k([200,-3,70000,5,-1,3e9,0,9]).toSorted((x,y)=>x<y));T(()=>{var a=new k([9,8,7,6,5,4]);a.subarray(1,4).sort();return a})});
[1,2,5,9,13].forEach(at=>['throw','detach','shrink','grow','write'].forEach(what=>['sort','toSorted'].forEach(m=>{L.push(at,what,m);var b=new ArrayBuffer(8,{maxByteLength:16}),a=new Uint8Array(b),n=0,r;a.set([5,3,8,1,9,2,7,4]);T(()=>{r=a[m]((x,y)=>{if(++n===at){if(what==='throw')throw new Error('mine');if(what==='detach')b.transfer();if(what==='shrink')b.resize(3);if(what==='grow')b.resize(12);if(what==='write')a.fill(77)}return x-y});return r});T(()=>[n,a.length,a])})));
var f=new Uint8Array(new ArrayBuffer(8,{maxByteLength:8}),2,4);f.set([4,3,2,1]);T(()=>{f.sort((x,y)=>{f.buffer.resize(5);return x-y});return f.length});T(()=>{f.buffer.resize(8);return new Uint8Array(f.buffer)});T(()=>new Uint8Array([3,1,2]).sort((a,b)=>'x'));T(()=>new Uint8Array([3,1,2]).sort((a,b)=>N('r',a-b)));T(()=>new Uint8Array([3,1,2]).sort((a,b)=>{throw 5}));T(()=>new Uint8Array([3,1,2]).sort((a,b)=>Symbol()));T(()=>new Uint8Array([3,1,2]).sort((a,b)=>1n));T(()=>{var a=new Uint8Array([3,1,2]);a.sort((x,y)=>{a[0]=99;return x-y});return a});T(()=>{var a=new Uint8Array([3,1,2]);try{a.sort((x,y)=>{a[1]=77;throw 1})}catch(e){}return a});T(()=>{var a=new Uint8Array([3,1,2]);a.sort(function(){'use strict';L.push(this===undefined,arguments.length);return 0});return a});"#,
];

/// `fromBase64`, `setFromBase64` and `toBase64`, the second program with 4,000 texts made at random.
const BASE64: &[&str] = &[
    r#"for(var m of ['fromBase64','fromHex'])print(m,Uint8Array[m].length,Uint8Array[m].name,Int8Array[m]);for(var m of ['toBase64','setFromBase64','toHex','setFromHex'])print(m,Uint8Array.prototype[m].length,Uint8Array.prototype[m].name);
var d=s=>JSON.stringify(s);function B(s,o){T(()=>{var r=Uint8Array.fromBase64(s,o);return r});T(()=>{var u=new Uint8Array(5).fill(170),r=u.setFromBase64(s,o);return [r.read+'/'+r.written,Object.keys(r).join(),u]});T(()=>{var u=new Uint8Array(5).fill(170);try{u.setFromBase64(s,o)}catch(e){L.push(e.name)}return u})}
for(var s of ['','Zg==','Zg=','Zg','Z','Zm8=','Zm8','Zm9v','Zm9vYg==','Zm9vYmFy','Zm9vYmFyZm9v','Zh==','Zm9=','Zm9vZh','Z g = =','Zg= =','Zg==\n','Zg== x','Zg==Zg==','=','==','====','Z===','Zg===','Zm9v=','Zm9v====','Zm9v!','!','+/+/','-_-_','\tZ\n\f\r m9v\x0b','Z=','Z==','Z = = ','Zm9vZ==','Z===','\u00a0Zg==','Zm9vYmFyZ','Zm9vYmFyZh','Zm9vYmFyZm9vZ!','Zm9vYmFy=','Zm9vYmFy!','\u0141g=='])for(var o of [undefined,{lastChunkHandling:'strict'},{lastChunkHandling:'stop-before-partial'},{alphabet:'base64url'}]){print(d(s),d(o));B(s,o)}"#,
    r#"var s=7;function R(n){s=(s*48271)%2147483647;return s%n}var A='AZgz09+/-_ \n=!',H=['loose','strict','stop-before-partial'];
for(var g=0;g<40;g++){var h=0,c=[0,0,0];for(var j=0;j<100;j++){var t='',n=R(4)?R(14):R(90);for(var i=0;i<n;i++)t+=A[R(R(9)?6:14)];t+=['','','=','==','===',' ','\n','=\t='][R(8)];
var o={lastChunkHandling:H[R(3)],alphabet:R(3)?'base64':'base64url'},m=R(2)?0:R(40)+1,r;try{if(m){var u=new Uint8Array(m);r=u.setFromBase64(t,o);r=r.read+'/'+u.subarray(0,r.written).join();c[1]++}else{r=Uint8Array.fromBase64(t,o);r=r.join()+r.toBase64(o)+r.toHex();c[0]++}}catch(e){r=e.name;c[2]++}for(i=0;i<r.length;i++)h=(Math.imul(h,31)+r.charCodeAt(i))|0}print(g,h,c.join())}"#,
];

/// The functions for hex, the options of those for base64, and what is refused.
const HEX: &[&str] = &[
    r#"function H(s){T(()=>Uint8Array.fromHex(s));T(()=>{var u=new Uint8Array(3).fill(170),r=u.setFromHex(s);return [r.read+'/'+r.written,u]});T(()=>{var u=new Uint8Array(3).fill(170);try{u.setFromHex(s)}catch(e){L.push(e.name)}return u})}
for(var s of ['','0','00','0a0B','fF','abc','zz','0g','00zz','0011zz','001122zz','00112233','0011223','0011223z',' 00','00 ','\u0130\u0130','0x']){print(JSON.stringify(s));H(s)}
for(var v of [undefined,null,5,{},Object('00'),['00'],Symbol()]){T(()=>Uint8Array.fromHex(v));T(()=>Uint8Array.fromBase64(v));T(()=>new Uint8Array(2).setFromHex(v));T(()=>new Uint8Array(2).setFromBase64(v))}
var U=new Uint8Array([255,254,253,0,62,63,251,240,7]);for(var n=0;n<8;n++){T(()=>U.subarray(0,n).toBase64());T(()=>U.subarray(0,n).toBase64({alphabet:'base64url'}));T(()=>U.subarray(0,n).toBase64({omitPadding:true}));T(()=>U.subarray(1,n+1).toHex())}
for(var o of [null,5,'x',Object('x'),[],()=>1,Symbol()]){T(()=>U.toBase64(o));T(()=>Uint8Array.fromBase64('Zg==',o));T(()=>new Uint8Array(2).setFromBase64('Zg==',o))}
for(var o of [{alphabet:'x'},{alphabet:null},{alphabet:Object('base64')},{alphabet:5},{lastChunkHandling:'x'},{lastChunkHandling:null},{lastChunkHandling:Object('strict')},{get alphabet(){L.push('al')},get lastChunkHandling(){L.push('lc')},get omitPadding(){L.push('op');return N('op')}},{alphabet:'x',get lastChunkHandling(){L.push('lc')},get omitPadding(){L.push('op')}}]){T(()=>U.toBase64(o));T(()=>Uint8Array.fromBase64('Zg==',o));T(()=>new Uint8Array(2).setFromBase64('Zg==',o));T(()=>new Uint8Array(2).setFromBase64(5,o))}
for(var t of [undefined,5,[1],{},new Int8Array(2),new Uint8ClampedArray(2),new ArrayBuffer(2)]){T(()=>U.toBase64.call(t));T(()=>U.toHex.call(t));T(()=>U.setFromHex.call(t,'00'));T(()=>U.setFromBase64.call(t,'Zg=='));T(()=>U.setFromHex.call(t,5))}
T(()=>Uint8Array.fromHex.call(5,'00'));T(()=>Uint8Array.fromBase64.call(class X{},'Zg=='));T(()=>{class X extends Uint8Array{};return X.fromHex('00') instanceof X});
function dt(){var u=new Uint8Array(3);u.buffer.transfer();return u}T(()=>dt().toHex());T(()=>dt().toBase64());T(()=>dt().toBase64({get alphabet(){L.push('al')}}));T(()=>dt().setFromHex('00'));T(()=>dt().setFromHex('zz'));T(()=>dt().setFromHex(''));T(()=>dt().setFromBase64('Zg=='));T(()=>dt().setFromBase64('!'));T(()=>dt().setFromBase64(''));T(()=>{var u=new Uint8Array(3);return u.toBase64({get omitPadding(){u.buffer.transfer()}})});T(()=>{var u=new Uint8Array(3);return u.setFromBase64('Zg==',{get alphabet(){u.buffer.transfer()}})});T(()=>{var u=new Uint8Array(2);var r=u.setFromHex('00');return [JSON.stringify(r),Object.getPrototypeOf(r)===Object.prototype]});T(()=>new Uint8Array(0).setFromBase64('Zg==').read);T(()=>new Uint8Array(0).setFromBase64('!').read);T(()=>new Uint8Array(0).setFromHex('zz').read);T(()=>new Uint8Array(0).setFromHex('0').read)"#,
    "for(let v of [new Int8Array(1),new Uint8ClampedArray(1),new Float64Array(1),new Uint16Array(0)])for(let f of [()=>Uint8Array.prototype.toHex.call(v),()=>Map.prototype.get.call(v),()=>TA.prototype.slice.call(new Map),()=>v()])T(f);class Z8 extends Int8Array{};T(()=>Uint8Array.prototype.toHex.call(new Z8(1)));T(()=>Map.prototype.get.call(new Z8(1)));T(()=>Uint8Array.prototype.toHex.call(new Map));T(()=>Uint8Array.prototype.toHex.call(new Date(0)));T(()=>Uint8Array.prototype.toHex.call('ab'));T(()=>Uint8Array.prototype.toHex.call(Object.create(Uint8Array.prototype)));",
];

fn check(list: &str, programs: &[&str]) {
    as_chrome(list, programs.iter().map(|p| format!("{PRELUDE}{p}")).collect());
}

#[test]
fn methods_answer_as_chromes_do() {
    check("TYPED_METHODS", METHODS);
}

#[test]
fn set_does_as_chromes_does() {
    check("TYPED_SET", SET);
}

#[test]
fn new_arrays_are_made_as_in_chrome() {
    check("TYPED_SPECIES", SPECIES);
}

#[test]
fn methods_see_a_buffer_change_as_in_chrome() {
    check("TYPED_MIDDLE", MIDDLE);
}

#[test]
fn sorting_compares_as_chrome_does() {
    check("TYPED_SORT", SORT);
}

#[test]
fn base64_is_read_as_in_chrome() {
    check("TYPED_BASE64", BASE64);
}

#[test]
fn hex_and_options_are_as_in_chrome() {
    check("TYPED_HEX", HEX);
}
