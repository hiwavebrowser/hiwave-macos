//! HIWAVE PATCH (declaration-lists): the names a declaration instantiation has seen.

use boa_interner::Sym;
use std::cell::Cell;

thread_local! {
    static COMPARED: Cell<u64> = const { Cell::new(0) };
}

/// Names compared on this thread by the lookups of every [`NameSet`]. Counted in debug builds only, for tests.
#[must_use]
pub fn names_compared() -> u64 {
    COMPARED.with(Cell::get)
}

/// A set of names.
#[derive(Clone, Debug, Default)]
pub struct NameSet(Vec<Sym>);

impl NameSet {
    /// The names a scope declares, to look each of `hoisted` up in: empty, and nothing built, when that is empty.
    #[must_use]
    pub fn beside(hoisted: &[Sym], declared: Vec<Sym>) -> Self {
        if hoisted.is_empty() {
            return Self::default();
        }
        declared.into_iter().collect()
    }

    /// Adds `name`; false when it was there already.
    pub fn insert(&mut self, name: Sym) -> bool {
        let new = !self.contains(&name);
        if new {
            self.0.push(name);
        }
        new
    }

    /// Whether `name` was added.
    #[must_use]
    pub fn contains(&self, name: &Sym) -> bool {
        let at = self.0.iter().position(|n| n == name);
        #[cfg(debug_assertions)]
        COMPARED.with(|c| c.set(c.get() + at.map_or(self.0.len(), |i| i + 1) as u64));
        at.is_some()
    }
}

impl FromIterator<Sym> for NameSet {
    fn from_iter<I: IntoIterator<Item = Sym>>(names: I) -> Self {
        Self(names.into_iter().collect())
    }
}
