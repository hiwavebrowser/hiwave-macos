//! What reviews found, kept as programs.
use super::*;

/// What the first review of this code found, and what stood next to it. The fork answers some of these as Chrome
/// does and some not, so the expected text of every one is what Chrome for Testing 148.0.7778.216 printed: a later
/// parameter used from a function inside an earlier default, the order `sort` asks its comparator in (V8's merge
/// sort, to 2,000 elements), `join` of an array inside itself, `new.target` through a bound function, the text of
/// functions in native code, the accessors behind `caller` and `arguments`, and `delete` of a global `var` in a
/// program that runs as an indirect `eval`.
const REVIEWED_AS_CHROME: &[(&str, &str)] = &[
    (
        "function f(a = (() => b)(), b = 1) { return a; } try { print(f()); } catch (e) { print(e.name); }",
        "ReferenceError\n# ok\n",
    ),
    (
        "function f(a = (() => { b = 5; })(), b = 1) { return b; } try { print(f()); } catch (e) { print(e.name); }",
        "ReferenceError\n# ok\n",
    ),
    (
        "function f(a = () => b, b = 1) { return a(); } print(f(), f(undefined, 7)); function g(a = () => { b = 9; }, b = 1) { a(); return b; } print(g()); function h(a = b, b = 1) { return a; } try { h(); } catch (e) { print(e.name); } print(h(3)); function k(a = a) { return a; } try { k(); } catch (e) { print(e.name); } print(k(4));",
        "1 7\n9\nReferenceError\n3\nReferenceError\n4\n# ok\n",
    ),
    (
        "function f(a, b = () => a, c = b()) { a = 'changed'; return [b(), c, arguments.length, arguments[0]].join(); } print(f('x'), f('x', undefined, 'given')); function g(a = 1, b = a + 1, c = a + b) { var a; return [a, b, c].join(); } print(g(), g(5), g(5, 1), g.length); function h(x, y = (x = 'set by default', 2)) { return x + y; } print(h('orig'), h('orig', 3));",
        "changed,x,1,x changed,given,3,x\n1,2,3 5,6,11 5,1,6 0\nset by default2 orig3\n# ok\n",
    ),
    (
        "print([2, 1, 3].sort((a, b) => a > b).join());",
        "2,1,3\n# ok\n",
    ),
    (
        "var a = [1]; a.push(a); a.push(2); print('' + a); var b = [1, [2, 3]]; b[1].push(b); print(b.join('-')); var c = []; c[0] = c; print('[' + c.join() + ']', '[' + c.toString() + ']');",
        "1,,2\n1-2,3,\n[] []\n# ok\n",
    ),
    (
        "function F() { this.nt = new.target; } var b = F.bind(); b.prototype = F.prototype; class X extends b {} var x = new X; print(x instanceof X, x.nt === X, new b().nt === F, Object.getPrototypeOf(new b()) === F.prototype);",
        "true true true true\n# ok\n",
    ),
    (
        "print((function foo() {}).bind().toString());",
        "function () { [native code] }\n# ok\n",
    ),
    (
        "var x = 1; print(delete this.x, typeof x, 'x' in this);",
        "true undefined false\n# ok\n",
    ),
    (
        "var seed = 1; function rnd(n) { seed = seed * 16807 % 2147483647; return seed % n; } function make(n, shape) { var a = []; for (var i = 0; i < n; i++) a.push(shape === 0 ? rnd(n) : shape === 1 ? i : shape === 2 ? n - i : shape === 3 ? i % 7 : shape === 4 ? (i % 2 ? n - i : i) : rnd(4)); return a; } function run(n, shape, kind) { var a = make(n, shape), h = 0, calls = 0; a.sort(function (x, y) { calls++; h = (h * 31 + x * 7 + y) % 1000003; return kind === 0 ? x - y : kind === 1 ? x > y : kind === 2 ? x < y : kind === 3 ? -1 : kind === 4 ? 1 : kind === 5 ? rnd(3) - 1 : kind === 6 ? NaN : y - x; }); var r = 0; for (var i = 0; i < a.length; i++) r = (r * 131 + a[i]) % 1000003; return calls * 7 + h * 3 + r; } var sizes = [0, 1, 2, 3, 4, 5, 7, 8, 9, 10, 16, 31, 32, 33, 63, 64, 65, 66, 100, 127, 128, 129, 130, 200, 255, 256, 257, 300]; for (var s = 0; s < sizes.length; s++) { var line = []; for (var kind = 0; kind < 8; kind++) { var t = 0; for (var shape = 0; shape < 6; shape++) t = (t * 17 + run(sizes[s], shape, kind)) % 1000000007; line.push(t); } print(sizes[s], line.join(' ')); }",
        "0 0 0 0 0 0 0 0 0\n1 4914 4915 4913 4915 4914 4914 4915 4916\n2 234688152 235326998 45066450 239906542 45066294 246184594 45066294 246224352\n3 290617533 965555557 352773348 127227799 578390306 933034530 609610669 265028328\n4 362978854 393569852 983761733 741692651 289782886 394967178 78130778 327344924\n5 202032796 745946272 375029757 103095696 488049767 263287565 184431976 892394625\n7 711426576 713149050 973161378 394310332 889081594 823513133 965695168 234875830\n8 539418449 775814989 838591434 631894527 457805603 864121119 20426695 485440311\n9 342308129 675987215 179196115 163978276 7779428 258787078 550543299 312424436\n10 201779043 375516323 228107286 617848654 87831855 80520592 441181206 874129246\n16 415442749 178630695 803283489 151177217 482188000 906718840 487254533 352398800\n31 338264974 294134964 732533698 408008222 826667331 693577702 103299722 465199118\n32 170104150 295435868 561978231 657123550 633879324 242032519 108059948 1327006\n33 721489481 672731704 925525940 173833959 808768872 107081201 73029715 831036404\n63 146116056 610995452 900588171 568933702 337931726 25654645 484829979 553188145\n64 68300379 774321275 304985939 153802726 488398716 27748568 583663569 262396545\n65 292275540 233110727 795502562 108111224 813120737 193734919 772889108 704765735\n66 164626265 95918847 68095368 639818557 246189056 245393226 389813586 82866294\n100 342293930 958128934 666898072 777450378 867196722 748663387 343656806 290847486\n127 572174402 818029307 537942727 673022324 551135636 767475802 755872685 688773366\n128 171481487 292533213 645763275 994700058 128426874 426933856 269001260 300698762\n129 691944699 327548028 466135618 544842637 246191392 33056640 490119854 867295797\n130 379113688 277073460 735158410 468224916 986309015 825699176 374451079 580386853\n200 77507186 874466599 910926898 151635858 617649761 858814187 422106568 455578506\n255 854324796 459441751 883605812 582990084 442264624 47959307 351339487 880015995\n256 89716256 201324395 937509049 51427098 534009326 739656454 458727346 778264227\n257 977776554 110501845 260048623 832708179 165292528 188771359 21649837 570862580\n300 618379610 10126588 278342780 834435468 293708258 65675545 100121390 886027232\n# ok\n",
    ),
    (
        "var seed = 7; function rnd(n) { seed = seed * 16807 % 2147483647; return seed % n; } function run(n, kind) { var a = []; for (var i = 0; i < n; i++) a.push(kind === 2 ? (rnd(10) < 8 ? i : rnd(n)) : rnd(n)); var h = 0, calls = 0; a.sort(function (x, y) { calls++; h = (h * 31 + x * 7 + y) % 1000003; return kind === 0 ? x - y : kind === 1 ? x > y : kind === 2 ? x - y : rnd(3) - 1; }); var r = 0; for (var i = 0; i < a.length; i++) r = (r * 131 + a[i]) % 1000003; return calls + ':' + h + ':' + r; } var sizes = [500, 1000, 1024, 2000]; for (var s = 0; s < sizes.length; s++) print(sizes[s], run(sizes[s], 0), run(sizes[s], 1), run(sizes[s], 2), run(sizes[s], 3));",
        "500 3774:305486:600334 499:485251:910877 3086:860674:514159 3290:692353:222140\n1000 8626:38953:668441 999:504518:261492 6772:750676:168416 7186:872757:793736\n1024 8914:131044:896044 1023:686621:290263 6669:307525:149042 6907:872813:120160\n2000 19279:892996:772363 1999:861024:556792 14363:222459:696752 15346:334546:286185\n# ok\n",
    ),
    (
        "var log = []; function o(name) { return { toString: function () { log.push(name); return name; } }; } var a = [o('d'), undefined, o('b'), , o('a'), 3, 'c', null, 10, 9, o('b')]; a.sort(); print(a.length, a.map(function (x) { return '' + x; }).join(), 3 in a, 9 in a, 10 in a, a[9], log.join(''));",
        "11 10,3,9,a,b,b,c,d,null,undefined, true true false undefined bdababdbdababbbdbabbd\n# ok\n",
    ),
    (
        "var people = []; for (var i = 0; i < 70; i++) people.push({ k: i * 7 % 5, i: i }); people.sort(function (p, q) { return p.k - q.k; }); print(people.map(function (p) { return p.k + '.' + p.i; }).join(' '));",
        "0.0 0.5 0.10 0.15 0.20 0.25 0.30 0.35 0.40 0.45 0.50 0.55 0.60 0.65 1.3 1.8 1.13 1.18 1.23 1.28 1.33 1.38 1.43 1.48 1.53 1.58 1.63 1.68 2.1 2.6 2.11 2.16 2.21 2.26 2.31 2.36 2.41 2.46 2.51 2.56 2.61 2.66 3.4 3.9 3.14 3.19 3.24 3.29 3.34 3.39 3.44 3.49 3.54 3.59 3.64 3.69 4.2 4.7 4.12 4.17 4.22 4.27 4.32 4.37 4.42 4.47 4.52 4.57 4.62 4.67\n# ok\n",
    ),
    (
        "var a = [5, 3, 8, 1, 9, 2, 7]; var n = 0; try { a.sort(function (x, y) { if (++n === 4) throw new RangeError('stop'); return x - y; }); } catch (e) { print(e.name, a.join(), n); } var b = [5, 3, 8, 1, 9, 2, 7]; b.sort(function (x, y) { b.length = 2; b[10] = 'x'; return x - y; }); print(b.length, b.join()); var c = [3, 1, 2]; print(c.sort(function () { return { valueOf: function () { return -1; } }; }).join(), c.sort(function () { return '1'; }).join(), c.sort(function () { return undefined; }).join(), c.sort(function () { return null; }).join(), [3, 1, 2].sort(function (x, y) { return x < y ? -Infinity : Infinity; }).join()); var like = { length: 4, 0: 'c', 1: 'a', 3: 'b' }; Array.prototype.sort.call(like); print(Object.keys(like).join(), like[0], like[1], like[2], 3 in like);",
        "RangeError 5,3,8,1,9,2,7 4\n11 1,2,3,5,7,8,9,,,,x\n2,1,3 2,1,3 2,1,3 2,1,3 1,2,3\n0,1,2,length a b c false\n# ok\n",
    ),
    (
        "function f() { 'use strict'; return arguments; } var a = f(1); var d = Object.getOwnPropertyDescriptor(a, 'callee'); var t = Object.getOwnPropertyDescriptor(Function.prototype, 'caller').get; print(typeof d.get, d.get === d.set, d.get === t, d.enumerable, d.configurable, 'value' in d, Object.getOwnPropertyNames(a)); try { a.callee; } catch (e) { print(e.name); } print(delete a.callee, a.hasOwnProperty('callee')); try { Object.defineProperty(a, 'callee', {value: 1}); } catch (e) { print(e.name); }",
        "function true false false false false 0,length,callee\nTypeError\nfalse true\nTypeError\n# ok\n",
    ),
    (
        "function g(a = 1) { var d = Object.getOwnPropertyDescriptor(arguments, 'callee'); return (d.get === Object.getOwnPropertyDescriptor(Function.prototype, 'caller').get) + ':' + d.configurable; } print(g());",
        "false:false\n# ok\n",
    ),
    (
        "var d = Object.getOwnPropertyDescriptor(Function.prototype, 'caller'), a = Object.getOwnPropertyDescriptor(Function.prototype, 'arguments'); print(typeof d.get, typeof d.set, d.get === d.set, d.enumerable, d.configurable, d.get === a.get, d.set === a.set, a.get === a.set, a.enumerable, a.configurable, d.get.name, d.set.name, a.get.name, a.set.name, d.get.length, d.set.length, a.get.length, a.set.length, Object.isFrozen(d.get), Object.isExtensible(d.get), Object.getOwnPropertyNames(d.get).join(), Object.getPrototypeOf(d.get) === Function.prototype, 'prototype' in d.get, '' + d.get, '' + a.set); function f() { 'use strict'; return Object.getOwnPropertyDescriptor(arguments, 'callee'); } var c = f(); print(Object.isFrozen(c.get), c.get.name === '', c.get.length, Object.getOwnPropertyNames(c.get).join(), '' + c.get); try { c.get(); } catch (e) { print(e.name); } try { new c.get(); } catch (e) { print(e.name); }",
        "function function false false true false false false false true get caller set caller get arguments set arguments 0 1 0 1 false true length,name true false function get caller() { [native code] } function set arguments() { [native code] }\ntrue true 0 length,name function () { [native code] }\nTypeError\nTypeError\n# ok\n",
    ),
    (
        "print('' + Math.max, (function foo() {}).bind().toString(), Object.getOwnPropertyDescriptor(Object.prototype, '__proto__').get.toString(), Function.prototype.toString(), (function () {}).bind().bind().toString(), '' + Object, '' + [].push); var m = Math.min; Object.defineProperty(m, 'name', { value: 'renamed' }); print('' + m, m.name); delete m.name; print('' + m, m.name === '', '' + Error, '' + TypeError, Function.prototype.toString.call(Object.prototype.hasOwnProperty));",
        "function max() { [native code] } function () { [native code] } function get __proto__() { [native code] } function () { [native code] } function () { [native code] } function Object() { [native code] } function push() { [native code] }\nfunction min() { [native code] } renamed\nfunction min() { [native code] } true function Error() { [native code] } function TypeError() { [native code] } function hasOwnProperty() { [native code] }\n# ok\n",
    ),
    (
        "function L(a) { var log = []; a.sort(function (x, y) { log.push(x + '' + y); return x - y; }); return a.join('') + ':' + log.join(','); } print(L([1, 2, 3]), L([3, 2, 1]), L([2, 1, 3]), L([2, 3, 1]), L([1, 3, 2]), L([3, 1, 2]), L([1, 2]), L([2, 1]), L([1, 2, 3, 4]), L([4, 3, 2, 1]), L([2, 4, 1, 3]), L([3, 1, 4, 2, 5]), L([5, 1, 4, 2, 3]));",
        "123:21,32 123:23,13,12 123:12,32 123:32,13,12 123:31,23,21 123:13,23,21 12:21 12:12 1234:21,32,42,43 1234:34,24,23,13,12 1234:42,14,12,32,34 12345:13,43,23,21,53,54 12345:15,45,41,24,21,34,32\n# ok\n",
    ),
    (
        "function C(n, down) { var a = [], c = 0; for (var i = 0; i < n; i++) a.push(down ? n - i : i); a.sort(function (x, y) { c++; return x - y; }); return c; } var up = [], dn = []; for (var n = 2; n <= 140; n++) { up.push(C(n, false)); dn.push(C(n, true)); } print(up.join(' ')); print(dn.join(' '));",
        "1 2 4 6 8 10 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33 34 35 36 37 38 39 40 41 42 43 44 45 46 47 48 49 50 51 52 53 54 55 56 57 58 59 60 61 62 63 64 65 66 67 68 69 70 71 72 73 74 75 76 77 78 79 80 81 82 83 84 85 86 87 88 89 90 91 92 93 94 95 96 97 98 99 100 101 102 103 104 105 106 107 108 109 110 111 112 113 114 115 116 117 118 119 120 121 122 123 124 125 126 127 128 129 130 131 132 133 134 135 136 137 138 139\n1 3 5 8 11 14 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33 34 35 36 37 38 39 40 41 42 43 44 45 46 47 48 49 50 51 52 53 54 55 56 57 58 59 60 61 62 63 64 65 66 67 68 69 70 71 72 73 74 75 76 77 78 79 80 81 82 83 84 85 86 87 88 89 90 91 92 93 94 95 96 97 98 99 100 101 102 103 104 105 106 107 108 109 110 111 112 113 114 115 116 117 118 119 120 121 122 123 124 125 126 127 128 129 130 131 132 133 134 135 136 137 138 139\n# ok\n",
    ),
];

#[test]
fn what_the_review_found_answers_as_chrome_does() {
    for (source, expected) in REVIEWED_AS_CHROME {
        for stress in [0, 1] {
            let got = on_script_thread(move || SgEngine::with_stress(stress).try_run(source).map(|o| o.render()));
            assert_eq!(got.as_deref(), Ok(*expected), "stress {stress}: {source}");
        }
    }
}
