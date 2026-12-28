const values = [-1.001,-0,0.004,1,1.2,1.23,10,11,12,13,21,22,23,100,101,111,112,113,1000,1e20];
for (const trailingZeroDisplay of ['auto','stripIfInteger']) {
  for (const digits of [{minimumFractionDigits:2,maximumFractionDigits:2},{minimumSignificantDigits:3,maximumSignificantDigits:3}]) {
    const options = {...digits,trailingZeroDisplay};
    const p = new Intl.PluralRules('en',options);
    const o = new Intl.PluralRules('en',{...options,type:'ordinal'});
    print(p.resolvedOptions().trailingZeroDisplay);
    print(values.map(x=>p.select(x)).join(' '));
    print(values.map(x=>o.select(x)).join(' '));
    for (const style of [{},{style:'currency',currency:'USD',currencyDisplay:'name'},{notation:'scientific'},{notation:'compact'}]) {
      const n = new Intl.NumberFormat('en-US',{...options,...style});
      print(n.resolvedOptions().trailingZeroDisplay);
      print(values.map(x=>n.format(x)).join('|'));
      print(n.formatRange(1,1.2),JSON.stringify(n.formatToParts(1)));
    }
  }
}
