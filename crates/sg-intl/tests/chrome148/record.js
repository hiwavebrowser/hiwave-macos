// The programs that made characters.txt, texts.txt and marks.txt, run in Chrome for Testing 148.0.7778.216 with `print` as in the
// other recorded lists.

// characters.txt
function put(h, x) { h[0] = Math.imul(h[0] ^ (x & 255), 16777619) >>> 0; h[0] = Math.imul(h[0] ^ (x >>> 8), 16777619) >>> 0; }
var seed = 1; function rnd(n) { seed = (Math.imul(seed, 1103515245) + 12345) >>> 0; return (seed >>> 8) % n; }
var out = []; for (var b = 0; b < 256; b++) { if (b >= 0xD8 && b < 0xE0) continue; var c = []; for (var i = 0; i < 256; i++) c.push(b * 256 + i); c.sort((x, y) => String.fromCharCode(x).localeCompare(String.fromCharCode(y), 'en') || x - y); var h = [2166136261]; for (var i = 0; i < 256; i++) { put(h, c[i]); put(h, i && String.fromCharCode(c[i - 1]).localeCompare(String.fromCharCode(c[i]), 'en') ? 1 : 0); } out.push(b.toString(16) + ' ' + h[0].toString(16)); } print(out.join('\n'));

// texts.txt, on its own
function put(h, x) { h[0] = Math.imul(h[0] ^ (x & 255), 16777619) >>> 0; h[0] = Math.imul(h[0] ^ (x >>> 8), 16777619) >>> 0; }
var seed = 1; function rnd(n) { seed = (Math.imul(seed, 1103515245) + 12345) >>> 0; return (seed >>> 8) % n; }
var sets = [[0x20, 0x7E], [0xC0, 0x24F], [0x300, 0x36F], [0x370, 0x52F], [0x590, 0x6FF], [0x900, 0x97F], [0xE00, 0xEFF], [0x1100, 0x11FF], [0x2000, 0x206F], [0x2100, 0x27BF], [0x3000, 0x30FF], [0x4E00, 0x9FFF], [0xAC00, 0xD7A3], [0xFB00, 0xFDFF], [0xFE00, 0xFFFF], [0, 0x1F], [0x1F300, 0x1FAFF], [0x20000, 0x2A6DF], [0x10330, 0x10FFF]];
function one(set) { var c = set[0] + rnd(set[1] - set[0] + 1); return String.fromCodePoint(c); }
function text(set, other) { var s = '', n = rnd(6); while (n--) s += one(rnd(4) ? set : rnd(2) ? other : sets[2]); return s; }
var out = []; for (var line = 0; line < 200; line++) { var h = [2166136261]; for (var k = 0; k < 500; k++) { var set = sets[rnd(sets.length)], other = sets[rnd(sets.length)], a = text(set, other), b = text(set, other); if (rnd(3) === 0) b = a + b; if (rnd(4) === 0) { b = [...a]; b.splice(rnd(b.length + 1), 1, one(rnd(2) ? set : sets[2])); b = b.join(''); } put(h, a.localeCompare(b, 'en') + 1); } out.push(h[0].toString(16)); } print(out.join('\n'));

