//! `DataView`.
use super::typed::PRELUDE;
use super::*;

/// The constructor, the prototype and its methods.
const SHAPE: &[&str] = &[
    r#"function d(o){Reflect.ownKeys(o).filter(k=>!String(k).includes('BigInt')&&!String(k).includes('BigUint')).forEach(k=>{var p=Object.getOwnPropertyDescriptor(o,k),f=v=>typeof v==='function'?'f:'+v.name+'/'+v.length+(Object.hasOwn(v,'prototype')?'P':''):typeof v==='string'?v:typeof v;print(String(k),'value' in p?f(p.value):'get '+f(p.get)+' set '+f(p.set),+!!p.writable,+p.enumerable,+p.configurable)})}
print(typeof DataView,DataView.length,DataView.name);d(DataView);print('--');d(DataView.prototype);print(Object.getPrototypeOf(DataView)===Function.prototype,Object.prototype.toString.call(new DataView(new ArrayBuffer(1))));print('--');print(typeof Atomics,Object.prototype.toString.call(Atomics));d(Atomics);print(ArrayBuffer.isView(new DataView(new ArrayBuffer(1))))"#,
];

/// The constructor: every offset and length, what it refuses and in which order, and buffers that change meanwhile.
const MAKE: &[&str] = &[
    r#"var M=['Int8','Uint8','Int16','Uint16','Int32','Uint32','Float16','Float32','Float64'];
var dv=(...a)=>{var b=new Uint8Array([1,2,3,4,5,6,7,8,0x80,0x81,0x82,0x83,0x84,0x85,0x86,0x87]).buffer;return new DataView(b,...a)};
function nt(f,P){var t=function(){}.bind();Object.defineProperty(t,'prototype',{get(){L.push('proto');f&&f();return P||DataView.prototype}});return t}
function sv(r){return r instanceof DataView?'DV('+r.byteOffset+','+r.byteLength+')':r}
T(()=>DataView(new ArrayBuffer(1)));for(let v of [undefined,null,1,'a',{},[],new Uint8Array(4),Symbol()])T(()=>new DataView(v));
var b=new ArrayBuffer(8);for(let o of [undefined,null,0,1,8,9,-1,-0.5,1.9,'3','x',NaN,Infinity,-Infinity,2**53,2**53-1,2**60,Symbol(),{}]){L.push(String(o));T(()=>sv(new DataView(b,o)));T(()=>sv(new DataView(b,1,o)));T(()=>sv(new DataView(b,undefined,o)))}
T(()=>sv(new DataView(b,9,1)));T(()=>sv(new DataView(b,-1,-1)));T(()=>sv(new DataView(b,8,1)));T(()=>sv(new DataView(b,8,0)));
T(()=>sv(Reflect.construct(DataView,[b,N('o',2),N('l',3)],nt())));T(()=>sv(Reflect.construct(DataView,[b,9],nt())));T(()=>sv(Reflect.construct(DataView,[b,1,9],nt())));T(()=>sv(Reflect.construct(DataView,[b,-1],nt())));T(()=>sv(Reflect.construct(DataView,[1],nt())));T(()=>sv(Reflect.construct(DataView,[b,1,-1],nt())));
T(()=>Reflect.construct(DataView,[b],nt(null,Array.prototype)) instanceof Array);
var de=()=>{var b=new ArrayBuffer(8);b.transfer();return b};T(()=>new DataView(de()));T(()=>new DataView(de(),N('o',1),N('l',1)));T(()=>new DataView(de(),-1));T(()=>new DataView(de(),0,-1));T(()=>new DataView(de(),0,99));
var rb=(n,m)=>new ArrayBuffer(n===undefined?8:n,{maxByteLength:m||16});
for(let to of [0,2,4,6,12,-1])for(let a of [[],[2],[2,2],[2,3],[4],[0,8]]){L.push(to,'['+a+']');T(()=>{var b=rb(),r=Reflect.construct(DataView,[b,...a],nt(()=>to<0?b.transfer():b.resize(to)));return [sv(r)]});T(()=>{var b=rb();return sv(new DataView(b,N('o',()=>{to<0?b.transfer():b.resize(to);return a[0]||0}),a[1]))});T(()=>{var b=rb();return sv(new DataView(b,a[0],N('l',()=>{to<0?b.transfer():b.resize(to);return a[1]===undefined?1:a[1]})))})}"#,
    r#"var M=['Int8','Uint8','Int16','Uint16','Int32','Uint32','Float16','Float32','Float64'];
var dv=(...a)=>{var b=new Uint8Array([1,2,3,4,5,6,7,8,0x80,0x81,0x82,0x83,0x84,0x85,0x86,0x87]).buffer;return new DataView(b,...a)};
function nt(f,P){var t=function(){}.bind();Object.defineProperty(t,'prototype',{get(){L.push('proto');f&&f();return P||DataView.prototype}});return t}
function sv(r){return r instanceof DataView?'DV('+r.byteOffset+','+r.byteLength+')':r}
var b=new ArrayBuffer(8),rb=()=>new ArrayBuffer(8,{maxByteLength:16});for(let v of [-1.5,'-1.5',' 9.7 ',9.7,N('n',-1.5),N('n',9.7),[9],true,-1e21,1e21,8.5]){T(()=>sv(new DataView(b,v)));T(()=>sv(new DataView(b,1,v)))}
T(()=>Map.prototype.get.call(Object.setPrototypeOf(new DataView(b),null)));T(()=>Map.prototype.get.call(Object.setPrototypeOf(new DataView(rb()),null)));T(()=>Map.prototype.get.call(Object.setPrototypeOf(new ArrayBuffer(1),null)));T(()=>JSON.stringify([new DataView(b),b]));T(()=>Object.prototype.toString.call(Object.setPrototypeOf(new DataView(b),null)));T(()=>Object.freeze(new DataView(b)) instanceof DataView);
T(()=>new Uint8Array(new DataView(b)));T(()=>new Uint8Array(2).set(new DataView(b)));T(()=>new DataView(new DataView(b)));T(()=>Object.assign(new DataView(b),{a:1}).a);
var g=Object.getOwnPropertyDescriptor(DataView.prototype,'byteLength').get;T(()=>g.name);T(()=>new DataView(b,0,undefined).byteLength);
T(()=>{var x=rb(),v=new DataView(x);x.resize(12);return [v.byteLength,v.getInt8(11)]});T(()=>{var x=rb(),v=new DataView(x,8);x.resize(4);try{v.byteLength}catch(e){L.push(e.name)};x.resize(12);return v.byteLength});"#,
];

