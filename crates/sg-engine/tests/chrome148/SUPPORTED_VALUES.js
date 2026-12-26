let values = Intl.supportedValuesOf;
print(values.name, values.length, Object.keys(Intl).length);
for (let key of ['calendar','collation','currency','numberingSystem','timeZone','unit']) {
    let list = values(key);
    print(key, Array.isArray(list), list.length, list.join(' '));
    list[0] = 'changed';
    list.length = 1;
    print(values(key)[0]);
}
let calls = 0;
print(values({toString(){calls++; return 'unit'}}).length, calls);
for (let key of ['units','Currency','',null,undefined,42,Symbol()]) {
    try { values(key); } catch (e) { print(e.name, JSON.stringify(e.message)); }
}
try { values({toString(){throw 17}}); } catch(e) { print(e); }
