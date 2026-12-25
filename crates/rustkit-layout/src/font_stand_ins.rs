//! Which families of a chain only stand in for a generic family's face (`FontFamilyChain::stand_ins`).

use crate::text::FontFamilyChain;

impl FontFamilyChain {
    /// A generic family: `self`'s primary is its face, the fallbacks stand in for it.
    pub(crate) fn generic(mut self) -> Self {
        self.stand_ins = !1;
        self
    }

    /// Append a generic family's chain.
    pub(crate) fn push_generic(&mut self, generic: Self) {
        self.fallbacks.push(generic.primary);
        for family in generic.fallbacks {
            self.push_stand_in(family);
        }
    }

    pub(crate) fn push_stand_in(&mut self, family: String) {
        self.fallbacks.push(family);
        if let Some(bit) = 1u64.checked_shl(self.fallbacks.len() as u32) {
            self.stand_ins |= bit;
        }
    }

    /// The families the author listed, and the standard font, each with its place in
    /// `all_families`.
    #[cfg(target_os = "macos")]
    pub(crate) fn listed_families(&self) -> impl Iterator<Item = (usize, &str)> {
        self.all_families()
            .enumerate()
            .filter(|(i, family)| {
                let stands_in = *i < 64 && self.stand_ins >> i & 1 == 1;
                !stands_in && !family.starts_with(rustkit_css::font_options::OPTIONS_MARK)
            })
    }
}
