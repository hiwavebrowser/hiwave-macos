//! Functions that name more different numbers and strings than a function's short constant index reaches: a
//! script that carries its data as one literal. Each program has more than 65,536 of them in one function and few
//! places that remember anything, so it says one thing.
use super::*;

fn programs() -> Vec<String> {
    let doubles: String = (0..70_000).map(|i| format!("{i}.5,")).collect();
    let strings: String = (0..70_000).map(|i| format!("'s{i}',")).collect();
    // Keys past the short index: plain names, keys that are indices, keys that only look like them, a function
    // that takes its key as its name, and a key given twice.
    let keyed: String = (0..3000).map(|i| format!("k{i}: 'v{i}', ")).collect();
    let odd = "'7': 'seven', '-0': 'minus', '1.5': 'half', '4294967295': 'big', '': 'empty', f: function () {}, \
               g: () => 1, c: class {}, k5: 'again', 3: 'three', 'two words': 2.25, [`t${1}`]: 'made'";
    let show = "function show(o) { var k = Object.keys(o); return k.length + ' ' + k.slice(0, 4) + ' ' + k.slice(-9) + ' ' + \
                o.k5 + o.k2999 + o[7] + o['-0'] + o[1.5] + o[4294967295] + o[''] + o[3] + o['two words'] + o.t1 + ' ' + \
                o.f.name + '|' + o.g.name + '|' + o.c.name; }";
    vec![
        // Numbers, at the top of a script.
        format!("var a = [{doubles}]; var s = 0; for (var i = 0; i < a.length; i++) s += a[i]; print(a.length, a[0], a[65535], a[65536], a[69999], s);"),
        // Strings, in a function that runs twice.
        format!("function make() {{ return [{strings}]; }} var a = make(), b = make(); b[65536] = 0; \
                 print(a.length, a[0], a[65535], a[65536], a[69999], a.join('').length, b[65536], a[69999] === b[69999]);"),
        // An object literal whose keys and values are all past the short index.
        format!("{show} var pad = [{doubles}]; var o = {{{keyed}{odd}}}; print(pad.length, show(o));"),
        // The same in a function that runs twice; the numbers after the strings, negative and used in arithmetic.
        format!("{show} function make() {{ var pad = [{strings}]; var o = {{{keyed}{odd}}}; return [o, -70000.25 + pad.length, 1e300 * 70001.5, 'x' + 'tail70002']; }} \
                 var one = make(), two = make(); one[0].k7 = 0; print(show(one[0]), one[1], one[2], one[3], two[0].k7, one[0] === two[0]);"),
    ]
}

/// Run by `cargo test -p sg-engine --test sg_chrome148`, on the reference store and on the browser's.
#[test]
fn functions_with_more_constants_than_the_short_index_answer_as_chrome_does() {
    as_chrome_unmoved("MANY_CONSTANTS", programs());
}
