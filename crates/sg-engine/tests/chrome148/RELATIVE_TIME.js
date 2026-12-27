const C=Intl.RelativeTimeFormat;
function check(fn){try{print(JSON.stringify(fn()))}catch(e){print(e.name,e.message)}}
print(C.name,C.length,Object.getOwnPropertyNames(C),Object.getOwnPropertyNames(C.prototype));
for(let k of ['format','formatToParts','resolvedOptions']) print(C.prototype[k].name,C.prototype[k].length);
check(()=>C.supportedLocalesOf(['en-US','en']));
for(let style of ['long','short','narrow']) for(let numeric of ['always','auto']){
    let r=new C('en',{style,numeric});
    check(()=>r.resolvedOptions());
    for(let u of ['second','minute','hour','day','week','month','quarter','year']){
        print(u,[-2,-1,-0,0,1,2,1.0001,1.0005,1.0025,2.6755].map(x=>r.format(x,u)).join('|'));
        print(JSON.stringify(r.formatToParts(-1,u+'s')),JSON.stringify(r.formatToParts(0,u)));
    }
    print(JSON.stringify(r.formatToParts(-1234.5,'days')),JSON.stringify(r.formatToParts(1.3,'quarters')));
}
let f=new C('en-US',{numeric:'auto'});
print(Object.prototype.toString.call(f));
for(let x of [.00499,.005,.99499,.995,1.005,1.00501])print(f.format(x,'day'),f.format(-x,'days'));
check(()=>C('en'));
for(let o of [null,{style:'bad'},{numeric:'bad'},{numberingSystem:'x'},{localeMatcher:'bad'}])check(()=>new C('en',o));
for(let k of ['format','formatToParts']){
    check(()=>C.prototype[k].call({},1,'day'));
    for(let a of [[],[1],[Infinity,'bad'],[NaN,'day'],[1,'DAY'],[1n,'day'],[1,Symbol()]])check(()=>f[k](...a));
}
let events=[];
let opts={};
for(let k of ['localeMatcher','numberingSystem','style','numeric'])Object.defineProperty(opts,k,{get(){events.push(k)}});
new C('en',opts);
check(()=>f.format({valueOf(){events.push('number');return NaN}},{toString(){events.push('unit');return 'day'}}));
print(events);
class Relative extends C {}
let child=new Relative('en');
print(child instanceof Relative,child.format(1,'hour'));
