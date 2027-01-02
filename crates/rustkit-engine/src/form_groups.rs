//! Which writes change what other controls of a form match: a form's default button (`:default`) and a group of radio
//! buttons (`:indeterminate`) are found from the whole tree, with no selector between the elements.

use crate::restyle_invalidation::block_end;
use crate::selector_match::SelectorMatcher;
use rustkit_dom::{Document, Node};
use std::collections::HashSet;
use std::rc::Rc;

/// Whether `compound` matches checkboxes or progress bars alone, by a test of its own outside any argument: what
/// those say of `:default` and `:indeterminate` is theirs alone. `false` when in doubt.
pub(crate) fn answers_for_itself(compound: &str) -> bool {
    let chars: Vec<char> = compound.trim().chars().collect();
    let name_end = chars.iter().position(|c| matches!(c, '.' | '#' | '[' | ':')).unwrap_or(chars.len());
    let mut itself = chars[..name_end].iter().collect::<String>().eq_ignore_ascii_case("progress");
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '[' => {
                let end = block_end(&chars, i, '[', ']');
                let test: String = chars[i + 1..end].iter().collect();
                itself |= SelectorMatcher::attr_selector_name(&test).eq_ignore_ascii_case("type")
                    && SelectorMatcher::attr_selector_test(&test)
                        .is_some_and(|(op, value)| matches!(op, "=" | "=i") && value.eq_ignore_ascii_case("checkbox"));
                i = end;
            }
            '(' => i = block_end(&chars, i, '(', ')'),
            '\\' => i += 1,
            // More than one compound: what is tested may be another element.
            c if c.is_whitespace() || matches!(c, '>' | '+' | '~' | '|' | '&' | ',') => return false,
            _ => {}
        }
        i += 1;
    }
    itself
}

/// An element that can be in a group or be a default button.
pub(crate) fn is_grouped(node: &Rc<Node>) -> bool {
    node.tag_name().is_some_and(|tag| tag.eq_ignore_ascii_case("input") || tag.eq_ignore_ascii_case("button"))
}

/// The ids that `form` attributes name in a document, looked up once for a set of writes.
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub(crate) struct NamedForms(Option<HashSet<String>>);

impl NamedForms {
    /// Whether some element names `id` as its form's: the element with that id, a form or not, decides its group.
    pub(crate) fn names(&mut self, document: &Document, id: &str) -> bool {
        self.0.get_or_insert_with(|| named_in(document.root())).contains(id)
    }

    /// Whether `node` or what is in it can change a group: a control, or an element with the id some control names.
    pub(crate) fn change_with(&mut self, document: &Document, node: &Rc<Node>) -> bool {
        let mut open = vec![node.clone()];
        while let Some(node) = open.pop() {
            if is_grouped(&node) || node.get_attribute("id").is_some_and(|id| self.names(document, id)) {
                return true;
            }
            open.extend(node.children());
        }
        false
    }
}

fn named_in(root: &Rc<Node>) -> HashSet<String> {
    let (mut names, mut open) = (HashSet::new(), vec![root.clone()]);
    while let Some(node) = open.pop() {
        names.extend(node.get_attribute("form").map(str::to_string));
        open.extend(node.children());
        open.extend(node.shadow_root());
    }
    names
}
