const C = Intl.ListFormat;
function show(g) { try { print(JSON.stringify(g())); } catch(e) { print(e.name, e.message); } }
print(Object.getOwnPropertyNames(C), Object.getOwnPropertyNames(C.prototype));
for (let x of [C, C.supportedLocalesOf, C.prototype.format, C.prototype.formatToParts, C.prototype.resolvedOptions]) print(x.name,x.length);
show(()=>C.supportedLocalesOf(['EN','en-US','en']));
for (let type of ['conjunction','disjunction','unit']) for (let style of ['long','short','narrow']) {
    let f = new C('en',{type, style});
    show(()=>f.resolvedOptions());
    for (let items of [undefined,[],[''],['a'],['a','b'],['a','b','c'],['a','b','c','d'],['','b',''],['a','','b'],['','',''],'🌊ab']) {
        print(JSON.stringify([f.format(items),f.formatToParts(items)]));
    }
}
let f = new C('en-US');
show(()=>f.resolvedOptions());
show(()=>Object.prototype.toString.call(f));
show(()=>f.format(new Set(['a','b','c'])));
show(()=>C('en'));
for (let o of [null,1,'x',false,{type:'bad'},{style:'bad'},{localeMatcher:'bad'}]) show(()=>new C('en',o));
for (let x of [null,12,{},[1],['a',undefined],[true],[{}]]) show(()=>f.format(x));
for (let k of ['resolvedOptions','format','formatToParts']) show(()=>C.prototype[k].call({}));
let events=[];
show(()=>new C('en',{get type(){events.push('type')},get style(){events.push('style')},get localeMatcher(){events.push('match')}}).resolvedOptions());
function* bad(){try{yield 'a';yield 42;}finally{events.push('closed')}}
show(()=>f.formatToParts(bad()));
print(events);
class Lists extends C {}
let child = new Lists('en');
print(child instanceof Lists, child.format(['x','y']));
