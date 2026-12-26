let C = Intl.NumberFormat, c = {style:'currency',currency:'USD'}, u = {style:'unit',unit:'meter'};
for(let key of ['formatRange','formatRangeToParts']) print(C.prototype[key].name, C.prototype[key].length);
for(let o of [{},{signDisplay:'always'},{signDisplay:'never'},{maximumFractionDigits:0},{style:'percent'},
    c,{...c,currencyDisplay:'code'},{...c,currencyDisplay:'name',maximumFractionDigits:0},
    {...c,currencySign:'accounting'},{...c,currency:'CAD'},
    u,{...u,unitDisplay:'long'},{...u,unitDisplay:'narrow'},{...u,unit:'mile-per-hour',unitDisplay:'long'},
    {notation:'scientific'},{notation:'engineering'},{notation:'compact'},{notation:'compact',compactDisplay:'long'},
    {...c,notation:'compact'},{style:'percent',notation:'compact'},{...u,unit:'percent'}]) {
    let f=new C('en',o);
    print(JSON.stringify(o));
    for(let a of [[1,2],[2,1],[1,1],[1,-1],[-2,-1],[-1,-1],[-1,1],[-0,0],[1,1.0001],[1234,5678],[1000,2000],[-1000,-2000],[Infinity,Infinity],[1,Infinity]]) {
        let s=f.formatRange(...a), parts=f.formatRangeToParts(...a);
        if(s!==parts.map(p=>p.value).join('')) throw new Error('text');
        print(s,parts.map(p=>p.source.slice(0,2)+p.type).join(','));
    }
}
let f = new C('en-US');
for(let method of ['formatRange','formatRangeToParts']) {
    const check = (fn)=>{try{print(JSON.stringify(fn()))}catch(e){print(e.name,e.message)}}
    for(let args of [[],[1],[undefined,1],[NaN,1],[1,'bad'],[Symbol(),1],[1n,3n],['9007199254740993',9007199254740995n],[null,false]]) check(()=>f[method](...args));
    check(()=>f[method].call({},1,2));
    let events=[], x={valueOf(){events.push('x');return 1}}, y={valueOf(){events.push('y');return 2}};
    check(()=>f[method](x,undefined)); print(JSON.stringify(events));
    check(()=>f[method](x,y)); print(JSON.stringify(events));
    check(()=>f[method](NaN,{valueOf(){throw new Error('end')}}));
}
