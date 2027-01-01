//! Functions with more places that remember something than a function has slots to remember in: a script that
//! carries its data as one literal, a long run of calls. Each program has more than 65,535 such places in one
//! function and stays under every other limit (few different names and numbers), so it says one thing.
use super::*;

/// `count` objects of `width` properties each, in one array literal.
fn table(count: usize, width: usize) -> String {
    let mut s = String::from("[");
    for i in 0..count {
        s.push('{');
        for j in 0..width {
            s.push_str(&format!("p{j}:{},", (i * 7 + j) % 1000));
        }
        s.push_str("},");
    }
    s.push(']');
    s
}

fn programs() -> Vec<String> {
    let sum = "function sum(t) { var s = 0; for (var i = 0; i < t.length; i++) for (var k in t[i]) s += t[i][k]; return s; }";
    // Reads and writes by name on objects of two shapes by turns, and arithmetic on numbers and strings by turns:
    // what one of these places learns must not be used by another.
    let turns: String = (0..9000)
        .map(|i| format!("s += a.x; s += b.x; a.y = s % 7; b.y = {i}; s += a.y + b.y; t = -t; u = u + 'q'.length; s += t + (u % 3); "))
        .collect();
    let calls: String = (0..40_000).map(|i| format!("e({});", i % 10)).collect();
    vec![
        // The data of a page as one literal at the top of a script: 700 objects of 100 properties.
        format!("{sum} var t = {}; print(t.length, Object.keys(t[699]).length, t[0].p0, t[699].p99, sum(t));", table(700, 100)),
        // The same inside a function that runs twice, and the two results are apart.
        format!("{sum} function make() {{ return {}; }} var one = make(), two = make(); one[5].p5 = -1; print(one.length, sum(one), sum(two), one[5] === two[5]);", table(3000, 24)),
        // A long run of calls of a global function, at the top and in a function that runs twice.
        format!("var n = 0; function e(x) {{ n += x; }} {calls} print(n); function again() {{ {calls} return n; }} print(again(), again());"),
        // A global that changes in the middle of such a run.
        format!("var n = 0; function e(x) {{ n += x; }} function run() {{ {calls} e = function (x) {{ n -= x; }}; {calls} return n; }} print(run(), run());"),
        // Property reads, writes and arithmetic past the last slot, run twice with the shapes exchanged.
        format!("function run(a, b) {{ var s = 0, t = 1, u = 0; {turns} return s + '|' + t + '|' + u + '|' + a.y + '|' + b.y; }} \
                 print(run({{x: 1, y: 0}}, {{y: 0, x: 2, z: 0}})); print(run({{y: 0, x: 2, z: 0}}, {{x: 1.5, y: 0}})); \
                 var g = {{get x() {{ return 3; }}, set y(v) {{}}, get y() {{ return 4; }}}}; var r = run(g, {{x: 'str', y: 0}}); print(r.length, r.slice(0, 40), r.slice(-40));"),
    ]
}

/// Run by `cargo test -p sg-engine --test sg_chrome148`, on the reference store and on the browser's.
#[test]
fn functions_with_more_places_than_slots_answer_as_chrome_does() {
    as_chrome_unmoved("MANY_PLACES", programs());
}
