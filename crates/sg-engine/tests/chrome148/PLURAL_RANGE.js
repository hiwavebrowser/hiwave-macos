const P = Intl.PluralRules;
const range = P.prototype.selectRange;
print(typeof range,range.name,range.length);
for (let locale of ['en','en-US']) for (let type of ['cardinal','ordinal']) {
    let p = new P(locale,{type});
    let xs = [-Infinity,-1,-0,1,2,3,4,11,12,13,21,22,23,1.01,Infinity];
    let counts = {};
    for (let x of xs) for (let y of xs) {
        let key = p.selectRange(x,y);
        counts[key] = (counts[key] || 0) + 1;
    }
    print(locale,type,JSON.stringify(counts));
    let rounded = new P(locale,{type,maximumFractionDigits:0});
    print(rounded.selectRange(.92,1.01),rounded.selectRange(1,1));
}
const p = new P('en');
function test(f) {try {print(f())} catch(e){print(e.name,e.message)}}
for (let args of [[],[1],[undefined,1],[1,undefined],[NaN,NaN],[NaN,1],[1,NaN],['abc',1],[2,'abc'],[1n,2],[2,Symbol()],[null,false],['1','2']]) test(()=>p.selectRange(...args));
test(()=>range.call({},1,2));
test(()=>range.call(null));
let events=[];
let x={valueOf(){events.push('x');return NaN}}, y={valueOf(){events.push('y');return 1}};
test(()=>p.selectRange(x,undefined));
print(events);
test(()=>p.selectRange(x,y));
print(events);
test(()=>p.selectRange(y,x));
print(events);
test(()=>p.selectRange(x,{valueOf(){throw new Error('second')}}));
print(events);
