//! Web APIs given a long string or a big file take time in line with its length. `out += c` in a loop copies all of
//! `out` each time in this engine: a million characters took minutes, as Wikipedia's stored value did (#2195).

use super::*;

/// `js` answers "true" for a million-character input within 20 s. Copied per character it takes minutes.
fn answers_in_time(js: &str) {
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    b.set_document(Rc::new(Document::parse_html("<html><body><div id=t></div></body></html>").unwrap())).unwrap();
    let began = std::time::Instant::now();
    b.evaluate(&format!("var done; (function () {{ var N = 1000000, x = 'x'.repeat(N); {js} }})()")).unwrap();
    let _ = b.run_timers(100, 100);
    let done = b.evaluate("String(done)").unwrap();
    assert!(matches!(&done, JsValue::String(s) if s == "true"), "{done:?}");
    assert!(began.elapsed().as_secs() < 20, "{:?}", began.elapsed());
}

#[test]
fn escape_and_unescape_of_a_long_string() {
    answers_in_time("var e = escape(x + ' ' + x); done = e === x + '%20' + x && unescape(e) === x + ' ' + x;");
}

#[test]
fn utf_16_text_of_many_bytes() {
    answers_in_time("var b = new Uint8Array(2 * N); for (var i = 0; i < b.length; i += 2) b[i] = 120; done = new TextDecoder('utf-16le').decode(b) === x;");
}

#[test]
fn a_file_read_as_a_binary_string() {
    answers_in_time("var r = new FileReader(); r.onload = function () { done = r.result === x; }; r.readAsBinaryString(new Blob([x]));");
}

#[test]
fn a_file_read_as_a_data_url() {
    answers_in_time("var r = new FileReader(); r.onload = function () { done = r.result === 'data:text/plain;base64,' + btoa(x); }; r.readAsDataURL(new Blob([x], { type: 'text/plain' }));");
}

#[test]
fn an_inline_style_with_a_long_data_url() {
    answers_in_time(
        "var s = document.getElementById('t').style; s.cssText = 'color: red; background-image: url(\"data:image/png;base64,' + x + '\"); width: 3px'; \
         var quoted = s.width + s.color + (s.backgroundImage.length > N); \
         s.cssText = 'color: red; background-image: url(data:image/png;base64,' + x + '); width: 4px'; \
         done = quoted + '|' + s.width + (s.backgroundImage.length > N) === '3pxredtrue|4pxtrue';",
    );
}

#[test]
fn the_rules_of_a_long_sheet() {
    answers_in_time(
        "var e = document.createElement('style'); e.textContent = '/* a */ p { color: red } ' + 'q { width: 1px } '.repeat(N / 40) + ' /* z */ b { content: \"/* kept */\" }'; \
         document.body.appendChild(e); var r = e.sheet.cssRules; \
         done = r.length === N / 40 + 2 && r[r.length - 1].style.content === '\"/* kept */\"';",
    );
}
