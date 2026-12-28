//! `Intl`, and the numbers' `toLocaleString`. In English, which is all there is.
use super::string::English;
use super::*;

/// `s` prints what a format was told and what it makes of some numbers.
const FORMATS: &str = "function s(o) { var n = new Intl.NumberFormat('en', o); print([0, -0, 1, 9.99, -5.55, 1234.5678, 0.000123456, 0.0005, 99.95, 999.5, 1049, 1050, 9999, 12345, 999499, 999500, 1e6, 1.25e9, 1e15, 1e16, 1e21, NaN, -Infinity].map((x) => n.format(x)).join(' ')); print(JSON.stringify(n.resolvedOptions())); }\n";

/// How a format writes numbers, for each option by itself and some together.
const NUMBER_FORMAT: &[&str] = &[
    "s(); s({}); s({style: 'percent'}); s({notation: 'compact'}); s({notation: 'compact', compactDisplay: 'long'}); s({compactDisplay: 'long'});",
    "s({minimumFractionDigits: 2}); s({minimumFractionDigits: 5}); s({maximumFractionDigits: 0}); s({maximumFractionDigits: 1}); s({minimumFractionDigits: 2, maximumFractionDigits: 2}); s({minimumFractionDigits: 20}); s({minimumFractionDigits: 100}); s({maximumFractionDigits: 100});",
    "s({maximumSignificantDigits: 1}); s({maximumSignificantDigits: 3}); s({minimumSignificantDigits: 3}); s({minimumSignificantDigits: 3, maximumSignificantDigits: 4}); s({minimumSignificantDigits: 21}); s({minimumSignificantDigits: 2, maximumFractionDigits: 1});",
    "s({minimumIntegerDigits: 3}); s({minimumIntegerDigits: 5}); s({minimumIntegerDigits: 21}); s({minimumIntegerDigits: 4, useGrouping: 'min2'}); s({minimumIntegerDigits: 5, useGrouping: 'min2'}); s({minimumIntegerDigits: 3, notation: 'compact'});",
    "s({style: 'percent', minimumFractionDigits: 1}); s({style: 'percent', maximumFractionDigits: 2}); s({style: 'percent', maximumSignificantDigits: 2}); s({style: 'percent', notation: 'compact'}); s({style: 'percent', notation: 'compact', compactDisplay: 'long'}); s({style: 'percent', notation: 'compact', minimumFractionDigits: 2});",
    "s({notation: 'compact', minimumFractionDigits: 2}); s({notation: 'compact', maximumFractionDigits: 0}); s({notation: 'compact', maximumFractionDigits: 1}); s({notation: 'compact', maximumSignificantDigits: 1}); s({notation: 'compact', maximumSignificantDigits: 3}); s({notation: 'compact', minimumSignificantDigits: 4});",
    "[true, false, 'always', 'auto', 'min2', 'true', 'false', undefined, '', null, 0, 'x'].forEach((g) => { print(q(g)); t(() => s({useGrouping: g})); t(() => s({useGrouping: g, notation: 'compact'})); });",
    "['auto', 'never', 'always', 'exceptZero', 'negative'].forEach((g) => { s({signDisplay: g}); s({signDisplay: g, maximumFractionDigits: 0}); s({signDisplay: g, notation: 'compact', style: 'percent'}); });",
    "s({currency: 'USD', currencyDisplay: 'name', currencySign: 'accounting', unitDisplay: 'long', localeMatcher: 'lookup', numberingSystem: 'latn', roundingIncrement: 1, roundingMode: 'halfExpand', roundingPriority: 'auto', trailingZeroDisplay: 'auto'}); s(5); s('abc'); s([]);",
    "[{}, {notation: 'compact'}, {notation: 'compact', compactDisplay: 'long'}, {style: 'percent', notation: 'compact'}, {style: 'percent', notation: 'compact', compactDisplay: 'long'}, {style: 'percent', signDisplay: 'always', minimumFractionDigits: 1}, {minimumIntegerDigits: 5}, {signDisplay: 'exceptZero', maximumFractionDigits: 0}].forEach((o) => { var n = new Intl.NumberFormat('en', o); [-1234567.891, 0.5, -0.4, NaN, -Infinity, 12345n, '1e3'].forEach((x) => print(q(n.formatToParts(x)))); });",
];

