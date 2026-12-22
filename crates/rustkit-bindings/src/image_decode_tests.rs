//! An image event listener can replace its own source and immediately
//! call decode(). The two requests must settle independently.

use super::*;

fn bound() -> DomBindings {
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    b.set_document(Rc::new(Document::parse_html("<img id=i>").unwrap()))
        .unwrap();
    b.set_location(&url::Url::parse("https://example.test/").unwrap())
        .unwrap();
    b
}

fn log(b: &DomBindings) -> String {
    match b.evaluate("log.join()").unwrap() {
        JsValue::String(value) => value,
        other => panic!("unexpected decode log {other:?}"),
    }
}

#[test]
fn a_listener_decode_waits_for_the_replacement_image() {
    for key in ["src", "srcset"] {
        for first_loaded in [false, true] {
            let b = bound();
            b.evaluate(&format!(r#"
                var i=document.getElementById('i'), log=[];
                function record(name) {{
                    i.decode().then(function(){{log.push(name+'.ok')}}, function(e){{log.push(name+'.'+e.name)}});
                }}
                i.setAttribute('{key}', '/a.png');
                record('a');
                i.onload=i.onerror=function() {{
                    i.onload=i.onerror=null;
                    i.setAttribute('{key}', '/b.png');
                    record('b');
                }};
                0"#)).unwrap();
            let node = b.take_image_writes()[0];
            if first_loaded {
                b.fire_image_load(node, 40, 30, "https://example.test/a.png")
                    .unwrap();
            } else {
                b.fire_image_error(node).unwrap();
            }
            assert_eq!(b.take_image_writes(), [node]);
            assert_eq!(
                log(&b),
                "a.EncodingError",
                "{key}, first loaded = {first_loaded}"
            );
            if first_loaded {
                b.fire_image_error(node).unwrap();
                assert_eq!(log(&b), "a.EncodingError,b.EncodingError");
            } else {
                b.fire_image_load(node, 60, 20, "https://example.test/b.png")
                    .unwrap();
                assert_eq!(log(&b), "a.EncodingError,b.ok");
            }
        }
    }
}

#[test]
fn an_error_listeners_same_url_retry_owns_a_new_decode_queue() {
    let b = bound();
    b.evaluate(r#"
        var i=document.getElementById('i'), log=[];
        function record(name) {
            i.decode().then(function(){log.push(name+'.ok')}, function(e){log.push(name+'.'+e.name)});
        }
        i.src='/again.png';
        record('first');
        i.onerror=function(){i.src='/again.png';record('retry')};
        0"#).unwrap();
    let node = b.take_image_writes()[0];
    b.fire_image_error(node).unwrap();
    assert_eq!(b.take_image_writes(), [node]);
    assert_eq!(log(&b), "first.EncodingError");
    b.fire_image_load(node, 40, 30, "https://example.test/again.png")
        .unwrap();
    assert_eq!(log(&b), "first.EncodingError,retry.ok");
}
