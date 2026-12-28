const D = Intl.DisplayNames;
function show(f) {
  try { print(JSON.stringify(f())); } catch(e) { print(String(e)); }
}
print(D.length, D.name, D.of, Object.getOwnPropertyNames(D.prototype), D.prototype.of.length);
show(() => D.supportedLocalesOf(['en-US','en']));
show(() => D());
show(() => D.prototype.of.call({},'US'));
show(() => D.prototype.resolvedOptions.call({}));
for (const options of [undefined,null,1,{}, {type:'other'}, {type:'region',languageDisplay:'other'}])
  show(() => new D('en',options));
const options = new Proxy({type:'region'}, {get(target,key){ print(key); return target[key]; }});
show(() => new D('en-US',options).resolvedOptions());
const samples = {
  region:'US GB DE 419 001 840 Us XX ZZ X 1a2',
  currency:'USD uSd AED EUR XxX DEM ZZZ 123',
  script:'Latn Hans Hant Arab Zyyy Zzzz latn Xxxx ABC',
  language:'en EN-us en-GB fr-CA es-419 zh-Hant zh-Hans-CN sr-Latn eng iw und aar ZZ en_US en-u-ca-gregory',
  calendar:'gregory GREGORY iso8601 islamic-civil ethiopic-amete-alem abc-a xxx',
  dateTimeField:'era year quarter month weekOfYear weekday day dayPeriod hour minute second timeZoneName week'
};
for (const type of Object.keys(samples)) {
  for (const style of ['long','short','narrow']) {
    for (const fallback of ['code','none']) {
      const languageDisplay = fallback === 'code' ? 'dialect' : 'standard';
      const d = new D('en',{type,style,fallback,languageDisplay});
      show(() => d.resolvedOptions());
      for (const code of samples[type].split(' ')) show(() => d.of(code));
    }
  }
}