// marks.txt, on its own
function put(h, x) { h[0] = Math.imul(h[0] ^ (x & 255), 16777619) >>> 0; h[0] = Math.imul(h[0] ^ (x >>> 8), 16777619) >>> 0; }
var seed = 1; function rnd(n) { seed = (Math.imul(seed, 1103515245) + 12345) >>> 0; return (seed >>> 8) % n; }
var marks = [[0x300, 0x36F], [0x591, 0x5BD], [0x64B, 0x65F], [0xE38, 0xE3A], [0xE48, 0xE4B], [0xF71, 0xF84], [0x20D0, 0x20F0], [0x3099, 0x309A], [0x1D165, 0x1D169]], starters = [0x61, 0xE9, 0x5D0, 0x628, 0xE01, 0xF40, 0x304B];
function one(set) { return set[0] + rnd(set[1] - set[0] + 1); }
var out = []; for (var line = 0; line < 40; line++) { var h = [2166136261]; for (var k = 0; k < 50; k++) { var set = marks[rnd(9)], other = marks[rnd(9)], a = [starters[rnd(7)]], n = 1 + rnd(255); while (n--) a.push(one(rnd(4) ? set : other)); var b = a.slice(), at = 1 + rnd(a.length - 1), how = rnd(4); if (how === 0) b[at] = one(set); else if (how === 1) b.splice(at, 0, one(other)); else if (how === 2) { var to = 1 + rnd(a.length - 1), c = b[at]; b[at] = b[to]; b[to] = c; } a.push(0x78); b.push(rnd(2) ? 0x78 : 0x58); put(h, String.fromCodePoint(...a).localeCompare(String.fromCodePoint(...b), 'en') + 1); } out.push(h[0].toString(16)); } print(out.join('\n'));

// languages.txt, regions.txt, scripts.txt and mixed.txt, each on its own after these lines
function put(h, x) { h[0] = Math.imul(h[0] ^ (x & 255), 16777619) >>> 0; h[0] = Math.imul(h[0] ^ (x >>> 8), 16777619) >>> 0; }
var seed = 1; function rnd(n) { seed = (Math.imul(seed, 1103515245) + 12345) >>> 0; return (seed >>> 8) % n; }
var AZ = 'abcdefghijklmnopqrstuvwxyz', letters = (n) => { var all = ['']; while (n--) all = all.flatMap((x) => [...AZ].map((c) => x + c)); return all; };
function add(h, s) { for (var i = 0; i < s.length; i++) put(h, s.charCodeAt(i)); }
function forms(h, tag) { var l = new Intl.Locale(tag); add(h, tag + ' ' + l + ' ' + l.maximize() + ' ' + l.minimize() + '\n'); }
function line(name, tags) { var h = [2166136261]; tags.forEach((tag) => forms(h, tag)); print(name, h[0].toString(16)); }

// languages.txt
[...AZ].forEach((c) => line(c, letters(1).concat(letters(2)).map((x) => c + x)));

// regions.txt
['und', 'en', 'sr', 'zh', 'ar', 'hy', 'uk', 'es', 'nl', 'uz', 'pa', 'xx'].forEach((l) => { line(l + ' letters', letters(2).map((r) => l + '-' + r)); var n = []; for (var i = 0; i < 1000; i++) n.push(l + '-' + String(i).padStart(3, '0')); line(l + ' digits', n); });

// scripts.txt
[...AZ].forEach((c) => line(c, letters(3).map((x) => 'en-' + c + x)));

// mixed.txt
var scripts = 'Adlm Arab Armn Beng Bopo Brai Cans Cher Copt Cyrl Deva Ethi Geor Goth Grek Gujr Guru Hang Hani Hans Hant Hebr Hira Hmng Jpan Kana Khmr Knda Kore Laoo Latn Mlym Mong Mymr Nkoo Olck Orya Qaai Runr Shaw Sinh Syrc Taml Telu Tfng Thaa Thai Tibt Vaii Yiii Zinh Zsye Zxxx Zyyy Zzzz'.split(' ');
var two = letters(2), three = letters(3), pick = (l) => l[rnd(l.length)];
for (var i = 0; i < 40; i++) { var tags = []; for (var j = 0; j < 1000; j++) { var tag = rnd(5) ? pick(two) : rnd(4) ? pick(three) : 'und'; if (rnd(3)) tag += '-' + pick(scripts); if (rnd(4)) tag += '-' + (rnd(5) ? pick(two) : String(rnd(1000)).padStart(3, '0')); tags.push(tag); } line(i, tags); }

// fallback.txt
['und-Latn', 'und-Zzzz', 'xx-Zzzz', 'abcde', 'jaw'].forEach((l) => { line(l + ' letters', letters(2).map((r) => l + '-' + r)); var n = []; for (var i = 0; i < 1000; i++) n.push(l + '-' + String(i).padStart(3, '0')); line(l + ' digits', n); });
