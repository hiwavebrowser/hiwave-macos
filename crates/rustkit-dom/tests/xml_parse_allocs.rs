//! Parsing XML allocates in line with the length of the text. Bytes are counted, not time, so the answer is the same on
//! any machine.

use rustkit_dom::{Document, NodeType};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

thread_local! {
    static BYTES: Cell<u64> = const { Cell::new(0) };
}

struct Counting;
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let _ = BYTES.try_with(|b| b.set(b.get() + l.size() as u64));
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
}
#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The bytes allocated to parse `text`, whether it is well-formed, and the text of its root element.
fn parsed(text: &str) -> (u64, bool, String) {
    let document = Document::parse_html("<html></html>").unwrap();
    let doc = document.create_node(NodeType::Document);
    let before = BYTES.with(Cell::get);
    let answer = document.parse_xml_into(&doc, text);
    let spent = BYTES.with(Cell::get) - before;
    (spent, answer.is_ok(), doc.text_content())
}

fn grows_with_the_length(make: impl Fn(usize) -> String) {
    let (short, ok, _) = parsed(&make(2_000));
    assert!(ok);
    let (long, ok, _) = parsed(&make(16_000));
    assert!(ok);
    assert!(long < short * 16, "8 times the length allocated {} times the bytes ({short}, {long})", long / short);
}

#[test]
fn text_in_many_pieces() {
    grows_with_the_length(|n| format!("<a>{}</a>", "x<![CDATA[y]]>&amp;".repeat(n)));
    let (_, ok, text) = parsed("<a>x<![CDATA[y]]>&amp;<b>z</b><![CDATA[w]]></a>");
    assert!(ok);
    assert_eq!(text, "xy&zw");
    // The text before an error stays.
    let (_, ok, text) = parsed("<a>x<![CDATA[y]]><b></c>");
    assert!(!ok);
    assert_eq!(text, "xy");
}

#[test]
fn many_prefixes_in_scope_and_many_elements_that_declare_one() {
    grows_with_the_length(|n| {
        let prefixes: String = (0..n).map(|i| format!(" xmlns:p{i}='u'")).collect();
        format!("<a{prefixes}>{}</a>", "<b xmlns:q='v'><q:c/></b>".repeat(n))
    });
}

/// Every element holds its namespace name; the total is limited.
#[test]
fn the_total_length_of_namespace_names_is_limited() {
    let (spent, ok, _) = parsed(&format!("<a xmlns='{}'>{}</a>", "u".repeat(200_000), "<b/>".repeat(5_000)));
    assert!(!ok);
    assert!(spent < 200_000_000, "{spent} bytes");
    let (_, ok, _) = parsed(&format!("<a xmlns='{}'>{}</a>", "u".repeat(2_000), "<b/>".repeat(5_000)));
    assert!(ok, "an ordinary amount is not");
}