/// Every kind at every place, in both orders, and what the methods refuse.
const USE: &[&str] = &[
    r#"var M=['Int8','Uint8','Int16','Uint16','Int32','Uint32','Float16','Float32','Float64'];
var dv=(...a)=>{var b=new Uint8Array([1,2,3,4,5,6,7,8,0x80,0x81,0x82,0x83,0x84,0x85,0x86,0x87]).buffer;return new DataView(b,...a)};
function nt(f,P){var t=function(){}.bind();Object.defineProperty(t,'prototype',{get(){L.push('proto');f&&f();return P||DataView.prototype}});return t}
function sv(r){return r instanceof DataView?'DV('+r.byteOffset+','+r.byteLength+')':r}
for(let v of [dv(),dv(1),dv(3,5)])for(let m of M){let r=[];for(let i of [0,1,3])for(let le of [undefined,true,false,'',1]){try{r.push(v['get'+m](i,le))}catch(e){r.push(e.name)}}print(m,r.join())}
for(let m of M){let v=dv();for(let x of [1,-1,300,70000,-1.5,1e10,NaN,Infinity,'7',null,undefined,true,-0,65504.1,2**-25])for(let le of [undefined,true]){v['set'+m](1,x,le);L.push(show(new Uint8Array(v.buffer)));v['set'+m](8,0)}print(m,L.join(' '));L=[]}
for(let m of M)for(let g of ['get','set']){let f=DataView.prototype[g+m];T(()=>f.call(dv()));T(()=>f.call({}));T(()=>f.call());T(()=>f.call(new Uint8Array(8),0));T(()=>f.call(dv(),-1));T(()=>f.call(dv(),16));T(()=>f.call(dv(),N('i',15),N('v',1)));T(()=>f.call(dv(),N('i',-1),N('v',1),N('le',1)));T(()=>f.call(dv(),N('i',9e15),N('v',1)));T(()=>f.call(dv(),Infinity,N('v',1)));T(()=>f.call(dv(),2**53,N('v',1)));T(()=>f.call(dv(),N('i',8),N('v',5),N('le',1)));T(()=>f.call(dv(),Symbol()));T(()=>f.call(dv(),0,Symbol()));T(()=>f.call(dv(),'1',{}));T(()=>f.call(dv(),1.9,1))}"#,
];