/// Numbers of a currency or a unit, and in scientific notation.
const NUMBER_FORMAT_STYLES: &[&str] = &[
    "['USD', 'CHF', 'jpy', 'KWD', 'xof', 'CLF', 'xxx', 'QQQ'].forEach((c) => ['symbol', 'code', 'narrowSymbol'].forEach((d) => s({style: 'currency', currency: c, currencyDisplay: d})));",
    "var u = (o) => s(Object.assign({style: 'currency', currency: 'USD'}, o)); u({currencySign: 'accounting'}); u({currencySign: 'accounting', currency: 'CHF'}); ['always', 'exceptZero', 'never', 'negative'].forEach((d) => { u({signDisplay: d}); u({signDisplay: d, currencySign: 'accounting'}); }); u({maximumFractionDigits: 0}); u({minimumFractionDigits: 0}); u({minimumFractionDigits: 3}); u({maximumFractionDigits: 1}); u({minimumFractionDigits: 1, currency: 'JPY'}); u({maximumSignificantDigits: 3}); u({minimumIntegerDigits: 5}); u({useGrouping: false}); u({currencyDisplay: 'symbol', unitDisplay: 'long'});",
    "var u = (o) => s(Object.assign({style: 'currency', currency: 'USD', notation: 'compact'}, o)); u({}); u({currency: 'CHF'}); u({currency: 'JPY'}); u({compactDisplay: 'long'}); u({compactDisplay: 'long', currency: 'EUR', currencyDisplay: 'code'}); u({currencySign: 'accounting'}); u({currencySign: 'accounting', compactDisplay: 'long', signDisplay: 'always'}); u({minimumFractionDigits: 2}); u({maximumFractionDigits: 1}); u({maximumFractionDigits: 0}); u({maximumSignificantDigits: 1});",
    "['scientific', 'engineering'].forEach((n) => { var u = (o) => s(Object.assign({notation: n}, o)); u({}); u({maximumFractionDigits: 0}); u({maximumFractionDigits: 1}); u({minimumFractionDigits: 5}); u({maximumSignificantDigits: 1}); u({maximumSignificantDigits: 2}); u({minimumSignificantDigits: 5}); u({minimumIntegerDigits: 2}); u({minimumIntegerDigits: 3}); u({minimumIntegerDigits: 5}); u({style: 'percent'}); u({style: 'percent', maximumFractionDigits: 2}); u({style: 'currency', currency: 'USD'}); u({style: 'currency', currency: 'CHF', currencySign: 'accounting'}); u({signDisplay: 'always'}); u({signDisplay: 'exceptZero'}); u({useGrouping: true}); u({useGrouping: false}); u({compactDisplay: 'long'}); u({style: 'unit', unit: 'bit'}); u({style: 'unit', unit: 'day', unitDisplay: 'long'}); });",
    "['short', 'narrow', 'long'].forEach((d) => { var u = (o) => s(Object.assign({style: 'unit', unitDisplay: d}, o)); ['day', 'celsius', 'percent', 'mile-scandinavian'].forEach((x) => u({unit: x})); u({unit: 'week', notation: 'compact'}); u({unit: 'week', notation: 'compact', compactDisplay: 'long'}); u({unit: 'month', maximumFractionDigits: 0, signDisplay: 'always'}); u({unit: 'year', minimumFractionDigits: 1}); u({unit: 'foot', maximumSignificantDigits: 1, currency: 'USD'}); });",
    "var F = (o) => [1, 2].map((x) => new Intl.NumberFormat('en', o).format(x)).join(); ['acre', 'bit', 'byte', 'celsius', 'centimeter', 'day', 'degree', 'fahrenheit', 'fluid-ounce', 'foot', 'gallon', 'gigabit', 'gigabyte', 'gram', 'hectare', 'hour', 'inch', 'kilobit', 'kilobyte', 'kilogram', 'kilometer', 'liter', 'megabit', 'megabyte', 'meter', 'microsecond', 'mile', 'mile-scandinavian', 'milliliter', 'millimeter', 'millisecond', 'minute', 'month', 'nanosecond', 'ounce', 'percent', 'petabyte', 'pound', 'second', 'stone', 'terabit', 'terabyte', 'week', 'yard', 'year'].forEach((u) => print(u, ['short', 'narrow', 'long'].map((d) => F({style: 'unit', unit: u, unitDisplay: d})).join('; ')));",
    "[{style: 'currency', currency: 'USD'}, {style: 'currency', currency: 'CHF', currencySign: 'accounting'}, {style: 'currency', currency: 'USD', currencySign: 'accounting', signDisplay: 'always', notation: 'compact'}, {notation: 'scientific'}, {notation: 'engineering', style: 'percent'}, {notation: 'scientific', style: 'currency', currency: 'SEK'}, {notation: 'scientific', style: 'unit', unit: 'bit'}, {style: 'unit', unit: 'day', unitDisplay: 'long'}, {style: 'unit', unit: 'celsius'}, {style: 'unit', unit: 'kilobyte', notation: 'compact'}, {style: 'unit', unit: 'kilobyte', notation: 'compact', compactDisplay: 'long', unitDisplay: 'long'}, {style: 'unit', unit: 'percent', unitDisplay: 'long'}].forEach((o) => { var n = new Intl.NumberFormat('en', o); [-1234567.891, 1, -0.004, NaN, -Infinity, 12345n].forEach((x) => print(q(n.formatToParts(x)))); });",
    "var N = (o) => { t(() => new Intl.NumberFormat('en', o).format(5)); t(() => (5).toLocaleString('en', o)); t(() => (5n).toLocaleString('en', o)); }; [{style: 'unit'}, {style: 'unit', unit: 'x'}, {unit: 'x'}, {unit: 'day'}, {unit: ''}, {unit: null}, {unit: 'BIT'}, {unit: 'bit-per'}, {unit: 'per-bit'}, {unit: 'bit-per-x'}, {unit: 'bit-per-bit'}, {unit: 'mile-scandinavian-per-hour'}, {unit: 'bit-per-bit-per-bit'}, {unit: 'bit per bit'}, {unit: '-per-'}, {style: 'unit', unit: 'dag'}, {style: 'currency', unit: 'x'}, {style: 'unit', currency: 'x'}, {style: 'unit', unitDisplay: 'x'}, {style: 'unit', unit: 'day', unitDisplay: 'x'}, {style: 'currency', currency: 'USD', currencyDisplay: 'x'}].forEach(N);",
];

/// Every code of three letters as a currency: its symbols and its digits.
const CURRENCIES: &str = "var AZ = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ'; for (var a of AZ) { var h = 2166136261, add = (s) => { for (var i = 0; i < s.length; i++) h = Math.imul(h ^ s.charCodeAt(i), 16777619) >>> 0; }; for (var b of AZ) for (var c of AZ) for (var d of ['symbol', 'narrowSymbol']) add(new Intl.NumberFormat('en', {style: 'currency', currency: a + b + c, currencyDisplay: d}).format(-1.23456) + ';'); print(a, h.toString(16)); }";

/// Random numbers, written in many ways.
const NUMBER_FORMAT_MANY: &str = "var seed = SEED; function rnd(n) { seed = (Math.imul(seed, 1103515245) + 12345) >>> 0; return (seed >>> 8) % n; }
function number() { var d = '', n = 1 + rnd(18); while (n--) d += rnd(3) ? rnd(10) : rnd(2) ? 9 : 0; if (rnd(3)) d += '.' + (rnd(2) ? '9'.repeat(rnd(5)) : '') + rnd(100000); if (!rnd(4)) d += 'e' + (rnd(50) - 25); d = (rnd(3) ? '' : '-') + d; return rnd(2) ? +d : d; }
function pick(o, k, v) { if (!rnd(4)) o[k] = v; }
for (var i = 0; i < 100; i++) { var o = {}, a = rnd(9), b = rnd(6), c = 1 + rnd(9), d = rnd(6); pick(o, 'minimumFractionDigits', a); pick(o, 'maximumFractionDigits', a + b); if (!('minimumFractionDigits' in o) && !('maximumFractionDigits' in o)) { pick(o, 'minimumSignificantDigits', c); pick(o, 'maximumSignificantDigits', c + d); }
pick(o, 'style', 'percent'); pick(o, 'notation', 'compact'); pick(o, 'compactDisplay', 'long'); pick(o, 'minimumIntegerDigits', 1 + rnd(9)); pick(o, 'useGrouping', [true, false, 'min2', 'auto'][rnd(4)]); pick(o, 'signDisplay', ['never', 'always', 'exceptZero', 'negative'][rnd(4)]);
var n = new Intl.NumberFormat('en', o), r = []; for (var j = 0; j < 6; j++) { var x = number(); r.push(x + ' ' + n.format(x)); } print(JSON.stringify(o), r.join(' | ')); }";

