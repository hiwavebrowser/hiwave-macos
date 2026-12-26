let az = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ';
for (let a of az) {
    let h = 2166136261;
    for (let b of az) for (let c of az) {
        let n = new Intl.NumberFormat('en', {style:'currency', currency:a+b+c, currencyDisplay:'name', maximumFractionDigits:0});
        let s = n.format(1) + ',' + n.format(2) + ';';
        for (let i=0; i<s.length; ++i) h = Math.imul(h ^ s.charCodeAt(i), 16777619) >>> 0;
    }
    print(a, h.toString(16));
}
