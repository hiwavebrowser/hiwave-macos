use rustkit_js::{JsRuntime, JsValue};

#[test]
fn only_the_collection_itself_has_html_dda_semantics() {
    let mut rt = JsRuntime::new().unwrap();
    rt.register_html_dda_function("makeAll").unwrap();
    let result = rt.evaluate_script(r#"
        const all = makeAll(), child = Object.create(all), wrapped = new Proxy(all, {});
        all.answer = 42;
        typeof all === "undefined" && !all && !Boolean(all) &&
        all == null && null == all && all == undefined && undefined == all &&
        all !== null && all !== undefined && all !== makeAll() &&
        (all ?? 1) === all && all?.answer === 42 && JSON.stringify(all) === undefined &&
        !!child && child != null && typeof child === "object" &&
        !!wrapped && wrapped != null && typeof wrapped === "function"
    "#).unwrap();
    assert!(matches!(result, JsValue::Boolean(true)), "{result:?}");
}
