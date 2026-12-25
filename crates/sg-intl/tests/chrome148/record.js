// The programs that made characters.txt and texts.txt, run in Chrome for Testing 148.0.7778.216 with `print` as in the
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
