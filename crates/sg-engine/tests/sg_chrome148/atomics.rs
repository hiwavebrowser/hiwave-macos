//! `Atomics`.
use super::typed::PRELUDE;
use super::*;

/// Every function on every kind, with values that do not fit.
const PLAIN: &[&str] = &[
    r#"var M=['Int8','Uint8','Int16','Uint16','Int32','Uint32','Float16','Float32','Float64'];
var dv=(...a)=>{var b=new Uint8Array([1,2,3,4,5,6,7,8,0x80,0x81,0x82,0x83,0x84,0x85,0x86,0x87]).buffer;return new DataView(b,...a)};
function nt(f,P){var t=function(){}.bind();Object.defineProperty(t,'prototype',{get(){L.push('proto');f&&f();return P||DataView.prototype}});return t}
function sv(r){return r instanceof DataView?'DV('+r.byteOffset+','+r.byteLength+')':r}
var O=['load','store','add','sub','and','or','xor','exchange','compareExchange'];
for(let k of K){let a=new k(4);for(let op of O){a[1]=100;T(()=>[Atomics[op](a,1,7,9),a[1]])}}
for(let k of K.slice(0,6)){let a=new k(2);for(let op of O.slice(1))for(let v of [-1,300,70000,3e9,-3e9,1.9,-1.9,NaN,Infinity,-Infinity,-0,'5',undefined,null,true,1e20]){a[0]=77;L.push(k.name,op,String(v));T(()=>[Atomics[op](a,0,v,5),a[0]]);}
for(let e of [77,77.5,-179,333,4294967373,65613,'77'])for(let s of [200,70000]){a[0]=77;T(()=>[Atomics.compareExchange(a,0,e,s),a[0]])}
a[0]=-1;T(()=>[Atomics.compareExchange(a,0,-1,5),a[0]]);a[0]=-1;T(()=>[Atomics.compareExchange(a,0,a[0],5),a[0]])}"#,
    r#"var M=['Int8','Uint8','Int16','Uint16','Int32','Uint32','Float16','Float32','Float64'];
var dv=(...a)=>{var b=new Uint8Array([1,2,3,4,5,6,7,8,0x80,0x81,0x82,0x83,0x84,0x85,0x86,0x87]).buffer;return new DataView(b,...a)};
function nt(f,P){var t=function(){}.bind();Object.defineProperty(t,'prototype',{get(){L.push('proto');f&&f();return P||DataView.prototype}});return t}
function sv(r){return r instanceof DataView?'DV('+r.byteOffset+','+r.byteLength+')':r}
for(let v of [-1,9.7,'7',N('i',2.9),undefined,null])T(()=>Atomics.exchange(new Int8Array([1,2,3]),v,-129));
T(()=>Atomics.store(new Uint8Array(1),0,-0));T(()=>Atomics.store(new Uint8Array(1),0,'0x1ff'));T(()=>Atomics.add(new Uint32Array([4294967295]),0,1));T(()=>{var a=new Uint32Array([5]);return [Atomics.sub(a,0,7),a[0]]});T(()=>{var a=new Int8Array([-128]);return [Atomics.sub(a,0,1),a[0]]});T(()=>{var a=new Uint32Array([4294967295]);return [Atomics.compareExchange(a,0,-1,3),a[0]]});T(()=>{var a=new Int16Array([-1]);return [Atomics.compareExchange(a,0,65535,3),a[0]]})"#,
];