/// What is taken for a number: texts keep all their digits.
const NUMBER_FORMAT_VALUES: &[&str] = &[
    "var n = new Intl.NumberFormat('en', {maximumFractionDigits: 40}), m = new Intl.NumberFormat('en', {maximumSignificantDigits: 3}); ['', '  ', '12', '  12.50  ', '-0', '-0.0', '+5', '1e3', '1E+3', '1e-2', '.5', '5.', '.', '0b101', '0o17', '0xff', '0x1e5', '-0xff', 'Infinity', '-Infinity', '+Infinity', 'infinity', '1_000', '1,000', '00012', '12abc', '1e', '\\n7\\t', '\\ufeff5\\u2003', '5\\u0000', '1n', '9007199254740993', '123456789012345678901234567890', '0.1234567890123456789012345', '123.456e2', '123456e-3', '1e-0', '--5', '+-5', '0e5', '0E-1000'].forEach((x) => t(() => x + ' ' + n.format(x) + ' ' + m.format(x)));",
    "var n = new Intl.NumberFormat('en', {maximumFractionDigits: 40}), m = new Intl.NumberFormat('en', {maximumSignificantDigits: 3}); ['1e400', '-1e400', '1e5000', '1e99999999999999999999', '1.7976931348623158e308', '1.79769313486231580000001e308', '1.7976931348623159e308', '1e-400', '-1e-400', '2e-324', '1' + '0'.repeat(308), '1' + '0'.repeat(309), '0'.repeat(400) + '7', '0.' + '0'.repeat(330) + '1'].forEach((x) => t(() => n.format(x) + ' ' + m.format(x)));",
    "var n = new Intl.NumberFormat('en'); [null, undefined, true, [], [5], {}, new Date(5), {valueOf() { return 10n; }}, {valueOf() { return '77.77777'; }}, {[Symbol.toPrimitive](h) { return h; }}, 12345678901234567890n, -5n, 0n, 1n << 200n, 5e-324, 1.7976931348623157e308, 1000000000000000.3, 0.1 + 0.2].forEach((v) => t(() => n.format(v))); print(n.format()); t(() => n.format(Symbol())); t(() => n.format({valueOf() { throw new RangeError('mine'); }})); t(() => n.formatToParts(Symbol()));",
];

/// The constructor and the methods: names, `this`, the order options are read in, and errors.
const NUMBER_FORMAT_SHAPE: &[&str] = &[
    "print(w(globalThis, 'Intl'), a(Intl, Symbol.toStringTag), Object.prototype.toString.call(Intl), Object.getOwnPropertyNames(Intl).join(' '), Object.getOwnPropertySymbols(Intl).length); print(w(Intl, 'NumberFormat'), Object.getOwnPropertyNames(Intl.NumberFormat).join(' '), w(Intl.NumberFormat, 'prototype'), Intl.NumberFormat.length, Intl.NumberFormat.name); var p = Intl.NumberFormat.prototype; print(Object.getOwnPropertyNames(p).join(' '), a(p, Symbol.toStringTag), Object.prototype.toString.call(p)); ['constructor', 'resolvedOptions', 'formatToParts'].forEach((k) => print(k, w(p, k), p[k].length, p[k].name)); var d = Object.getOwnPropertyDescriptor(p, 'format'); print(d.get.name, d.get.length, d.set, d.enumerable, d.configurable);",
    "var n = new Intl.NumberFormat('en'); print(n.format === n.format, q(n.format.name), n.format.length, 'prototype' in n.format, n.format !== new Intl.NumberFormat('en').format, Object.getOwnPropertyNames(n).length, Object.isExtensible(n), Intl.NumberFormat('en') instanceof Intl.NumberFormat, String(n)); var f = n.format; print(f(1234.5), [1, 1000, 1e6].map(n.format).join(' ')); class X extends Intl.NumberFormat { constructor() { super('en'); this.y = 1; } } var x = new X(); print(x instanceof X, x.format(1234), x.y); function P() {} P.prototype = {k: 1}; print(Object.getPrototypeOf(Reflect.construct(Intl.NumberFormat, ['en'], P)).k);",
    "var n = new Intl.NumberFormat('en'), g = Object.getOwnPropertyDescriptor(Intl.NumberFormat.prototype, 'format').get; [undefined, null, 5, 'x', {}, [1, 2], Object.create(n), Intl.NumberFormat.prototype].forEach((v) => { t(() => g.call(v)); t(() => n.resolvedOptions.call(v)); t(() => n.formatToParts.call(v, 1)); }); Object.setPrototypeOf(n, null); t(() => new Map([n]));",
    "function spy(v) { var o = {}, log = []; ['signDisplay', 'useGrouping', 'compactDisplay', 'trailingZeroDisplay', 'roundingPriority', 'roundingMode', 'roundingIncrement', 'maximumSignificantDigits', 'minimumSignificantDigits', 'maximumFractionDigits', 'minimumFractionDigits', 'minimumIntegerDigits', 'notation', 'unitDisplay', 'unit', 'currencySign', 'currencyDisplay', 'currency', 'style', 'numberingSystem', 'localeMatcher'].forEach((k) => Object.defineProperty(o, k, {get() { log.push(k); return k in v ? {valueOf() { log.push('= ' + k); return v[k]; }, toString() { log.push('= ' + k); return v[k]; }} : undefined; }})); return [o, log]; } [{}, {notation: 'compact', compactDisplay: 'long', useGrouping: 'auto', signDisplay: 'auto'}, {minimumIntegerDigits: 1, minimumFractionDigits: 1, maximumFractionDigits: 2, roundingIncrement: 1, roundingMode: 'halfExpand', roundingPriority: 'auto', trailingZeroDisplay: 'auto'}, {minimumFractionDigits: 200, minimumSignificantDigits: 1, maximumSignificantDigits: 2}, {localeMatcher: 'lookup', numberingSystem: 'latn', style: 'percent', currency: 'EUR', currencyDisplay: 'code', currencySign: 'standard', unitDisplay: 'long'}].forEach((v) => { var x = spy(v); new Intl.NumberFormat('en', x[0]); print(x[1].join(' ')); x = spy(v); (5).toLocaleString('en', x[0]); print(x[1].join(' ')); });",
    "var N = (o) => { t(() => new Intl.NumberFormat('en', o).format(5)); t(() => (5).toLocaleString('en', o)); t(() => (5n).toLocaleString('en', o)); }; [{style: 'x'}, {style: null}, {style: '\\u00e9\\ud800'}, {style: Symbol()}, {notation: 'x'}, {localeMatcher: 'x'}, {numberingSystem: 'x'}, {numberingSystem: ''}, {numberingSystem: 'abc-'}, {numberingSystem: '\\u00e9\\u00e9\\u00e9'}, {useGrouping: 'x'}, {signDisplay: 'x'}, {compactDisplay: 'x'}, {currency: 'x'}, {currency: ''}, {currency: 'us1'}, {style: 'currency', currency: 'usdx'}, {style: 'currency'}, {currencyDisplay: 'x'}, {currencySign: 'x'}, {unitDisplay: 'x'}, null].forEach(N);",
    "var N = (o) => t(() => new Intl.NumberFormat('en', o).format(1 / 3)); [{minimumIntegerDigits: 0}, {minimumIntegerDigits: 22}, {minimumFractionDigits: -1}, {minimumFractionDigits: NaN}, {minimumFractionDigits: 101}, {maximumFractionDigits: 101}, {maximumFractionDigits: '2'}, {minimumFractionDigits: 1.9, maximumFractionDigits: '3.7'}, {minimumFractionDigits: 100.5}, {minimumFractionDigits: 5, maximumFractionDigits: 2}, {minimumFractionDigits: 50, maximumFractionDigits: 20}, {minimumSignificantDigits: 0}, {maximumSignificantDigits: 22}, {minimumSignificantDigits: 5, maximumSignificantDigits: 3}, {roundingIncrement: 3}, {roundingIncrement: 0}, {roundingIncrement: 5001}, {roundingMode: 'x'}, {roundingPriority: 'x'}, {trailingZeroDisplay: 'x'}, {minimumFractionDigits: 5n}, {minimumFractionDigits: Symbol()}, {minimumFractionDigits: null}].forEach(N);",
    "var log = [], F = function () {}.bind(); Object.defineProperty(F, 'prototype', {get() { log.push('prototype'); return null; }}); Reflect.construct(Intl.NumberFormat, [{get length() { log.push('length'); return 1; }, get 0() { log.push('0'); return {toString() { log.push('text'); return 'en'; }}; }}, {get style() { log.push('style'); }}], F); print(log.join(' ')); t(() => Number.prototype.toLocaleString.call('5', 'xx-', null)); t(() => (5).toLocaleString('e', null)); t(() => BigInt.prototype.toLocaleString.call(5)); print(Number.prototype.toLocaleString.length, BigInt.prototype.toLocaleString.length, a(Number.prototype, 'toLocaleString'), a(BigInt.prototype, 'toLocaleString'));",
];

