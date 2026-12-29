use rustkit_js::{JsRuntime, JsValue};

fn eval(src: &str) -> Result<String, String> {
    let mut ctx = JsRuntime::new().unwrap();
    ctx.evaluate_script(src)
        .map(|v| match v { JsValue::Number(n) => n.to_string(), other => panic!("{other:?}") })
        .map_err(|e| e.to_string())
}

#[test]
fn let_can_bind_the_name_of() {
    assert_eq!(eval("let of = 3; of + 1"), Ok("4".to_string()));
    assert_eq!(eval("let a = 1; let of = 2; a + of"), Ok("3".to_string()));
    assert_eq!(eval("let of=e=>e*2; of(4)"), Ok("8".to_string()));
    assert_eq!(eval("let of; of = 5; of"), Ok("5".to_string()));
    assert_eq!(eval("let [of] = [9]; of"), Ok("9".to_string()));
}

#[test]
fn a_for_loop_can_bind_the_name_of() {
    assert_eq!(eval("var n = 0; for (let of = 0; of < 3; of++) { n += of; } n"), Ok("3".to_string()));
}

#[test]
fn the_other_declaration_forms_and_for_of_still_work() {
    assert_eq!(eval("var of = 1; const o2 = 2; of + o2"), Ok("3".to_string()));
    assert_eq!(eval("var s = 0; for (let x of [1, 2, 3]) { s += x; } s"), Ok("6".to_string()));
    assert_eq!(eval("let get = 1, set = 2, from = 3, as = 4; get + set + from + as"), Ok("10".to_string()));
}

#[test]
fn of_can_be_exported_by_a_module() {
    sg_bytecode::compile_module("let of = e => { if (e) { let t; return t; } return e; }; export { of };", 512 * 1024).expect("module");
}
