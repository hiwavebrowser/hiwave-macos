//! The SVG reader answers however deeply a document nests its containers, on a thread with a small stack
//! (images are read on the network runtime's workers). Runs in `cargo test -p rustkit-svg`.

use rustkit_svg::SvgDocument;

fn nested_groups(n: usize) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\">{}<rect width=\"10\" height=\"10\"/>{}</svg>",
        "<g>".repeat(n),
        "</g>".repeat(n)
    )
}

fn parses_on_a_small_stack(svg: String) -> bool {
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(move || SvgDocument::parse(&svg).is_ok())
        .unwrap()
        .join()
        .unwrap()
}

#[test]
fn containers_nested_at_a_sane_depth_are_read() {
    assert!(parses_on_a_small_stack(nested_groups(40)));
}

#[test]
fn deeply_nested_containers_get_an_answer() {
    // About 15 KB of `<g>`, with and without the closing tags: an answer, not the end of the process.
    let _ = parses_on_a_small_stack(nested_groups(5_000));
    let _ = parses_on_a_small_stack(format!("<svg>{}", "<g>".repeat(5_000)));
}