/// Which locales are taken for English, and which are errors.
const LOCALE_LISTS: &[&str] = &[
    "var N = (l) => t(() => new Intl.NumberFormat(l).resolvedOptions().locale); ['en', 'EN', 'eN', 'en-US', 'en-us', 'EN-us', ['en'], ['en-us', 'en'], ['en', 'de'], ['en', 'fr-FR', 'qqq'], ['en', 'abcde'], [, 'en'], {length: 1, 0: 'en'}, {length: 2, 1: 'en'}, [{toString() { return 'en'; }}], [new String('en')]].forEach(N);",
    "var N = (l) => t(() => new Intl.NumberFormat(l).resolvedOptions().locale); [null, '', 'e', 'E', 'en_US', 'de_DE', 'en US', 'root', 'abcd', 'abcdefghi', 'a1', '1a', '-en', 'a-b', 'i-klingon', 'x-foo', 'X-Foo', 'en\\u0131', '\\u00e9n', new String('en'), [5], [null], [undefined], [true], [Symbol()], [['en', 'x']], ['en', 5], ['en', 'x_y'], ['en', ''], ['en', 'a']].forEach(N); t(() => (5).toLocaleString('e')); t(() => (5n).toLocaleString(null));",
];

/// Without a locale from the program, on a host that has one.
const NUMBER_FORMAT_HERE: &[&str] = &[
    "print((1234.5).toLocaleString(), (-0).toLocaleString(), (1e21).toLocaleString(undefined), NaN.toLocaleString([]), (0.12345).toLocaleString({}, {style: 'percent'}), (123456789012345678901n).toLocaleString(), Object(5n).toLocaleString(), new Number(1e6).toLocaleString()); print([1234.5, 1e6, 'x', null, 7n, [1000]].toLocaleString()); print(new Intl.NumberFormat().resolvedOptions().locale, Intl.NumberFormat(5).format(1234), new Intl.NumberFormat(Symbol()).resolvedOptions().locale, new Intl.NumberFormat(undefined, {notation: 'compact'}).format(1234567)); t(() => [1].toLocaleString('e'));",
];

