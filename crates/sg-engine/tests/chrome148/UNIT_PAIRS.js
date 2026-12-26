const units=["acre", "bit", "byte", "celsius", "centimeter", "day", "degree", "fahrenheit", "fluid-ounce", "foot", "gallon", "gigabit", "gigabyte", "gram", "hectare", "hour", "inch", "kilobit", "kilobyte", "kilogram", "kilometer", "liter", "megabit", "megabyte", "meter", "microsecond", "mile", "mile-scandinavian", "milliliter", "millimeter", "millisecond", "minute", "month", "nanosecond", "ounce", "percent", "petabyte", "pound", "second", "stone", "terabit", "terabyte", "week", "yard", "year"];
for (let a of units) {
    let h = 2166136261;
    for (let b of units) for (let unitDisplay of ['short', 'narrow', 'long']) {
        let unit = a + '-per-' + b;
        let n = new Intl.NumberFormat('en', {style:'unit', unit, unitDisplay});
        let s = n.resolvedOptions().unit + ':' + n.format(1) + ',' + n.format(2) + ';';
        for (let i=0; i<s.length; ++i) h = Math.imul(h ^ s.charCodeAt(i), 16777619) >>> 0;
    }
    print(a, h.toString(16));
}