/// What they refuse and in which order, and the functions for waiting.
const REFUSE: &[&str] = &[
    r#"var M=['Int8','Uint8','Int16','Uint16','Int32','Uint32','Float16','Float32','Float64'];
var dv=(...a)=>{var b=new Uint8Array([1,2,3,4,5,6,7,8,0x80,0x81,0x82,0x83,0x84,0x85,0x86,0x87]).buffer;return new DataView(b,...a)};
function nt(f,P){var t=function(){}.bind();Object.defineProperty(t,'prototype',{get(){L.push('proto');f&&f();return P||DataView.prototype}});return t}
function sv(r){return r instanceof DataView?'DV('+r.byteOffset+','+r.byteLength+')':r}
var O=['load','store','add','sub','and','or','xor','exchange','compareExchange'];
var X=[...O,'wait','waitAsync','notify','isLockFree','pause'];
for(let op of X){let f=Atomics[op];print(op);T(()=>f());for(let v of [undefined,1,{},[1],new Uint8ClampedArray(2),new Float64Array(2),new DataView(new ArrayBuffer(8)),new ArrayBuffer(8),new Uint8Array(2),'ab'])T(()=>f(v,0,N('v',1),N('w',2)));
for(let i of [-1,2,3,1.9,'1',NaN,undefined,null,Infinity,2**53,Symbol(),{},'x',-0.5])T(()=>f(new Int32Array(2),i,N('v',1),N('w',2)));
T(()=>f(new Int32Array(2),N('i',0),N('v',1),N('w',2)));T(()=>f(new Int32Array(2),N('i',5),N('v',1),N('w',2)));T(()=>f(new Int32Array(2),0,Symbol(),1));T(()=>f(new Int32Array(2),0,1,Symbol()));var d=new Int32Array(2);d.buffer.transfer();T(()=>f(d,N('i',0),N('v',1),N('w',2)))}"#,
    r#"var M=['Int8','Uint8','Int16','Uint16','Int32','Uint32','Float16','Float32','Float64'];
var dv=(...a)=>{var b=new Uint8Array([1,2,3,4,5,6,7,8,0x80,0x81,0x82,0x83,0x84,0x85,0x86,0x87]).buffer;return new DataView(b,...a)};
function nt(f,P){var t=function(){}.bind();Object.defineProperty(t,'prototype',{get(){L.push('proto');f&&f();return P||DataView.prototype}});return t}
function sv(r){return r instanceof DataView?'DV('+r.byteOffset+','+r.byteLength+')':r}
var i=new Int32Array(4);for(let f of [Atomics.wait,Atomics.waitAsync]){T(()=>f(i,0,0,0));T(()=>f(i,0,1,0));T(()=>f(i,N('i',0),N('v',0),N('t',1)));T(()=>f(i,N('i',9),N('v',0),N('t',1)));T(()=>f(new Uint8Array(4),0,0,0));T(()=>f(i))}
for(let c of [undefined,0,1,-1,-5,1.5,NaN,Infinity,'x',Symbol(),{},N('c',2)])T(()=>Atomics.notify(i,0,c));T(()=>Atomics.notify(i,0));T(()=>Atomics.notify(i));T(()=>Atomics.notify(new Uint8Array(4),0));T(()=>Atomics.notify(new Uint32Array(4),0));T(()=>Atomics.notify(i,N('i',4),N('c',1)));
for(let n of [undefined,0,1,2,3,4,5,8,16,'4',4.9,-4,NaN,Infinity,null,N('n',8),Symbol()])T(()=>Atomics.isLockFree(n));T(()=>Atomics.isLockFree());
for(let n of [undefined,0,1,-1,-0,1.5,NaN,Infinity,'1',null,{},N('n',1),2**60,Symbol(),true])T(()=>Atomics.pause(n));T(()=>Atomics.pause());
T(()=>Object.isExtensible(Atomics));"#,
];

/// Buffers that change while an argument is converted.
const MIDWAY: &[&str] = &[
    r#"var M=['Int8','Uint8','Int16','Uint16','Int32','Uint32','Float16','Float32','Float64'];
var dv=(...a)=>{var b=new Uint8Array([1,2,3,4,5,6,7,8,0x80,0x81,0x82,0x83,0x84,0x85,0x86,0x87]).buffer;return new DataView(b,...a)};
function nt(f,P){var t=function(){}.bind();Object.defineProperty(t,'prototype',{get(){L.push('proto');f&&f();return P||DataView.prototype}});return t}
function sv(r){return r instanceof DataView?'DV('+r.byteOffset+','+r.byteLength+')':r}
var O=['load','store','add','sub','and','or','xor','exchange','compareExchange'];
var X=[...O,'wait','waitAsync','notify'];
for(let op of X)for(let to of [0,4,8,12,-1]){let mk=(a)=>{var b=new ArrayBuffer(8,{maxByteLength:16}),v=new Int32Array(b,...a);v[1]=9;return [b,v,()=>to<0?b.transfer():b.resize(to)]};print(op,to);
for(let a of [[],[0,2]]){T(()=>{var [b,v,c]=mk(a);c();return Atomics[op](v,N('i',1),N('v',1),N('w',1))});T(()=>{var [b,v,c]=mk(a);return [Atomics[op](v,N('i',()=>{c();return 1}),N('v',1),N('w',1)),v]});T(()=>{var [b,v,c]=mk(a);return [Atomics[op](v,1,N('v',()=>{c();return 1}),N('w',1)),v]});T(()=>{var [b,v,c]=mk(a);return [Atomics[op](v,1,N('v',1),N('w',()=>{c();return 1})),v]});T(()=>{var [b,v,c]=mk(a);return [Atomics[op](v,0,N('v',()=>{c();return 3}),N('w',1)),v]})}}"#,
];