/// The plural rules: the form for many numbers, by the options, and how the constructor and the methods behave.
const PLURAL_RULES: &[&str] = &[
    "[{}, {type: 'ordinal'}, {type: 'cardinal', notation: 'standard'}, {notation: 'compact'}, {notation: 'compact', type: 'ordinal'}, {notation: 'compact', compactDisplay: 'long'}, {compactDisplay: 'long'}, {maximumFractionDigits: 0}, {maximumFractionDigits: 0, type: 'ordinal'}, {minimumFractionDigits: 1}, {minimumFractionDigits: 2, type: 'ordinal'}, {minimumFractionDigits: 1, notation: 'compact', type: 'ordinal'}, {minimumIntegerDigits: 3}, {maximumSignificantDigits: 1}, {maximumSignificantDigits: 2, type: 'ordinal'}, {minimumSignificantDigits: 2}, {minimumSignificantDigits: 3, type: 'ordinal', notation: 'compact'}, {style: 'percent'}].forEach((o) => { var r = new Intl.PluralRules('en', o); print(JSON.stringify(r.resolvedOptions())); print([0, -0, 1, 1.4, 1.5, 0.6, 2, 3, 4, -1, -1.2, -2, NaN, Infinity, -Infinity, 0.9999, 0.99951, 1.0001, 1.0005, 10, 11, 12, 13, 21, 22, 23, 24, 100, 101, 111, 112, 113, 121, 122, 1000, 1001, 1002, 1011, 21000, 21500, 1e6, 1000001, 999999, 1e21, 1e21 + 2e6, 1e300, 5e-324, '1', '1.0', ' 2 ', '', 'x', true, null, undefined, [3], {}, {valueOf() { return 1; }}].map((x) => r.select(x)[0]).join('')); });",
    "print(w(Intl, 'PluralRules'), Object.getOwnPropertyNames(Intl.PluralRules).join(' '), w(Intl.PluralRules, 'prototype'), Intl.PluralRules.length, Intl.PluralRules.name); var p = Intl.PluralRules.prototype; print(Object.getOwnPropertyNames(p).join(' '), a(p, Symbol.toStringTag), Object.prototype.toString.call(p)); ['constructor', 'resolvedOptions', 'select'].forEach((k) => print(k, w(p, k), p[k].length, p[k].name)); var r = new Intl.PluralRules('en-US'); print(Object.getOwnPropertyNames(r).length, String(r), r.select(1)); class X extends Intl.PluralRules { constructor() { super('en'); } } print(new X() instanceof X, new X().select(2)); function P() {} P.prototype = {k: 1}; print(Object.getPrototypeOf(Reflect.construct(Intl.PluralRules, ['en'], P)).k); t(() => r.select(5n)); t(() => r.select(Symbol())); t(() => r.select({valueOf() { throw new RangeError('mine'); }}));",
    "var r = new Intl.PluralRules('en'); [undefined, null, 5, 'x', {}, [1, 2], Object.create(r), Intl.PluralRules.prototype, new Intl.NumberFormat('en')].forEach((v) => { t(() => r.select.call(v, 1)); t(() => r.resolvedOptions.call(v)); }); t(() => Intl.PluralRules('en')); t(() => Intl.PluralRules.call(r, 'xx-')); t(() => new Intl.PluralRules('e')); t(() => new Intl.PluralRules(null)); [null, {type: 'x'}, {type: null}, {notation: 'x'}, {compactDisplay: 'x'}, {localeMatcher: 'x'}, {minimumIntegerDigits: 0}, {minimumFractionDigits: 101}, {maximumFractionDigits: 200}, {minimumFractionDigits: 5, maximumFractionDigits: 2}, {minimumSignificantDigits: 5, maximumSignificantDigits: 3}, {roundingIncrement: 3}, {roundingMode: 'x'}, {roundingPriority: 'x'}, {trailingZeroDisplay: 'x'}].forEach((o) => t(() => new Intl.PluralRules('en', o).select(1)));",
    "[{}, {type: 'ordinal', notation: 'compact', compactDisplay: 'long'}, {minimumIntegerDigits: 1, minimumFractionDigits: 1, maximumFractionDigits: 2, roundingIncrement: 1, roundingMode: 'halfExpand', roundingPriority: 'auto', trailingZeroDisplay: 'auto'}].forEach((v) => { var log = [], o = {}; ['trailingZeroDisplay', 'roundingPriority', 'roundingMode', 'roundingIncrement', 'maximumSignificantDigits', 'minimumSignificantDigits', 'maximumFractionDigits', 'minimumFractionDigits', 'minimumIntegerDigits', 'compactDisplay', 'notation', 'type', 'localeMatcher'].forEach((k) => Object.defineProperty(o, k, {get() { log.push(k); return k in v ? {valueOf() { log.push('= ' + k); return v[k]; }, toString() { log.push('= ' + k); return v[k]; }} : undefined; }})); new Intl.PluralRules('en', o); print(log.join(' ')); }); var log = [], F = function () {}.bind(); Object.defineProperty(F, 'prototype', {get() { log.push('prototype'); return null; }}); Reflect.construct(Intl.PluralRules, [{get length() { log.push('length'); return 1; }, get 0() { log.push('0'); return 'en'; }}, {get type() { log.push('type'); }}], F); print(log.join(' '));",
];

/// Random numbers and digits: 1, 2 and 3 with something before or after them, often a zero or a nine.
const PLURAL_RULES_MANY: &str = "var seed = SEED; function rnd(n) { seed = (Math.imul(seed, 1103515245) + 12345) >>> 0; return (seed >>> 8) % n; }
function pick(o, k, v) { if (!rnd(3)) o[k] = v; }
for (var i = 0; i < 100; i++) { var o = {}, a = rnd(4), b = rnd(3), c = 1 + rnd(4), d = rnd(3); pick(o, 'minimumFractionDigits', a); pick(o, 'maximumFractionDigits', a + b); if (!('minimumFractionDigits' in o) && !('maximumFractionDigits' in o)) { pick(o, 'minimumSignificantDigits', c); pick(o, 'maximumSignificantDigits', c + d); }
pick(o, 'type', 'ordinal'); pick(o, 'notation', 'compact');
var p = new Intl.PluralRules('en', o), r = []; for (var j = 0; j < 12; j++) { var x = +((rnd(5) ? '' : '-') + (rnd(2) ? '' : rnd(2000)) + rnd(4) + (rnd(3) ? '' : '.' + ['0', '9', '5', '4'][rnd(4)].repeat(rnd(5)) + rnd(10)) + (rnd(5) ? '' : 'e' + rnd(15))); r.push(x + ' ' + p.select(x)); } print(JSON.stringify(o), r.join(' | ')); }";

