const C=Intl.Collator;
function check(fn) {try {print(JSON.stringify(fn()))} catch(e){print(e.name,e.message)}}
print(C.name,C.length,Object.getOwnPropertyNames(C),Object.getOwnPropertyNames(C.prototype));
let desc=Object.getOwnPropertyDescriptor(C.prototype,'compare');
print(desc.get.name,desc.get.length,desc.enumerable,desc.configurable);
let c=C('en'), cmp=c.compare;
print(c instanceof C,Object.prototype.toString.call(c),cmp===c.compare,cmp.name,cmp.length,cmp.call(null,'a','b'));
check(()=>c.resolvedOptions());
check(()=>C.supportedLocalesOf(['en-us','en','EN']));
for (let sensitivity of ['variant','base','accent','case']) for (let caseFirst of ['false','upper','lower']) {
    for(let numeric of [false,true]) for(let ignorePunctuation of [false,true]) {
        let o={sensitivity,caseFirst,numeric,ignorePunctuation};
        let f=new C('en-US',o);
        let words=['a','A','á','Ä','Á','ä','á','ab','a-b','a b','ab2','ab10','z','🌊'];
        let result=words.slice().sort(f.compare);
        print(JSON.stringify(f.resolvedOptions()),JSON.stringify(result),f.compare('a','A'),f.compare('ä','a'),f.compare('01','1'),f.compare('x!','x'));
    }
}
let events=[];
let opts={};
for(let k of ['localeMatcher','usage','collation','numeric','caseFirst','sensitivity','ignorePunctuation']) Object.defineProperty(opts,k,{get(){events.push(k)}});
new C('en',opts); print(events);
let value=k=>({toString(){events.push(k);return k}});
events=[]; print(cmp(value('a'),value('b')),events);
check(()=>cmp(Symbol(),1));
check(()=>desc.get.call({}));
check(()=>C.prototype.resolvedOptions.call({}));
for(let opt of [null,{usage:'bad'},{localeMatcher:'bad'},{collation:'x'},{sensitivity:'bad'},{caseFirst:'bad'}]) check(()=>new C('en',opt));
class Child extends C {}
let child=new Child('en',{numeric:true});
print(child instanceof Child,child.compare('10','2'));
print('a'.localeCompare('b',['en']),'a'.localeCompare('b','en',{}),'10'.localeCompare('2','en',{numeric:true}));
