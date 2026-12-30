mod support;

use rustkit_html::{parse_fragment, tree_builder::TreeBuilder, FragmentContext, Namespace};
use support::Tree;

#[test]
fn shortcuts_and_fallbacks_match_full_tree_construction() {
    for context in ["div", "SPAN", "ul", "body", "table", "tr", "template", "textarea", "script", "noscript"] {
        for html in [
            "", "a β\n", "<p></p>", "<span>é</span>", "<li>x</li>", "<button>x</button>",
            "<div>first</div><div>second</div>", "<span>nested <b>b</b></span>", "before\0after",
            "a&amp;b", "a\r\nb", "<div>line\rbreak</div>", "<p>&lt;</p>", "<span class=x>ok</span>",
            "<label>text</button>", "<span>truncated", "<!--x-->after", "<td>table",
        ] {
            for scripting in [false, true] {
                let ctx = FragmentContext::new(context);
                let expected = TreeBuilder::new_fragment(Tree::new(), ctx.clone(), scripting).parse(html);
                let actual = parse_fragment(html, Tree::new(), ctx, scripting);
                assert_eq!(actual.dump(), expected.dump(), "{context}: {html:?}");
            }
        }
    }
    let ctx = FragmentContext::in_namespace("div", Namespace::Svg);
    let html = "<span>x</span>";
    let expected = TreeBuilder::new_fragment(Tree::new(), ctx.clone(), true).parse(html);
    assert_eq!(parse_fragment(html, Tree::new(), ctx, true).dump(), expected.dump());
}
