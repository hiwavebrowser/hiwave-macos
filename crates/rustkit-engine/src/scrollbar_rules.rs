//! The `::-webkit-scrollbar*` rules of a page, looked for once per set of sheets. Each box that
//! scrolls asks for them in every build, and a real page has some ten thousand other rules.

use super::*;

#[cfg(test)]
thread_local! {
    /// How many rules were read to find the `::-webkit-scrollbar` ones on this thread.
    pub(crate) static SCROLLBAR_RULES_READ: Cell<usize> = const { Cell::new(0) };
}

pub(crate) fn styles_scrollbar(rule: &Rule) -> bool {
    #[cfg(test)]
    SCROLLBAR_RULES_READ.with(|c| c.set(c.get() + 1));
    rule.selector.contains("-webkit-scrollbar")
}

/// The `::-webkit-scrollbar*` rules of a list of sheets, each as (sheet, rule within sheet).
pub(crate) type ScrollbarRules = Rc<Vec<(u32, u32)>>;

pub(crate) fn find_scrollbar_rules(stylesheets: &[Stylesheet]) -> ScrollbarRules {
    let rules = stylesheets.iter().enumerate().flat_map(|(s, sheet)| sheet.rules.iter().enumerate().map(move |(r, rule)| (s, r, rule)));
    Rc::new(rules.filter(|(_, _, rule)| styles_scrollbar(rule)).map(|(s, r, _)| (s as u32, r as u32)).collect())
}

thread_local! {
    /// Those of the document's sheets for the build in progress, with the sheets' identity
    /// (`RuleIndex::source_of`). A build that replays its styles has no rule index.
    static SCROLLBAR_RULES: std::cell::RefCell<Option<((usize, usize, usize), ScrollbarRules)>> = const { std::cell::RefCell::new(None) };
}

/// Alive for one build, as [`RuleIndexScope`].
pub(crate) struct ScrollbarRulesScope(#[allow(dead_code)] TlsRefCellGuard<Option<((usize, usize, usize), ScrollbarRules)>>);

impl ScrollbarRulesScope {
    pub(crate) fn install(stylesheets: &[Stylesheet], rules: ScrollbarRules) -> Self {
        Self(TlsRefCellGuard::replace(&SCROLLBAR_RULES, Some((RuleIndex::source_of(stylesheets), rules))))
    }
}

/// The `::-webkit-scrollbar*` rules of `stylesheets`: kept with the document's prepared sheets and
/// with a shadow tree's index, looked for in any others.
pub(crate) fn scrollbar_rules(stylesheets: &[Stylesheet]) -> ScrollbarRules {
    let source = RuleIndex::source_of(stylesheets);
    let of_document = SCROLLBAR_RULES.with(|c| c.borrow().as_ref().filter(|(of, _)| *of == source).map(|(_, rules)| rules.clone()));
    of_document.unwrap_or_else(|| match tree_rule_index(stylesheets) {
        Some(index) => index.scrollbar.get_or_init(|| find_scrollbar_rules(stylesheets)).clone(),
        None => find_scrollbar_rules(stylesheets),
    })
}