/// `Intl.Locale`: its forms and parts, its options, and how it behaves.
const LOCALES: &[&str] = &[
    "['en', 'en-us', 'EN-Latn-us', 'en-GB', 'und', 'zh-tw', 'zh-HANT', 'iw', 'no', 'nb', 'sr-rs', 'sh', 'pt-BR', 'es-419', 'en-001', 'en-DD', 'en-uk', 'de-BU', 'mo', 'tl', 'und-US', 'und-Cyrl', 'xx', 'qqq', 'abcde', 'en-ZZ', 'en-Zzzz', 'sr-ME', 'uz-AF', 'hi-Latn', 'yue', 'x', '', 'a1', 'abcd', 'en_US', 'i-klingon', 'x-foo', 5, null, undefined, true, Symbol(), 5n, {}, ['de'], [], new String('fr'), {toString() { return 'it-IT'; }}, new Intl.Locale('ja')].forEach((x) => t(() => { var l = new Intl.Locale(x); return [l, l.baseName, l.language, l.script, l.region, l.calendar, l.collation, l.hourCycle, l.caseFirst, l.numeric, l.numberingSystem, l.firstDayOfWeek, l.maximize(), l.minimize(), l.maximize().minimize(), l.minimize().maximize()].join(' '); }));",
    "var p = Intl.Locale.prototype; print(w(Intl, 'Locale'), Intl.Locale.length, Object.getOwnPropertyNames(Intl.Locale).join(' '), w(Intl.Locale, 'prototype'), a(p, Symbol.toStringTag), Object.getOwnPropertyNames(p).join(' ')); ['constructor', 'toString', 'maximize', 'minimize'].forEach((k) => print(k, w(p, k), p[k].length, p[k].name)); ['language', 'script', 'region', 'baseName', 'calendar', 'caseFirst', 'collation', 'firstDayOfWeek', 'hourCycle', 'numeric', 'numberingSystem'].forEach((k) => { var d = Object.getOwnPropertyDescriptor(p, k); print(k, d.get.name, d.get.length, d.set, d.enumerable, d.configurable); [{}, 5, undefined, p, Object.create(new Intl.Locale('en'))].forEach((v) => t(() => d.get.call(v))); }); ['toString', 'maximize', 'minimize'].forEach((k) => [{}, 'x', null].forEach((v) => t(() => p[k].call(v)))); t(() => Intl.Locale('en')); t(() => Intl.Locale.call(new Intl.Locale('en'), 'en'));",
    "function run(tag, v) { var log = [], o = {}, F = function () {}.bind(); ['numberingSystem', 'numeric', 'caseFirst', 'hourCycle', 'firstDayOfWeek', 'collation', 'calendar', 'region', 'script', 'language'].forEach((k) => Object.defineProperty(o, k, {get() { log.push(k); return k in v ? {toString() { log.push('= ' + k); return v[k]; }} : undefined; }})); Object.defineProperty(F, 'prototype', {get() { log.push('prototype'); return null; }}); try { log.push('-> ' + Reflect.construct(Intl.Locale, [{toString() { log.push('tag'); return tag; }}, o], F)); } catch (e) { log.push(String(e)); } print(log.join(' ')); } run('en', {}); run('x', {}); run('', {}); [{language: 'x'}, {language: 'de', script: 'x', region: 'fr'}, {region: 'x'}, {region: '1'}, {region: '1234'}, {script: 'Cyrl', region: 'rs', language: 'sr'}, {language: 'abcd'}, {language: 'abcde'}, {language: 'iw'}, {region: 'DD'}, {language: 'de-DE'}, {language: 'und'}, {region: '001'}, {script: 'QAAI'}, {language: ''}, {language: 'e\\u0131'}, {language: 'sh'}, {language: 'sh', script: 'cyrl'}].forEach((v) => { run('en', v); run('sr-Latn-ME', v); run('und', v); });",
    "class X extends Intl.Locale { get region() { return 'mine'; } } var x = new X('en-US'); print(x instanceof X, x.maximize() instanceof X, x.maximize() instanceof Intl.Locale, x.region, x.maximize().region); print(Object.getOwnPropertyNames(x).length, JSON.stringify(x), Object.prototype.toString.call(x), x + ''); t(() => new Intl.Locale('en', null)); t(() => new Intl.Locale('x', null)); t(() => new Intl.Locale(5, null)); t(() => new Intl.Locale('en', 5)); t(() => new Intl.Locale('en', 'x')); t(() => new Intl.Locale('en', {language: null})); t(() => new Intl.Locale('en', {language: Symbol()})); t(() => new Intl.Locale(new Intl.Locale('en-US'), {region: 'GB'})); t(() => new Intl.Locale({toString() { throw new RangeError('mine'); }})); var l = new Intl.Locale('en-us'); l.toString = () => 'de'; print(new Intl.Locale(l).language, String(l), Intl.getCanonicalLocales([l, l]).join(), Intl.getCanonicalLocales(l).join(), new Intl.NumberFormat(l).resolvedOptions().locale, new Intl.NumberFormat([l]).resolvedOptions().locale, (1234).toLocaleString(l));",
];

/// Lists of tags: `getCanonicalLocales` and `supportedLocalesOf`.
const TAG_LISTS: &[&str] = &[
    "print(w(Intl, 'getCanonicalLocales'), Intl.getCanonicalLocales.length); [undefined, null, 'en', 'EN-us', ['en', 'EN', 'en-US', 'en-us'], [], ['de', 'zh-hant-tw', 'ZH-TW', 'iw', 'no', 'nb', 'tl', 'fil', 'in', 'ji', 'jw', 'mo', 'sh', 'sr-Latn-RS', 'pt-BR', 'es-419', 'en-001', 'cmn', 'und', 'en-DD', 'en-uk', 'de-BU', 'sr-YU', 'en-Latn', 'zh-cn', 'xh', 'fr-FR'], 'x-foo', 'a', '', 'abcd', 'e\\u0131', [1], ['en', null], ['en', 'x'], ['x', 5], 5, true, Symbol(), {}, {length: 1, 0: 'en'}, {length: 3, 1: 'en'}, [new String('en')], new String('en'), [new Intl.Locale('en-us'), 'en-US'], new Intl.Locale('de')].forEach((x) => t(() => q(Intl.getCanonicalLocales(x)))); print(q(Object.getOwnPropertyDescriptor(Intl.getCanonicalLocales('en'), 0)));",
    "[Intl.NumberFormat, Intl.PluralRules].forEach((c) => { print(a(c, 'supportedLocalesOf'), c.supportedLocalesOf.length); var s = (x, o) => t(() => q(c.supportedLocalesOf.call(null, x, o))); s('en'); s('en-us'); s(['en-US', 'EN', 'en']); s(); s([]); s(null); s('x'); s('x', null); s(new Intl.Locale('en-US')); s('en', null); s('en', 5); s('en', {localeMatcher: 'x'}); s('en', {localeMatcher: 'lookup'}); s('en', {localeMatcher: 'best fit'}); s([], {get localeMatcher() { print('read'); }}); }); print(Intl.NumberFormat.supportedLocalesOf === Intl.PluralRules.supportedLocalesOf);",
];

/// What is not built.
const MUST_STOP: &[&str] = &[
    "new Intl.PluralRules('ko');",
    "new Intl.PluralRules('en', {notation: 'scientific'});",
    "print(new Intl.NumberFormat().format(5));",
    "print(new Intl.NumberFormat('en').format('0e99999999999999999999'));",
    "print(new Intl.NumberFormat('en').format('1e-5000'));",
    "print((5).toLocaleString('de'));",
    "print((5).toLocaleString('en', {roundingPriority: 'lessPrecision'}));",
    "try { (5).toLocaleString('\\ud800'); } catch (e) { print(e.message); }",
];

