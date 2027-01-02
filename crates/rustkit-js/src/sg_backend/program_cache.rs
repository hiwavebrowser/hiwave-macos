//! Cross-realm loaded VM program caching for `SgRuntime`: reuses `Vm::load` program IDs
//! across realms for shared `install` scripts and repeated page scripts so iframe churn
//! does not duplicate `Loaded` functions, IC tables, or ARM64 JIT machine code.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use sg_vm::{LoadedModule, ScriptOrigin};

const PAGE_LOADED_CAP: usize = 512;
const PAGE_LOADED_MIN_LEN: usize = 128;
const MODULES_CAP: usize = 4096;
/// Of the texts that nothing but the cache holds.
const MODULE_BYTES_CAP: usize = 8 << 20;

#[derive(Default)]
pub(super) struct ProgramCache {
    shared: HashMap<(Box<str>, Rc<str>, Option<bool>), u32>,
    page: HashMap<(u64, usize, Rc<str>, Option<bool>), (Box<str>, u32)>,
}

impl ProgramCache {
    pub(super) fn get(&self, source: &str, origin: &ScriptOrigin, install: bool) -> Option<u32> {
        if install { self.get_shared(source, origin) } else { self.get_page(source, origin) }
    }

    pub(super) fn insert(&mut self, source: &str, origin: &ScriptOrigin, install: bool, prog: u32) {
        if install { self.insert_shared(source, origin, prog); } else { self.insert_page(source, origin, prog); }
    }

    pub(super) fn get_shared(&self, source: &str, origin: &ScriptOrigin) -> Option<u32> {
        let key = (Box::<str>::from(source), origin.name.clone(), origin.withheld);
        self.shared.get(&key).copied()
    }

    pub(super) fn insert_shared(&mut self, source: &str, origin: &ScriptOrigin, prog: u32) {
        let key = (Box::<str>::from(source), origin.name.clone(), origin.withheld);
        self.shared.insert(key, prog);
    }

    pub(super) fn get_page(&self, source: &str, origin: &ScriptOrigin) -> Option<u32> {
        if source.len() < PAGE_LOADED_MIN_LEN {
            return None;
        }
        let key = page_key(source, origin);
        self.page
            .get(&key)
            .filter(|(s, _)| s.as_ref() == source)
            .map(|(_, p)| *p)
    }

    pub(super) fn insert_page(&mut self, source: &str, origin: &ScriptOrigin, prog: u32) {
        if source.len() < PAGE_LOADED_MIN_LEN {
            return;
        }
        if self.page.len() >= PAGE_LOADED_CAP {
            self.page.clear();
        }
        let key = page_key(source, origin);
        self.page.insert(key, (Box::from(source), prog));
    }
}

fn page_key(source: &str, origin: &ScriptOrigin) -> (u64, usize, Rc<str>, Option<bool>) {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut h);
    (h.finish(), source.len(), origin.name.clone(), origin.withheld)
}

/// The code of modules, for the next realm that asks for the same one: only code, each realm makes and runs its own
/// module of it. A runtime's realms are the documents of one origin, so none learns from this what another site loaded.
#[derive(Default)]
pub(super) struct ModuleCache {
    /// By the address asked for and the address served from; the code knows its text. A realm has one module for each
    /// address asked for, so two modules of a realm never share code: a tagged template is another object in each.
    /// With the length of its text if nothing else holds it.
    loaded: HashMap<(Box<str>, Box<str>), (LoadedModule, usize)>,
    /// The sum of those lengths.
    bytes: usize,
    pub(super) parses: u64,
}

impl ModuleCache {
    pub(super) fn get(&self, asked: &str, served: &str, source: &str) -> Option<LoadedModule> {
        let (loaded, _) = self.loaded.get(&(asked.into(), served.into()))?;
        (loaded.text() == source).then(|| loaded.clone())
    }

    /// Keeps `loaded` in place of what the same addresses had. When the cache is full it stays as it is: the VM never
    /// frees loaded code, so dropping an entry gains next to nothing, and a page that loads more modules than there is
    /// room for, each time in the same order, would find none of them.
    pub(super) fn insert(&mut self, asked: &str, served: &str, loaded: &LoadedModule) {
        let key = (Box::from(asked), Box::from(served));
        if let Some((_, bytes)) = self.loaded.remove(&key) {
            self.bytes -= bytes;
        }
        let bytes = if loaded.alone_holds_text() { loaded.text().len() } else { 0 };
        if self.loaded.len() < MODULES_CAP && self.bytes + bytes <= MODULE_BYTES_CAP {
            self.bytes += bytes;
            self.loaded.insert(key, (loaded.clone(), bytes));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_and_page_cache_reuse_and_bound_entries() {
        let mut cache = ProgramCache::default();
        let origin = ScriptOrigin { name: Rc::from("test.js"), withheld: None };

        // Shared scripts cache regardless of length.
        cache.insert_shared("1+1", &origin, 7);
        assert_eq!(cache.get_shared("1+1", &origin), Some(7));

        // Short page scripts stay uncached; >= PAGE_LOADED_MIN_LEN scripts are cached.
        cache.insert_page("short()", &origin, 8);
        assert_eq!(cache.get_page("short()", &origin), None);

        let long_src = "var x = 0; ".repeat(20);
        assert!(long_src.len() >= PAGE_LOADED_MIN_LEN);
        cache.insert_page(&long_src, &origin, 9);
        assert_eq!(cache.get_page(&long_src, &origin), Some(9));

        // Different origin name misses cleanly.
        let other_origin = ScriptOrigin { name: Rc::from("other.js"), withheld: None };
        assert_eq!(cache.get_page(&long_src, &other_origin), None);

        // Exceeding PAGE_LOADED_CAP bounds memory by clearing before insert.
        for i in 0..=PAGE_LOADED_CAP {
            let s = format!("/* {i:04} */ {}", "a();".repeat(40));
            cache.insert_page(&s, &origin, i as u32);
        }
        assert!(cache.page.len() <= PAGE_LOADED_CAP);
    }
}
