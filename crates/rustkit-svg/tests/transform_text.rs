//! A `transform` whose brackets stand in any order is read without a fault. Run by `cargo test -p rustkit-svg`.

use rustkit_svg::SvgDocument;

#[test]
fn a_transform_with_its_brackets_in_any_order_is_read() {
    for text in [")(", "translate 1) rotate(4)", ")", "(", ")))(((", "rotate(4) )("] {
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><g transform=\"{text}\"><rect width=\"10\" height=\"10\"/></g></svg>"
        );
        assert!(SvgDocument::parse(&svg).is_ok(), "{text}");
    }
}