#[test]
fn date_time_format_and_date_to_locale_work() {
    let cases = [
        (
            "var dtf = new Intl.DateTimeFormat('en-US', {timeZone: 'UTC', year: 'numeric', month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false}); print(dtf.format(0), dtf.resolvedOptions().timeZone, dtf.resolvedOptions().hourCycle, dtf.resolvedOptions().hour12);",
            "01/01/1970, 00:00:00 UTC h23 false\n# ok\n",
        ),
        (
            "var dtf = new Intl.DateTimeFormat('en-US', {timeZone: 'America/New_York', dateStyle: 'long', timeStyle: 'short'}); print(dtf.format(Date.UTC(2024, 6, 4, 16, 30)), dtf.format(Date.UTC(2024, 0, 15, 16, 30)));",
            "July 4, 2024 at 12:30 PM January 15, 2024 at 11:30 AM\n# ok\n",
        ),
        (
            "var dtf = new Intl.DateTimeFormat('en-US', {timeZone: '+05:30', year: 'numeric', month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit', timeZoneName: 'shortOffset'}); print(dtf.format(0), dtf.formatToParts(0).map(p => p.type).join(','));",
            "Jan 1, 1970, 5:30 AM GMT+5:30 month,literal,day,literal,year,literal,hour,literal,minute,literal,dayPeriod,literal,timeZoneName\n# ok\n",
        ),
        (
            "var dtf = new Intl.DateTimeFormat('en-US', {timeZone: 'UTC'}); print(dtf.formatRange(0, 86400000), dtf.formatRange(0, 0)); print(new Date(0).toLocaleDateString('en-US', {timeZone: 'UTC'}), new Date(NaN).toLocaleString('en-US', {timeZone: 'UTC'}));",
            "1/1/1970 \u{2013} 1/2/1970 1/1/1970\n1/1/1970 Invalid Date\n# ok\n",
        ),
        (
            "var errs = []; try { new Intl.DateTimeFormat('en', {dateStyle: 'short', year: 'numeric'}); } catch (e) { errs.push(e.name); } try { new Intl.DateTimeFormat('en', {timeZone: 'Invalid/Zone'}); } catch (e) { errs.push(e.name); } try { new Intl.DateTimeFormat('en', {timeZone: 'UTC'}).format(NaN); } catch (e) { errs.push(e.name); } print(errs.join());",
            "TypeError,RangeError,RangeError\n# ok\n",
        ),
    ];
    on_script_thread(move || {
        for (source, expected) in cases {
            for stress in [0, 1] {
                assert_eq!(
                    SgEngine::with_stress(stress).try_run(source).map(|o| o.render()).as_deref(),
                    Ok(expected),
                    "{source}"
                );
            }
        }
    });
}

#[test]
fn extended_bcp47_tags_and_locale_extensions_work() {
    let cases = [
        (
            "print(Intl.getCanonicalLocales(['en-u-nu-latn', 'EN-us-u-ca-gregory-kn-true', 'de-DE-1996']).join('|'));",
            "en-u-nu-latn|en-US-u-ca-gregory-kn|de-DE-1996\n# ok\n",
        ),
        (
            "var l = new Intl.Locale('en-US-u-ca-buddhist-hc-h23-kf-upper-kn-nu-arab', {firstDayOfWeek: 'mon'}); print(l.baseName, l.calendar, l.hourCycle, l.caseFirst, l.numeric, l.numberingSystem, l.firstDayOfWeek, l.getCalendars().join(), l.getHourCycles().join(), l.getWeekInfo().firstDay);",
            "en-US buddhist h23 upper true arab mon buddhist h23 1\n# ok\n",
        ),
        (
            "print(new Intl.Locale('ar-EG').getTextInfo().direction, new Intl.Locale('en-GB').getWeekInfo().firstDay, new Intl.Locale('en-GB').getHourCycles().join(), Intl.NumberFormat.supportedLocalesOf(['de', 'en-GB', 'en-US']).join('|'));",
            "rtl 1 h23 en-GB|en-US\n# ok\n",
        ),
        (
            "print((5).toLocaleString('en-GB'), (5).toLocaleString(['de', 'en']), (5).toLocaleString('en-u-nu-latn'), new Intl.Segmenter('ko').resolvedOptions().locale);",
            "5 5 5 ko\n# ok\n",
        ),
    ];
    on_script_thread(move || {
        for (source, expected) in cases {
            for stress in [0, 1] {
                assert_eq!(
                    SgEngine::with_stress(stress).try_run(source).map(|o| o.render()).as_deref(),
                    Ok(expected),
                    "{source}"
                );
            }
        }
    });
}

fn formats(programs: &[&str]) -> Vec<String> {
    programs.iter().map(|p| format!("{SHOW}{FORMATS}{p}")).collect()
}

#[test]
fn segmenter_matches_chrome() {
    as_chrome("SEGMENTER", vec![include_str!("../chrome148/SEGMENTER.js").to_owned()]);
}

#[test]
fn numbers_are_written_as_in_chrome() {
    as_chrome("NUMBER_FORMAT", formats(NUMBER_FORMAT));
}

#[test]
fn many_numbers_are_written_as_in_chrome() {
    as_chrome_unmoved(
        "NUMBER_FORMAT_MANY",
        (1..=4).map(|seed| NUMBER_FORMAT_MANY.replace("SEED", &seed.to_string())).collect(),
    );
}

#[test]
fn currencies_and_units_are_written_as_in_chrome() {
    as_chrome("NUMBER_FORMAT_STYLES", formats(NUMBER_FORMAT_STYLES));
}

#[test]
fn every_currency_has_chromes_symbols() {
    as_chrome_unmoved("CURRENCIES", vec![CURRENCIES.to_owned()]);
}

#[test]
fn what_a_number_format_takes_for_a_number_is_as_in_chrome() {
    as_chrome("NUMBER_FORMAT_VALUES", showing(NUMBER_FORMAT_VALUES));
}

#[test]
fn a_number_format_is_made_as_in_chrome() {
    as_chrome("NUMBER_FORMAT_SHAPE", showing(NUMBER_FORMAT_SHAPE));
}

#[test]
fn plural_forms_are_as_in_chrome() {
    as_chrome("PLURAL_RULES", showing(PLURAL_RULES));
    as_chrome_unmoved(
        "PLURAL_RULES_MANY",
        (1..=4).map(|seed| PLURAL_RULES_MANY.replace("SEED", &seed.to_string())).collect(),
    );
}

#[test]
fn locales_are_taken_apart_as_in_chrome() {
    as_chrome("LOCALES", showing(LOCALES));
}

