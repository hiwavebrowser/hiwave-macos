const inputs = ['-9.995','-1.025','-0.001','0','0.001','1.025','1.075','2.50','12.345','999.99','9007199254740993.025'];
for (const roundingIncrement of [1,2,5,10,20,25,50,100,200,250,500,1000,2000,2500,5000]) {
  const options = {roundingIncrement,minimumFractionDigits:2,maximumFractionDigits:2};
  const n = new Intl.NumberFormat('en', options);
  print(n.resolvedOptions().roundingIncrement,inputs.map(x=>n.format(x)).join('|'));
  const p = new Intl.PluralRules('en',{...options,trailingZeroDisplay:'stripIfInteger'});
  print(p.resolvedOptions().roundingIncrement,[0.99,1,1.01,1.02,1.2,1.5].map(x=>p.select(x)).join('|'));
}
for (const roundingMode of ['halfExpand','ceil','floor','expand','trunc','halfCeil','halfFloor','halfTrunc','halfEven']) {
  const n = new Intl.NumberFormat('en-US',{style:'currency',currency:'USD',roundingIncrement:5,roundingMode});
  print(roundingMode,inputs.map(x=>n.format(x)).join('|'));
  print(n.formatRange(1.02,1.08),JSON.stringify(n.formatToParts(1.075)));
}
for(const C of [Intl.NumberFormat,Intl.PluralRules]) {
  for(const opts of [{},{maximumFractionDigits:2},{minimumFractionDigits:2},{maximumSignificantDigits:3},{notation:'compact'},{roundingPriority:'morePrecision'}]) {
    try { new C('en',{...opts,roundingIncrement:5}); } catch(e) { print(String(e)); }
  }
}
