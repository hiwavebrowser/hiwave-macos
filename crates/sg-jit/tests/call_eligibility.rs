use sg_jit::compile::is_fast_callable;

#[test]
fn lexical_calls_can_use_the_cache_but_rest_still_needs_preparation() {
    let main = sg_bytecode::compile("var f = x => this.n + x; var g = (...xs) => xs.length;", 1 << 16).unwrap();
    assert_eq!(main.functions.len(), 2);
    assert!(main.functions[0].flags.arrow && main.functions[0].flags.this);
    assert!(is_fast_callable(&main.functions[0]));
    assert!(!is_fast_callable(&main.functions[1]));
}
