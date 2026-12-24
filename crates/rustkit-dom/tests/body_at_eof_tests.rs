//! The end of the file implies the head and the body (HTML §13.2.6.4.4 and
//! §13.2.6.4.6, anything else), whatever the document holds.

use rustkit_dom::Document;

#[test]
fn a_document_without_body_content_has_an_empty_body() {
    for html in [
        "",
        "<script>x</script>",
        "<script>x",
        "<head><script>x</script></head>",
        "<head></head><script>x</script>",
        "<template><p>x</p></template>",
        "<template><p>x",
        "<!-- x -->",
        "<title>x</title>",
        "<!DOCTYPE html><html><head></head></html>",
    ] {
        for scripting in [true, false] {
            let document = Document::parse_html_scripted(html, scripting).unwrap();
            let body = document.body().unwrap_or_else(|| panic!("no body: {html:?}"));
            assert!(body.children().is_empty(), "{html:?}");
            let root = document.document_element().unwrap();
            let tags: Vec<_> = root.children().iter().filter_map(|n| n.tag_name().map(str::to_string)).collect();
            assert_eq!(tags, ["head", "body"], "{html:?}");
        }
    }
}