/// Buffers that change before a method, and while it converts its arguments.
const MIDWAY: &[&str] = &[
    r#"var M=['Int8','Uint8','Int16','Uint16','Int32','Uint32','Float16','Float32','Float64'];
var dv=(...a)=>{var b=new Uint8Array([1,2,3,4,5,6,7,8,0x80,0x81,0x82,0x83,0x84,0x85,0x86,0x87]).buffer;return new DataView(b,...a)};
function nt(f,P){var t=function(){}.bind();Object.defineProperty(t,'prototype',{get(){L.push('proto');f&&f();return P||DataView.prototype}});return t}
function sv(r){return r instanceof DataView?'DV('+r.byteOffset+','+r.byteLength+')':r}
var rb=(n,m)=>new ArrayBuffer(n===undefined?8:n,{maxByteLength:m||16});
for(let to of [0,2,4,6,12,-1])for(let a of [[],[2],[2,2],[2,3],[0,8]]){let mk=()=>{var b=rb(),v=new DataView(b,...a);return [b,v,()=>to<0?b.transfer():b.resize(to)]};print(to,'['+a+']');
T(()=>{var [b,v,c]=mk();c();return v.byteLength});T(()=>{var [b,v,c]=mk();c();return v.byteOffset});T(()=>{var [b,v,c]=mk();c();return v.buffer===b});T(()=>{var [b,v,c]=mk();c();return v.getInt8(1)});T(()=>{var [b,v,c]=mk();c();return v.getInt16(3)});T(()=>{var [b,v,c]=mk();c();return v.setInt8(N('i',1),N('v',1))});
T(()=>{var [b,v,c]=mk();return v.getInt8(N('i',()=>{c();return 1}))});T(()=>{var [b,v,c]=mk();return v.getInt8(N('i',()=>{c();return -1}))});T(()=>{var [b,v,c]=mk();return v.getInt16(N('i',()=>{c();return 20}))});T(()=>{var [b,v,c]=mk();v.setInt8(N('i',1),N('v',()=>{c();return 5}));return to<0?0:new Uint8Array(b)});T(()=>{var [b,v,c]=mk();v.setInt16(0,N('v',()=>{c();b.resize(8);return 5}));return new Uint8Array(b)})}
for(let g of ['buffer','byteLength','byteOffset']){let f=Object.getOwnPropertyDescriptor(DataView.prototype,g).get;T(()=>f.call({}));T(()=>f.call());T(()=>f.call(new Uint8Array(1)));T(()=>f.call(DataView.prototype))}
class S extends DataView{};var s=new S(new ArrayBuffer(4),1);T(()=>s.byteLength);T(()=>s instanceof S);T(()=>JSON.stringify(s));s[0]=5;T(()=>[s[0],Object.keys(s)]);T(()=>String(s));T(()=>Map.prototype.get.call(s));"#,
];

fn check(list: &str, programs: &[&str]) {
    as_chrome(list, programs.iter().map(|p| format!("{PRELUDE}{p}")).collect());
}

#[test]
fn the_objects_are_chromes() {
    check("DATAVIEW_SHAPE", SHAPE);
}

#[test]
fn the_constructor_answers_as_chromes_does() {
    check("DATAVIEW_MAKE", MAKE);
}

/// Whether two `DATAVIEW_USE` outputs agree: every line and byte identical, except that `NumericToRawBytes` permits
/// any IEEE-754 NaN bit pattern when writing NaN (V8 leaks its internal `kUndefinedNan` payload for `undefined`,
/// whereas SG writes canonical quiet NaN).
fn same_or_nan_bytes(want: &str, got: &str) -> bool {
    let bytes_of = |token: &str| -> Option<Vec<u8>> {
        let inner = token.strip_prefix("Uint8Array[")?.strip_suffix("]@0/16")?;
        inner.split(',').map(|s| s.parse::<u8>().ok()).collect()
    };
    let is_nan_bytes = |slice: &[u8], little: bool| -> bool {
        let mut buf = [0u8; 8];
        buf[..slice.len()].copy_from_slice(slice);
        if !little {
            buf[..slice.len()].reverse();
        }
        match slice.len() {
            2 => {
                let bits = u16::from_le_bytes([buf[0], buf[1]]);
                (bits & 0x7c00) == 0x7c00 && (bits & 0x03ff) != 0
            }
            4 => f32::from_bits(u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]])).is_nan(),
            8 => f64::from_bits(u64::from_le_bytes(buf)).is_nan(),
            _ => false,
        }
    };
    let (wl, gl): (Vec<&str>, Vec<&str>) = (want.lines().collect(), got.lines().collect());
    wl.len() == gl.len()
        && wl.iter().zip(gl).all(|(a, b)| {
            if *a == b {
                return true;
            }
            let width = match a.split_whitespace().next() {
                Some("Float16") => 2,
                Some("Float32") => 4,
                Some("Float64") => 8,
                _ => return false,
            };
            let (ta, tb): (Vec<&str>, Vec<&str>) = (a.split_whitespace().collect(), b.split_whitespace().collect());
            ta.len() == tb.len()
                && ta.iter().enumerate().zip(tb).all(|((i, wa), wb)| {
                    if *wa == wb {
                        return true;
                    }
                    if i == 0 {
                        return false;
                    }
                    let (Some(ba), Some(bb)) = (bytes_of(wa), bytes_of(wb)) else { return false };
                    let little = i % 2 == 0;
                    ba.len() == 16
                        && bb.len() == 16
                        && ba[0] == bb[0]
                        && ba[1 + width..] == bb[1 + width..]
                        && is_nan_bytes(&ba[1..1 + width], little)
                        && is_nan_bytes(&bb[1..1 + width], little)
                })
        })
}

#[test]
fn numbers_are_read_and_written_as_in_chrome() {
    against_chrome("DATAVIEW_USE", USE.iter().map(|p| format!("{PRELUDE}{p}")).collect(), same_or_nan_bytes);
}

#[test]
fn what_changes_midway_is_seen_as_in_chrome() {
    check("DATAVIEW_MIDWAY", MIDWAY);
}
