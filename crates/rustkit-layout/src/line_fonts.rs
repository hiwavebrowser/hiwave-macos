//! The fonts a line asks for whatever its text: Chrome 148 fetches the first available font of the
//! block a line is in, and of every inline box on it, even one with no text of its own. A block
//! with no line fetches nothing.

use crate::{BoxType, FontFamilyChain, LayoutBox};
use rustkit_css::{ComputedStyle, FontStyle};
use rustkit_text::webfonts;
use std::cell::RefCell;
use std::collections::HashSet;

/// Ask for the font of a block's lines, if it has any.
pub(crate) fn ask_for_lines(block: &LayoutBox) {
    if !block.children.iter().any(on_a_line) {
        return;
    }
    ask(&block.style);
}

fn on_a_line(b: &LayoutBox) -> bool {
    match &b.box_type {
        BoxType::Text(text) => !text.trim_matches([' ', '\t', '\n', '\r', '\x0c']).is_empty(),
        _ => crate::incremental::is_inline_level(b),
    }
}

/// Ask for the file of the first available font of `style`, if it is a web font's that is not here.
pub(crate) fn ask(style: &ComputedStyle) {
    type Asked = HashSet<(String, u16, bool)>;
    thread_local! {
        /// The web-font generation, whether any file is out in it, and the lists asked for.
        static ASKED: RefCell<(u64, bool, Asked)> = RefCell::new((u64::MAX, false, HashSet::new()));
    }
    let generation = webfonts::generation();
    let italic = style.font_style == FontStyle::Italic;
    let new = ASKED.with(|asked| {
        let asked = &mut *asked.borrow_mut();
        if asked.0 != generation {
            *asked = (generation, webfonts::awaits_any(), HashSet::new());
        }
        asked.1 && asked.2.insert((style.font_family.clone(), style.font_weight.0, italic))
    });
    if !new {
        return;
    }
    let chain = FontFamilyChain::from_css_value(&style.font_family);
    let stretch = chain.options.as_ref().map_or(100.0, |o| o.stretch);
    for family in chain.all_families() {
        if webfonts::ask_first_available(family, (style.font_weight.0, italic, stretch)) {
            return;
        }
        // An installed family is the first available font; one that is not is passed over.
        #[cfg(target_os = "macos")]
        let installed = {
            let request = chain.request(style.font_weight.0, italic);
            crate::text::TextShaper::create_ct_font_with_traits(family, 16.0, &request).is_ok()
        };
        #[cfg(not(target_os = "macos"))]
        let installed = !webfonts::is_installed(family);
        if installed {
            return;
        }
    }
}
