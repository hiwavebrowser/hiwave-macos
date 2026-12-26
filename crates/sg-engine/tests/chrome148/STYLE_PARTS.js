for (let o of [
    {style:'currency', currency:'usd', currencyDisplay:'name', currencySign:'accounting'},
    {style:'currency', currency:'GBP', currencyDisplay:'name', notation:'compact', compactDisplay:'long'},
    {style:'currency', currency:'JPY', currencyDisplay:'name'},
    {style:'unit', unit:'mile-per-hour'},
    {style:'unit', unit:'foot-per-second', unitDisplay:'long', maximumFractionDigits:0},
    {style:'unit', unit:'meter-per-minute', unitDisplay:'narrow'},
    {style:'unit', unit:'percent-per-day'}
]) {
    let n = new Intl.NumberFormat('en',o);
    print(JSON.stringify(n.resolvedOptions()));
    for (let x of [-1, 1.2, 1000, NaN, Infinity]) print(n.format(x),JSON.stringify(n.formatToParts(x)));
    print((1n).toLocaleString('en',o));
}
for (let currency of ['TRY','AFN','JPY','USD','XXX']) {
    for (let maximumFractionDigits of [0,1,2]) {
        let n = new Intl.NumberFormat('en', {style:'currency',currency,currencyDisplay:'name',currencySign:'accounting',maximumFractionDigits});
        print(currency,maximumFractionDigits,n.format(-1),n.format(1.2),n.format(2));
    }
}