fn check(list: &str, programs: &[&str]) {
    as_chrome(list, programs.iter().map(|p| format!("{PRELUDE}{p}")).collect());
}

#[test]
fn the_functions_answer_as_chromes_do() {
    check("ATOMICS_PLAIN", PLAIN);
}

#[test]
fn what_is_refused_is_as_in_chrome() {
    check("ATOMICS_REFUSE", REFUSE);
}

#[test]
fn what_changes_midway_is_seen_as_in_chrome() {
    check("ATOMICS_MIDWAY", MIDWAY);
}

#[test]
fn shared_array_buffer_and_atomics_work() {
    use sg_vm::{model::Model, Vm};
    let cases = [
        // Basic SAB, growable SAB, length-tracking TypedArray/DataView, slice, toStringTag, and shrink/overflow rejection.
        (
            "var sab = new SharedArrayBuffer(8, { maxByteLength: 16 });
             var i32 = new Int32Array(sab);
             var dv = new DataView(sab);
             Atomics.store(i32, 0, 10);
             Atomics.add(i32, 0, 32);
             sab.grow(16);
             dv.setInt32(12, 99, true);
             var sl = sab.slice(0, 4);
             var errs = [];
             try { sab.grow(8); } catch (e) { errs.push(e.name); }
             try { sab.grow(20); } catch (e) { errs.push(e.name); }
             try { new SharedArrayBuffer(4).grow(4); } catch (e) { errs.push(e.name); }
             print(sab.byteLength, sab.maxByteLength, sab.growable, i32.length, i32[0], i32[3], new Int32Array(sl)[0], Object.prototype.toString.call(sab), errs.join());",
            vec!["16 16 true 4 42 99 42 [object SharedArrayBuffer] RangeError,RangeError,TypeError"],
        ),
        // Atomics.wait (not-equal, timed-out), Atomics.waitAsync + Atomics.notify FIFO waking & count cap.
        (
            "var sab = new SharedArrayBuffer(16);
             var i32 = new Int32Array(sab);
             var b64 = new BigInt64Array(sab);
             var log = [
               Atomics.wait(i32, 0, 1),
               Atomics.wait(i32, 0, 0, 0),
               Atomics.wait(b64, 1, 1n),
               Atomics.wait(b64, 1, 0n, 0),
             ];
             var r1 = Atomics.waitAsync(i32, 0, 1);
             var r2 = Atomics.waitAsync(i32, 0, 0, 0);
             var w1 = Atomics.waitAsync(i32, 0, 0);
             var w2 = Atomics.waitAsync(i32, 0, 0);
             var w3 = Atomics.waitAsync(b64, 1, 0n);
             log.push(r1.async + ':' + r1.value, r2.async + ':' + r2.value, String(w1.async));
             w1.value.then(v => log.push('w1:' + v));
             w2.value.then(v => log.push('w2:' + v));
             w3.value.then(v => log.push('w3:' + v));
             log.push('n1=' + Atomics.notify(i32, 0, 1));
             log.push('n2=' + Atomics.notify(i32, 0));
             log.push('n3=' + Atomics.notify(b64, 1, 1));
             Promise.resolve().then(() => print(log.join()));",
            vec!["not-equal,timed-out,not-equal,timed-out,false:not-equal,false:timed-out,true,n1=1,n2=1,n3=1,w1:ok,w2:ok,w3:ok"],
        ),
    ];
    on_script_thread(move || {
        for (source, expected) in cases {
            for stress in [0, 1] {
                let vm = Vm::new(Model::new(1 << 20, stress)).unwrap();
                sg_builtins::install(&vm).unwrap();
                sg_builtins::install_shared_array_buffer(&vm).unwrap();
                let main = vm.load(&sg_bytecode::compile(source, 1 << 20).expect(source)).expect("verify");
                vm.run(main).expect(source);
                vm.run_jobs().expect(source);
                assert_eq!(vm.output(), expected, "{source}");
            }
        }
    });
}
