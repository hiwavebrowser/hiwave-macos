const values = [-999.5,-2.5,-1.51,-1.5,-1.2,-0.5,-0.001,-0,0,0.001,0.5,1.2,1.5,1.51,2.5,999.5];
for (const roundingMode of ['halfExpand','ceil','floor','expand','trunc','halfCeil','halfFloor','halfTrunc','halfEven']) {
  const options = {roundingMode,maximumFractionDigits:0};
  const p = new Intl.PluralRules('en',options);
  const n = new Intl.NumberFormat('en-US',options);
  print(n.resolvedOptions().roundingMode,p.resolvedOptions().roundingMode);
  print(values.map(x=>n.format(x)).join(' '));
  print(values.map(x=>p.select(x)).join(' '));
  print(n.formatRange(-1.5,2.5),(-0.1).toLocaleString('en',options));
  for(const opts of [{maximumSignificantDigits:2},{style:'currency',currency:'USD'}, {notation:'scientific',maximumFractionDigits:1}]) {
    const d = new Intl.NumberFormat('en',{...opts,roundingMode});
    print(['-1.250','-0.005','0.005','1.25','2.555','9.99','12345.67'].map(x=>d.format(x)).join(' '));
  }
}
