//! HIWAVE PATCH (declaration-lists): the names a declaration instantiation has seen.

use boa_interner::Sym;
use rustc_hash::FxHashSet;
use std::cell::Cell;

thread_local! {
    static COMPARED: Cell<u64> = const { Cell::new(0) };
}

/// Names compared on this thread by the lookups of every [`NameSet`], one for each lookup in the hash set. Counted in debug builds only, for tests.
#[must_use]
pub fn names_compared() -> u64 {
    COMPARED.with(Cell::get)
}

/// A set of names.
#[derive(Clone, Debug, Default)]
pub struct NameSet(FxHashSet<Sym>);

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
        count();
        self.0.insert(name)
    }

    /// Whether `name` was added.
    #[must_use]
    pub fn contains(&self, name: &Sym) -> bool {
        count();
        self.0.contains(name)
    }
}

fn count() {
    #[cfg(debug_assertions)]
    COMPARED.with(|c| c.set(c.get() + 1));
}

impl FromIterator<Sym> for NameSet {
    fn from_iter<I: IntoIterator<Item = Sym>>(names: I) -> Self {
        Self(names.into_iter().collect())
    }
}