#[test]
fn lists_of_locales_are_as_in_chrome() {
    as_chrome("TAG_LISTS", showing(TAG_LISTS));
}

#[test]
fn locales_are_chosen_as_in_chrome() {
    as_chrome("LOCALE_LISTS", showing(LOCALE_LISTS));
}

#[test]
fn without_a_locale_the_hosts_is_used() {
    as_chrome_in("NUMBER_FORMAT_HERE", showing(NUMBER_FORMAT_HERE), |stress| {
        let mut engine = SgEngine::with_stress(stress);
        engine.set_host(Box::new(English));
        engine
    });
}

#[test]
fn what_is_not_built_stops_the_program() {
    must_stop(MUST_STOP);
}

#[test]
fn currency_names_match_chrome() {
    as_chrome_unmoved("CURRENCY_NAMES", vec![include_str!("../chrome148/CURRENCY_NAMES.js").to_owned()]);
}

#[test]
fn unit_pairs_match_chrome() {
    as_chrome_unmoved("UNIT_PAIRS", vec![include_str!("../chrome148/UNIT_PAIRS.js").to_owned()]);
}

#[test]
fn style_parts_match_chrome() {
    as_chrome("STYLE_PARTS", vec![include_str!("../chrome148/STYLE_PARTS.js").to_owned()]);
}

#[test]
fn supported_values_match_chrome() {
    as_chrome("SUPPORTED_VALUES", vec![include_str!("../chrome148/SUPPORTED_VALUES.js").to_owned()]);
}

#[test]
fn list_format_matches_chrome() {
    as_chrome("LIST_FORMAT", vec![include_str!("../chrome148/LIST_FORMAT.js").to_owned()]);
}

#[test]
fn plural_ranges_match_chrome() {
    as_chrome("PLURAL_RANGE", vec![include_str!("../chrome148/PLURAL_RANGE.js").to_owned()]);
}

#[test]
fn number_ranges_match_chrome() {
    as_chrome("NUMBER_RANGES", vec![include_str!("../chrome148/NUMBER_RANGES.js").to_owned()]);
}

#[test]
fn collator_matches_chrome() {
    as_chrome("COLLATOR", vec![include_str!("../chrome148/COLLATOR.js").to_owned()]);
}

#[test]
fn relative_time_matches_chrome() {
    as_chrome("RELATIVE_TIME", vec![include_str!("../chrome148/RELATIVE_TIME.js").to_owned()]);
}

#[test]
fn locale_info_matches_chrome() {
    as_chrome("LOCALE_INFO", vec![include_str!("../chrome148/LOCALE_INFO.js").to_owned()]);
}

#[test]
fn display_names_match_chrome() {
    as_chrome("DISPLAY_NAMES", vec![include_str!("../chrome148/DISPLAY_NAMES.js").to_owned()]);
}

#[test]
fn rounding_modes_match_chrome() {
    as_chrome("ROUNDING_MODE", vec![include_str!("../chrome148/ROUNDING_MODE.js").to_owned()]);
}

#[test]
fn trailing_zeros_match_chrome() {
    as_chrome("TRAILING_ZERO", vec![include_str!("../chrome148/TRAILING_ZERO.js").to_owned()]);
}

#[test]
fn rounding_increments_match_chrome() {
    as_chrome("ROUNDING_INCREMENT", vec![include_str!("../chrome148/ROUNDING_INCREMENT.js").to_owned()]);
}

#[test]
fn locale_services_match_chrome() {
    as_chrome("LOCALE_SERVICES", vec![include_str!("../chrome148/LOCALE_SERVICES.js").to_owned()]);
}

#[test]
fn duration_format_works() {
    let cases = [
        (
            "var df = new Intl.DurationFormat('en', {style: 'long'}); print(df.format({years: 1, months: 2, days: 3, hours: 4, minutes: 5, seconds: 6}));",
            "1 year, 2 months, 3 days, 4 hours, 5 minutes, 6 seconds\n# ok\n",
        ),
        (
            "var df = new Intl.DurationFormat('en', {style: 'short'}); print(df.format({hours: 2, minutes: 30, seconds: 5}));",
            "2 hr, 30 min, 5 sec\n# ok\n",
        ),
        (
            "var df = new Intl.DurationFormat('en', {style: 'narrow'}); print(df.format({hours: 1, minutes: 2, seconds: 3}));",
            "1h 2m 3s\n# ok\n",
        ),
        (
            "var df = new Intl.DurationFormat('en', {style: 'digital'}); print(df.format({hours: 1, minutes: 5, seconds: 9, milliseconds: 250}));",
            "1:05:09.25\n# ok\n",
        ),
        (
            "var df = new Intl.DurationFormat('en', {style: 'digital', fractionalDigits: 3}); print(df.format('PT1H2M3.4S'));",
            "1:02:03.400\n# ok\n",
        ),
        (
            "var df = new Intl.DurationFormat('en', {style: 'short'}); var p = df.formatToParts({hours: 1, minutes: 2}); print(p.map((x) => x.type + ':' + x.value + ':' + (x.unit || '')).join('|'));",
            "integer:1:hour|literal: :hour|unit:hr:hour|literal:, :|integer:2:minute|literal: :minute|unit:min:minute\n# ok\n",
        ),
        (
            "var df = new Intl.DurationFormat('en', {style: 'digital'}); var r = df.resolvedOptions(); print(r.locale, r.style, r.hours, r.minutes, r.seconds, r.milliseconds, 'fractionalDigits' in r);",
            "en digital numeric 2-digit 2-digit numeric false\n# ok\n",
        ),
        (
            "var errs = []; try { Intl.DurationFormat('en'); } catch (e) { errs.push(e.name); } try { new Intl.DurationFormat('en', {hours: 'numeric', minutes: 'long'}); } catch (e) { errs.push(e.name); } try { new Intl.DurationFormat('en').format({hours: 1, minutes: -1}); } catch (e) { errs.push(e.name); } try { new Intl.DurationFormat('en').format({}); } catch (e) { errs.push(e.name); } print(errs.join(','));",
            "TypeError,RangeError,RangeError,TypeError\n# ok\n",
        ),
    ];
    on_script_thread(move || {
        for (source, expected) in cases {
            for stress in [0, 1] {
                assert_eq!(
                    SgEngine::with_stress(stress).try_run(source).map(|o| o.render()).as_deref(),
                    Ok(expected),
                    "{source}"
                );
            }
        }
    });
}
