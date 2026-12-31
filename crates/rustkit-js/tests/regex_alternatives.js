// What regex_alternatives.rs asks: `ask(name, n)` for each name and a list of `n` alternatives.
function show(v) { return JSON.stringify(v, function (k, x) { return x === undefined ? 'undefined' : x; }); }
function run(re, s) { var m = re.exec(s); return m && [m.index, m[0], m.slice(1).map(function (x, i) { return x === undefined ? '' : i + 1 + '=' + x; }).filter(Boolean).join()]; }
function list(n, f) { var a = []; for (var i = 0; i < n; i++) a.push(f(i)); return a; }
function word(i) { return 'w' + i + ';'; }
function some(n) { return [0, 1, n >> 1, (n >> 1) + 1, n - 2, n - 1].filter(function (i, at, a) { return i >= 0 && i < n && a.indexOf(i) === at; }); }
var a = function (i) { return 'a'.repeat(i + 1); };
var asks = {
  'the first that fits wins': function (n) { return [run(RegExp(list(n, a).join('|')), 'a'.repeat(n)), run(RegExp(list(n, a).reverse().join('|')), 'a'.repeat(n))[1].length]; },
  'a later one is tried when what follows fails': function (n) { return some(n).map(function (i) { return run(RegExp('^(?:' + list(n, a).join('|') + ')!'), a(i) + '!')[1].length; }); },
  'captures': function (n) { var re = RegExp(list(n, function (i) { return '(' + word(i) + ')'; }).join('|')); return some(n).map(function (i) { return run(re, '..' + word(i)); }); },
  'a capture of an alternative that failed is gone': function (n) { var m = run(RegExp('^(?:' + list(n, function (i) { return '(a{' + (i + 1) + '})' + (i < n - 1 ? 'b' : ''); }).join('|') + ')$'), a(n - 1)); return [m[1].length, m[2].split('=')[0]]; },
  'backreferences': function (n) { var re = RegExp(list(n, function (i) { return '(' + word(i) + ')\\' + (i + 1) + '(?!\\d)'; }).join('|')); return some(n).map(function (i) { return run(re, word(i + 1) + word(i) + word(i)); }); },
  'one name': function (n) { var re = RegExp(list(n, function (i) { return '(?<x>' + word(i) + ')'; }).join('|') + ''), all = some(n); return all.map(function (i) { return re.exec(word(i)).groups.x; }); },
  'an empty one': function (n) { return some(n).map(function (at) { var re = list(n, word); re[at] = ''; re = RegExp('^(?:' + re.join('|') + ')'); return some(n).map(function (i) { return run(re, word(i))[1]; }).join('/'); }); },
  'lookbehind': function (n) { var re = RegExp('(?<=' + list(n, word).join('|') + ')x'), not = RegExp('(?<!' + list(n, word).join('|') + ')x'); return some(n).map(function (i) { return [run(re, 'x' + word(i) + 'x')[0], run(not, word(i) + 'xx')[0]].join(); }); },
  'lookahead': function (n) { var re = RegExp('\\b(?!' + list(n, word).join('|') + ')w\\d+;', 'g'); return list(n + 2, word).join(' ').match(re); },
  'in a loop': function (n) { var re = RegExp('^(?:' + list(n, word).join('|') + ')+$'), all = list(n, word).join(''); return [re.test(all), re.test(all + 'w'), run(RegExp('(' + list(n, word).join('|') + ')*'), all)[1].length]; },
  'some turns of a loop': function (n) { return run(RegExp('(?:' + list(n, word).join('|') + '){2,3}?w'), list(n, word).join('') + list(n, word).join(''))[1]; },
  'flags': function (n) { return ['i', 'u', 'iu', 'v', 'iv', 'y'].map(function (f) { var re = RegExp(list(n, function (i) { return 'w' + i + '\u00e9;'; }).join('|'), f); return some(n).map(function (i) { return re.lastIndex = 0, +re.test('W' + i + '\u00c9;') + '' + (re.lastIndex = 0, +re.test('w' + i + '\u00e9;')); }).join('/'); }); },
  'anchored': function (n) { return [RegExp(list(n, function (i) { return '^' + word(i); }).join('|')).test('.' + word(n - 1)), RegExp(list(n, function (i) { return (i < n - 1 ? '^' : '') + word(i); }).join('|')).test('.' + word(n - 1))]; },
  'the last of them can never match': function (n) { return run(RegExp(list(n - 1, word).concat('[]').join('|')), word(n - 2)); },
};
function ask(name, n) { return show(asks[name](n)); }
