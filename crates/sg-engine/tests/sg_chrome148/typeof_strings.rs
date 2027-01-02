//! What `typeof` gives is a string like any other: equal to a literal and to a built string of the same text,
//! a key, a case of a switch, a member of a set, whatever way it was made.
use super::*;

fn programs() -> Vec<String> {
    let values = "var values = [undefined, null, true, 0, -0, 1.5, NaN, 10n, 'text', '', Symbol('s'), Symbol.iterator, {}, [], \
                  function () {}, () => 1, class {}, Math.max, new Date(0), /x/, new Map(), new Proxy({}, {}), new Proxy(function () {}, {}), \
                  Object(1), Object('s'), Object(10n), Object(Symbol()), globalThis, JSON, async function () {}, function* () {}];";
    [
        // Against literals, both ways round, strictly and loosely, three times each so that a place is used again.
        "var names = ['undefined', 'object', 'boolean', 'number', 'bigint', 'string', 'symbol', 'function']; \
         for (var round = 0; round < 3; round++) { var out = []; for (var v of values) { var t = typeof v; \
           out.push((t === 'undefined') + 0 + (t === 'object') * 2 + ('boolean' === t) * 3 + (t == 'number') * 4 + (t === 'bigint') * 5 + \
             ('string' == t) * 6 + (t === 'symbol') * 7 + (t === 'function') * 8, names.indexOf(t), t !== 'object', t != 'function'); } print(out.join()); }",
        // Against built strings of the same text, against each other, and through Object.is and a switch.
        "var built = ['unde' + 'fined', ['ob', 'ject'].join(''), String('boolean'), 'xnumber'.slice(1), `big${'int'}`, 'STRING'.toLowerCase(), \
           'symbol '.trim(), 'function'.concat('')]; var out = []; \
         for (var v of values) { var t = typeof v, hit = -1; for (var i = 0; i < built.length; i++) if (t === built[i] && built[i] == t && Object.is(t, built[i])) hit = i; \
           var by; switch (t) { case 'undefined': by = 'u'; break; case 'object': by = 'o'; break; case 'boolean': by = 'b'; break; case 'number': by = 'n'; break; \
             case 'bigint': by = 'i'; break; case 'string': by = 's'; break; case 'symbol': by = 'y'; break; case 'function': by = 'f'; break; default: by = '?'; } \
           out.push(hit + by + (typeof v === typeof v) + (typeof v !== typeof values[3])); } print(out.join());",
        // As a key, a member, and a string to work on.
        "var count = {}, seen = new Set(), map = new Map(), out = []; \
         for (var v of values) { var t = typeof v; count[t] = (count[t] || 0) + 1; seen.add(t); map.set(t, (map.get(t) || '') + t.length); \
           out.push(t.length, t[0], t.charCodeAt(1), t + '!', t.toUpperCase(), t < 'o', JSON.stringify(t)); } \
         print(JSON.stringify(count), [...seen].join(), [...map].join('|'), out.join()); print(Object.keys(count).join(), count.object, 'number' in count, count.hasOwnProperty('function'));",
        // Of things that are not there, and of typeof itself.
        "print(typeof nothing, typeof nothing === 'undefined', typeof typeof 1, typeof typeof nothing === 'string', typeof (typeof 1 + 1), typeof null === 'object'); \
         function kind(x) { return typeof x === 'number' ? 'n' : typeof x === 'string' ? 's' : typeof x == 'function' ? 'f' : typeof x; } \
         var out = []; for (var i = 0; i < 40; i++) out.push(kind([1, 'a', kind, null, undefined, 2n, Symbol(), true][i % 8])); print(out.join(''));",
    ]
    .iter()
    .map(|body| format!("{values} {body}"))
    .collect()
}

/// Run by `cargo test -p sg-engine --test sg_chrome148`, on the reference store and on the browser's.
#[test]
fn the_strings_typeof_gives_answer_as_chrome_does() {
    as_chrome("TYPEOF", programs());
}
