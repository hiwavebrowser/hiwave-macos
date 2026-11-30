//! MEM-SPEEDO local probe (not for merge).
use rustkit_js::JsRuntime;

#[test]
fn probe_a_dropped_realm_with_nothing_in_it() {
    let mut rt = JsRuntime::new().unwrap();
    for _ in 0..3 {
        let r = rt.create_realm().unwrap();
        rt.drop_realm(r);
    }
    eprintln!("PROBE js-empty: {}", rustkit_js::mem_diag::line(true));
    let r = rt.create_realm().unwrap();
    let outer = rt.enter_realm(r);
    rt.evaluate_script("globalThis.big = new Array(1000).fill(1); 1").unwrap();
    rt.enter_realm(outer);
    rt.drop_realm(r);
    eprintln!("PROBE js-script: {}", rustkit_js::mem_diag::line(true));
}
