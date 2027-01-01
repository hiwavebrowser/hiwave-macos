//! `DomBindings::set_media_time`: an element's position, told without the rest of its state.

use super::*;

fn read(b: &DomBindings, script: &str) -> String {
    match b.evaluate(&format!("String({script})")).unwrap() {
        JsValue::String(s) => s,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_position_alone_changes_and_script_goes_before_it() {
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    let document = Rc::new(Document::parse_html("<html><body><video></video></body></html>").unwrap());
    let node = document.get_elements_by_tag_name("video")[0].id.raw();
    b.set_document(document).unwrap();
    b.evaluate("var v = document.querySelector('video');").unwrap();
    assert!(!b.set_media_time(node, 1.5).unwrap(), "there is no state yet");
    assert_eq!(read(&b, "v.currentTime"), "0");
    let state = r#"{"rs":4,"ns":1,"duration":9,"src":"","error":null,"w":0,"h":0,"buffered":[[0,9]],"seekable":[[0,9]],"paused":false,"seeking":false,"ended":false,"t":1,"seq":0,"mse":null}"#;
    b.fire_media_event(node, None, Some(state)).unwrap();
    assert!(b.set_media_time(node, 1.5).unwrap());
    assert_eq!(read(&b, "[v.currentTime, v.duration, v.paused, v.readyState, v.buffered.end(0)]"), "1.5,9,false,4,9");
    // A seek the engine has not seen: the position script set is what it reads.
    b.evaluate("v.currentTime = 7").unwrap();
    assert!(b.set_media_time(node, 1.6).unwrap());
    assert_eq!(read(&b, "[v.currentTime, v.seeking]"), "7,true");
}
