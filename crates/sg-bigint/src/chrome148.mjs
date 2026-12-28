// Writes chrome148.txt, the pinned Chrome's answers that tests.rs compares with. No network: it runs on about:blank.
//
//   PARITY_CHROME_PATH=<Chrome 148.0.7778.216> node chrome148.mjs <a directory with node_modules/playwright>
//
// A section starts with `== <name>`; then a case to a line, its fields apart by tabs. A BigInt is written in
// hexadecimal (`-ff`), or as `r<seed>x<limbs>` for one that both sides make by `made` below. An answer longer than
// two limbs is `#<FNV-1a 64 of its text>:<length of its text>`. An error is `!` and what tests.rs calls it.
import { createRequire } from 'node:module';
import { writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

function record() {
  const lines = [];
  const section = (name) => lines.push(`== ${name}`);
  const row = (...fields) => lines.push(fields.join('\t'));
  const u64 = (x) => BigInt.asUintN(64, x);

  // A value of so many limbs from a seed (splitmix64). By `seed % 3`: random limbs; limbs that are often 0, 1, 2^63
  // or all ones; nearly all ones. The last limb is never zero.
  const made = (name) => {
    const [, sign, seed, limbs] = /^(-?)r(\d+)x(\d+)$/.exec(name);
    let state = BigInt(seed), text = '';
    for (let i = 0; i < limbs; i++) {
      state = u64(state + 0x9E3779B97F4A7C15n);
      let z = state;
      z = u64((z ^ (z >> 30n)) * 0xBF58476D1CE4E5B9n);
      z = u64((z ^ (z >> 27n)) * 0x94D049BB133111EBn);
      z ^= z >> 31n;
      if (seed % 3 === 1) z = [0n, 1n, 1n << 63n, u64(-1n)][z & 7n] ?? z;
      if (seed % 3 === 2 && z & 15n) z = u64(-1n);
      if (i === limbs - 1 && z === 0n) z = 1n;
      text = z.toString(16).padStart(16, '0') + text;
    }
    const value = BigInt('0x' + text);
    return sign ? -value : value;
  };
  const value = (name) => /r/.test(name) ? made(name) : name[0] === '-' ? -BigInt('0x' + name.slice(1)) : BigInt('0x' + name);
  const hex = (x) => x.toString(16);
  const print = (text) => {
    let h = 0xCBF29CE484222325n;
    for (let i = 0; i < text.length; i++) h = u64((h ^ BigInt(text.charCodeAt(i))) * 0x100000001B3n);
    return `#${h.toString(16)}:${text.length}`;
  };
  const errors = {
    'Maximum BigInt size exceeded': '!TooBig', 'Division by zero': '!DivisionByZero', 'Invalid string length': '!StringTooLong',
    'Exponent must be positive': '!NegativeExponent', 'toString() radix argument must be between 2 and 36': '!BadRadix',
  };
  const ask = (f) => {
    let answer;
    try { answer = f(); } catch (e) {
      if (/because it is not an integer$/.test(e.message)) return '!NotAnInteger';
      if (/^Cannot convert .* to a BigInt$/s.test(e.message) && e instanceof SyntaxError) return '!no';
      if (e.message in errors) return errors[e.message];
      throw e;
    }
    if (typeof answer !== 'bigint') return String(answer);
    const text = hex(answer);
    return text.length <= 33 ? text : print(text);
  };
  const order = (a, b) => a < b ? '<' : a > b ? '>' : a == b ? '=' : '?';
  const operators = (a, b) => [
    () => a + b, () => a - b, () => a * b, () => a / b, () => a % b, () => a & b, () => a | b, () => a ^ b, () => order(a, b),
  ].map(ask);

  const p = (n) => 1n << BigInt(n);
  const edges = [
    0n, 1n, -1n, 10n, p(63), -p(63), p(64) - 1n, 1n - p(64), p(64), -p(64), p(64) + 1n, -p(127), p(128) - 1n, 1n - p(128), p(128),
    -p(128), p(192) - 1n, -p(191),
  ];
  section('operators');
  for (const a of edges) for (const b of edges) row(hex(a), hex(b), ...operators(a, b));
  let seed = 0;
  const some = (limbs, sign) => `${sign ? '-' : ''}r${++seed}x${limbs}`;
  for (let i = 0; i < 260; i++) {
    const a = some(1 + i % 7, i & 1), b = some(1 + (i * 3 + (i >> 3)) % 5, i & 2);
    row(a, b, ...operators(value(a), value(b)));
  }
  // Around the lengths at which the methods change, and well past them.
  const lengths = [
    [16, 16], [23, 23], [24, 24], [25, 25], [31, 31], [32, 32], [33, 33], [32, 31], [47, 47], [48, 48], [49, 49], [64, 64], [65, 65], [64, 32], [65, 32], [96, 32],
    [100, 33], [95, 48], [96, 48], [97, 48], [98, 49], [130, 50], [144, 96], [200, 100], [129, 40], [300, 7], [257, 128], [256, 129],
    [500, 250], [777, 333], [1000, 65], [1200, 601],
  ];
  for (const [n, m] of lengths) for (let i = 0; i < 4; i++) {
    const a = some(n, i & 1), b = some(m, i & 2);
    row(a, b, ...operators(value(a), value(b)));
  }

  // One or two limbs with one or two.
  for (let i = 0; i < 90; i++) {
    const a = `${i & 4 ? '-' : ''}r${9000 + 2 * i}x${1 + (i & 1)}`, b = `${i & 8 ? '-' : ''}r${9001 + 2 * i}x${1 + (i >> 1 & 1)}`;
    row(a, b, ...operators(value(a), value(b)));
  }

  // q * b + r for the smallest and the largest remainder, and one below a multiple.
  section('exact division');
  for (const [m, n] of [...lengths, [1, 1], [2, 1], [1, 2], [2, 2], [3, 2], [2, 5], [7, 3], [5, 5], [50, 120], [60, 61]]) for (let i = 0; i < 3; i++) {
    const q = some(m), b = some(n), product = value(q) * value(b);
    row(q, b, ...[product, product - 1n, product + value(b) - 1n].flatMap((a) => [ask(() => a / value(b)), ask(() => a % value(b))]));
  }

  section('unary');
  for (const x of [...edges.map(hex), 'r1x3', '-r2x3', 'r3x9', '-r4x9', '-r5x40']) {
    const v = value(x);
    row(x, ...[() => -v, () => ~v, () => { let t = v; return ++t; }, () => { let t = v; return --t; }].map(ask));
  }

  section('power');
  for (const [a, b] of [
    [0, 0], [0, 5], [1, 9], [-1, 9], [-1, 10], [2, 0], [2, 1], [2, 63], [2, 64], [2, 200], [-2, 63], [-2, 64], [-2, 129], [3, 40], [3, 41], [-3, 81],
    [7, 1000], [10, 19], [10, 20], [10, 400], [-10, 401], [255, 300], [16, 32], [3, -1], [0, -1], [1, -1], [-1, -2],
  ]) row(hex(BigInt(a)), hex(BigInt(b)), ask(() => BigInt(a) ** BigInt(b)));
  for (const [a, b] of [['r1x2', 7n], ['-r2x3', 13n], ['r4x1', 257n], ['-r5x2', 64n], ['1', p(70)], ['-1', p(70) + 1n], ['0', p(70)], ['3', p(70)], ['-2', p(64)]])
    row(a, hex(b), ask(() => value(a) ** b));

  section('shifts');
  for (const x of ['0', '1', '-1', '5', '-5', '8000000000000000', '-8000000000000000', 'ffffffffffffffff', '-ffffffffffffffff', '-10000000000000000', '-ffffffffffffffffffffffffffffffff',
    '-100000000000000000000000000000001', 'r1x2', '-r2x2', '-r4x2', 'r5x2', 'r1x3', '-r2x3', '-r4x4', '-r5x7'])
    for (const n of [0n, 1n, 4n, 63n, 64n, 65n, 127n, 128n, 129n, 200n, 448n, p(30) - 65n, p(30), p(64), p(130)]) {
      const v = value(x);
      // What would make a very long value is asked for under `limits`.
      if (n === p(30) - 65n && v !== 0n) row(x, hex(n), '-', ask(() => v >> n), '-', ask(() => v << -n));
      else row(x, hex(n), ask(() => v << n), ask(() => v >> n), ask(() => v >> -n), ask(() => v << -n));
    }

  section('wrap');
  for (const x of ['0', '1', '-1', '5', '-5', '80', '-80', '-81', '7fffffffffffffff', '8000000000000000', '-8000000000000000', '-8000000000000001', 'ffffffffffffffff', '-ffffffffffffffff',
    '10000000000000000', '-10000000000000000', '80000000000000000000000000000000', '-80000000000000000000000000000000', '-80000000000000000000000000000001', 'r1x2', '-r2x2', '-r4x2', 'r5x2', 'r1x3', '-r2x3', 'r4x4', '-r5x7', '-r2x40'])
    for (const n of [0, 1, 2, 8, 31, 32, 63, 64, 65, 127, 128, 129, 192, 200, 448, 2 ** 30, 2 ** 53 - 1])
      row(x, n, ask(() => BigInt.asUintN(n, value(x))), ask(() => BigInt.asIntN(n, value(x))));

  const view = new DataView(new ArrayBuffer(8));
  const bits = (d) => { view.setFloat64(0, d); return view.getBigUint64(0).toString(16); };
  section('to Number');
  const near = [];
  for (const n of [52, 53, 54, 55, 63, 64, 65, 100, 116, 117, 128, 129, 1023]) {
    // One, one and a half, and so on of the last place a Number has at 2^n, with a little more or less.
    const place = p(Math.max(0, n - 52));
    for (const half of [1n, 2n, 3n, 4n]) for (const d of [-1n, 0n, 1n]) near.push(p(n) + half * place / 2n + d, -(p(n + 1) - half * place / 2n + d));
  }
  for (const v of [...edges, ...near, p(1024), -p(1024), p(1024) - p(970), p(1024) - p(970) - 1n, p(1024) - p(971), p(5000)]) row(hex(v), bits(Number(v)));
  for (let i = 0; i < 90; i++) { const x = some(1 + i % 17, i & 1); row(x, bits(Number(value(x)))); }

  section('from Number');
  const numbers = [0, -0, 1, -1, 1.5, -0.5, 5e-324, NaN, Infinity, -Infinity, 2 ** 31, -(2 ** 31), 2 ** 53 - 1, 2 ** 53, 2 ** 53 + 2, -(2 ** 53), 2 ** 63, -(2 ** 63), 2 ** 64, 2 ** 64 - 2048,
    2 ** 64 + 4096, 2 ** 75, 2 ** 116, 2 ** 117, 2 ** 127, 2 ** 128, -(2 ** 128), 1e21, 1e23, -1e100, 1e300, 1.7976931348623157e308, 4503599627370497.5, 4503599627370495.5];
  for (const d of numbers) row(bits(d), ask(() => BigInt(d)));

  section('compare with Number'); // each value with all the numbers of the section before
  for (const v of [0n, 1n, -1n, 2n, -2n, p(53), p(53) + 1n, -p(53) - 1n, p(63), p(64) - 1n, p(64), p(64) + 1n, -p(64), p(128), -p(128) - 1n, p(1024) - p(971), p(1024), -p(1024), p(2000), -p(2000)])
    row(hex(v), numbers.map((d) => order(v, d)).join(''));

  section('from string');
  const quote = (s) => '"' + s.replace(/[^!-~]|["\\]/g, (c) => '\\u' + c.charCodeAt(0).toString(16).padStart(4, '0')) + '"';
  const spaces = '\t\n\v\f\r \xa0\u1680\u2000\u2001\u2009\u200a\u2028\u2029\u202f\u205f\u3000\ufeff';
  for (const s of [
    '', ' ', spaces, `${spaces}12${spaces}`, '0', '-0', '+0', '00', '-00012', '+12', '-12', '- 12', '+-1', '--1', '1 2', '12n', '1.', '1.0', '1e3', '.5', 'Infinity', 'NaN', '+', '-', '_1', '1_000',
    '0x', '0X', '0xff', '0XfF', '-0xff', '+0xff', '0xg', '0x 1', ' 0x1f ', '0x-1', '0b', '0b101', '0B11', '0b2', '-0b1', '0o17', '0O17', '0o8', '0x0', '0x00000000000000000000000000001', '0b' + '0'.repeat(80),
    '\u200b1', '1\u200b', '\x851', '\u180e1', '\u06611', '\uff11', '\ud8351', '1\0', '\0', '9007199254740993', '18446744073709551615', '18446744073709551616', '-18446744073709551616', '9999999999999999999', '10000000000000000000',
    '99999999999999999999999999999999999999', '100000000000000000000000000000000000000', '0'.repeat(50) + '18446744073709551616', '0xffffffffffffffff', '0x10000000000000000', '0xfffffffffffffff', '0x1fffffffffffffff',
    '0o777777777777777777777', '0o1000000000000000000000', '0o1777777777777777777777', '0o2000000000000000000000', '0o' + '7654321'.repeat(30), '0b1' + '0'.repeat(63), '0b1' + '0'.repeat(64), '0b1' + '01'.repeat(80), '0x' + '123456789abcdefABCDEF0'.repeat(9),
    '1234567890'.repeat(12), '1' + '0'.repeat(300),
  ]) row(quote(s), ask(() => BigInt(s)));
  // Lengths on both sides of whole groups of 256 chunks of 19 digits, for odd and even numbers of groups.
  section('from long string');
  for (const groups of [1, 2, 3, 4, 5, 6, 7, 9]) for (const more of [0, 1, 1000]) {
    const digits = groups * 256 * 19 + more;
    row(digits, ask(() => BigInt('1234567890'.repeat(digits / 10 + 1).slice(0, digits))));
  }
  section('literal');
  for (const s of ['0', '1', '12_345', '1_2_3', '0xF_F', '0Xab', '0b1_01', '0B1', '0o7_7', '0O10', '18446744073709551616', '1_8446744073709551616', '0xffff_ffff_ffff_ffff_ffff', '9'.repeat(100), '0x0'])
    row(quote(s), ask(() => (0, eval)(s + 'n')));

  section('to string');
  const written = (text) => text.length <= 80 ? text : print(text);
  for (const v of [...edges, 35n, 36n, -37n, 10n ** 19n - 1n, 10n ** 19n, 10n ** 38n - 1n, 10n ** 38n, 10n ** 57n + 1n, -(3n ** 50n)])
    for (const radix of [2, 3, 7, 8, 10, 16, 32, 36]) row(hex(v), radix, written(v.toString(radix)));
  for (const limbs of [2, 3, 5, 23, 24, 25, 48, 49, 64, 65, 200, 1000]) {
    const x = some(limbs, limbs & 1);
    for (let radix = 2; radix <= 36; radix += limbs > 60 ? 8 : 1) row(x, radix, written(value(x).toString(radix)));
  }
  // With many zeros between the digits, at both sides of every split.
  for (const e of [100, 456, 457, 912, 5000]) for (const d of [-1n, 0n, 1n]) row(`d${e}`, hex(d), written((10n ** BigInt(e) + d).toString()));

  section('bad radix');
  for (const radix of [0, 1, 37, 4294967295]) row(radix, ask(() => (5n).toString(radix)));

  // Values of 128 MiB. An answer: its sign, its length in bits and its lowest 64 bits.
  section('limits');
  const G = p(30) - 64n, top = 1n << (G - 1n), max = (top - 1n) | top, u = top >> 63n, w = top >> 64n;
  const evaluate = new Function('G', 'top', 'max', 'u', 'w', 'text', 'return eval(text)');
  for (const text of [
    '1n << (G - 1n)', '1n << G', '-1n << (G - 1n)', '-1n << G', '1n >> (1n - G)', '1n >> -G', '1n << (1n << 64n)', '0n << (1n << 64n)', 'top << 1n', 'w << 64n', '((1n << 64n) - 1n) << (G - 64n)', '((1n << 64n) - 1n) << (G - 63n)',
    '2n ** (G - 1n)', '2n ** G', '(-2n) ** (G - 1n)', '3n ** G',
    'top ** 1n', 'max ** 1n', 'max + 0n', 'max + 1n', 'max - 1n', 'top + 1n', 'top - -1n', '-top - 1n', '0n - top', 'top - top', 'u + 1n', 'w + 1n', 'max + top',
    '++top', '--top', '++max', 'neg --max', '~top', '~max', '~-max', '-max',
    'top * 0n', 'top * 1n', 'u * 1n', 'w * 2n', 'w * (1n << 64n)', 'w * (1n << 63n)',
    'max / max', '1n / max', 'max % max',
    '-top & -1n', 'top & -1n', '-top & 3n', '0n & -top', '-top | 1n', 'top | -2n', '-top | -2n', 'top ^ -1n', '-top ^ 2n', '-top ^ 0n', '-top ^ -1n', '-max >> 1n', '-max >> 64n',
    'BigInt.asUintN(2 ** 30 - 64, -max)', 'BigInt.asUintN(2 ** 30 - 64, -5n)', 'BigInt.asUintN(2 ** 30 - 63, -5n)', 'BigInt.asUintN(2 ** 30 - 65, max)', 'BigInt.asIntN(2 ** 30 - 64, max)', 'BigInt.asIntN(2 ** 30 - 64, top)',
    'BigInt.asIntN(2 ** 30 - 64, -top)', 'BigInt.asIntN(2 ** 30 - 63, max)',
    '(1n << 536870887n).toString(2)', '(1n << 536870888n).toString(2)', '(-1n << 536870886n).toString(2)', '(1n << 838860762n).toString(3)', '(-1n << 838860760n).toString(3)',
    'BigInt("0x" + "f".repeat(2 ** 28 - 16))', 'BigInt("0x1" + "f".repeat(2 ** 28 - 16))', 'BigInt("0o" + "7".repeat(21 * (2 ** 24 - 1)))', 'BigInt("0o" + "7".repeat(21 * (2 ** 24 - 1) + 1))', 'BigInt("1".repeat(19 * (2 ** 24 - 1) + 1))',
  ]) {
    let answer;
    try {
      // `++` and `--` need a variable of their own: here `top`, `max` and the like are the function's parameters.
      answer = text === 'neg --max' ? evaluate(G, top, -max, u, w, '--max') : evaluate(G, top, max, u, w, text);
      if (typeof answer === 'bigint') {
        const size = answer < 0n ? -answer : answer, h = size.toString(16);
        const length = size === 0n ? 0 : h.length * 4 - [4, 3, 2, 2, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0][parseInt(h[0], 16)];
        answer = `${answer < 0n ? '-' : ''}${length}:${BigInt('0x' + h.slice(-16)).toString(16)}`;
      } else {
        answer = `${answer.length} characters`;
      }
    } catch (e) {
      answer = e instanceof SyntaxError ? '!no' : errors[e.message];
      if (!answer) throw e;
    }
    row(text, answer);
  }
  return lines.join('\n') + '\n';
}

const { chromium } = createRequire(process.argv[2] + '/')('playwright');
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
const limit = setTimeout(() => { console.error('no answer in 5 minutes'); browser.close().finally(() => process.exit(1)); }, 300_000);
if (browser.version() !== '148.0.7778.216') throw new Error(`this is Chrome ${browser.version()}`);
const session = await browser.newPage().then((page) => page.context().newCDPSession(page));
const reply = await session.send('Runtime.evaluate', { expression: `(${record})()`, returnByValue: true });
clearTimeout(limit);
await browser.close();
if (reply.exceptionDetails) throw new Error(JSON.stringify(reply.exceptionDetails));
writeFileSync(fileURLToPath(new URL('chrome148.txt', import.meta.url)), reply.result.value);
