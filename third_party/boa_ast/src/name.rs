//! Shared immutable UTF-16 identifier names owned by the AST.
//!
//! HIWAVE PATCH (ast-name-utf16): replaces `boa_string::JsString` in `boa_ast`
//! with an AST-owned `Rc<[u16]>` wrapper so scope bindings preserve lone
//! surrogates verbatim, compare by UTF-16 content across interners, clone in
//! O(1) without allocation, and support zero-allocation `&[u16]` lookups.

use std::{
    borrow::Borrow,
    fmt::{self, Debug, Display, Formatter, Write as _},
    ops::Deref,
    rc::Rc,
};

use crate::ToStringEscaped as _;

/// A shared immutable UTF-16 code-unit slice representing an AST binding name.
///
/// Preserves unpaired UTF-16 surrogates verbatim without lossy UTF-8 conversion
/// and compares and hashes strictly by UTF-16 code units across interners.
#[derive(Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AstName(Rc<[u16]>);

impl AstName {
    /// Creates an [`AstName`] by copying a UTF-16 code-unit slice into a shared
    /// immutable allocation.
    #[inline]
    #[must_use]
    pub fn from_utf16(units: &[u16]) -> Self {
        Self(Rc::from(units))
    }

    /// Returns the underlying UTF-16 code units.
    #[inline]
    #[must_use]
    pub fn as_utf16(&self) -> &[u16] {
        &self.0
    }

    /// Returns the number of UTF-16 code units in this name.
    #[inline]
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Returns `true` if this name contains no UTF-16 code units.
    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Decodes `self` as a UTF-16 string, escaping unpaired surrogates as
    /// `\uXXXX` (matching ECMAScript / `boa_string` diagnostic formatting).
    #[must_use]
    pub fn to_string_escaped(&self) -> String {
        self.0.to_string_escaped()
    }
}

impl Borrow<[u16]> for AstName {
    #[inline]
    fn borrow(&self) -> &[u16] {
        &self.0
    }
}

impl AsRef<[u16]> for AstName {
    #[inline]
    fn as_ref(&self) -> &[u16] {
        &self.0
    }
}

impl Deref for AstName {
    type Target = [u16];

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl From<&[u16]> for AstName {
    #[inline]
    fn from(units: &[u16]) -> Self {
        Self(Rc::from(units))
    }
}

impl From<Vec<u16>> for AstName {
    #[inline]
    fn from(units: Vec<u16>) -> Self {
        Self(Rc::from(units))
    }
}

impl From<Rc<[u16]>> for AstName {
    #[inline]
    fn from(units: Rc<[u16]>) -> Self {
        Self(units)
    }
}

impl From<&str> for AstName {
    #[inline]
    fn from(s: &str) -> Self {
        Self(s.encode_utf16().collect())
    }
}

impl PartialEq<[u16]> for AstName {
    #[inline]
    fn eq(&self, other: &[u16]) -> bool {
        &*self.0 == other
    }
}

impl PartialEq<&[u16]> for AstName {
    #[inline]
    fn eq(&self, other: &&[u16]) -> bool {
        &*self.0 == *other
    }
}

impl PartialEq<str> for AstName {
    #[inline]
    fn eq(&self, other: &str) -> bool {
        self.0.iter().copied().eq(other.encode_utf16())
    }
}

impl PartialEq<&str> for AstName {
    #[inline]
    fn eq(&self, other: &&str) -> bool {
        self.0.iter().copied().eq(other.encode_utf16())
    }
}

impl Display for AstName {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        for r in char::decode_utf16(self.0.iter().copied()) {
            match r {
                Ok(c) => f.write_char(c)?,
                Err(e) => write!(f, "\\u{:04X}", e.unpaired_surrogate())?,
            }
        }
        Ok(())
    }
}

impl Debug for AstName {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_char('"')?;
        for r in char::decode_utf16(self.0.iter().copied()) {
            match r {
                Ok(c) => Display::fmt(&c.escape_debug(), f)?,
                Err(e) => write!(f, "\\u{:04X}", e.unpaired_surrogate())?,
            }
        }
        f.write_char('"')
    }
}

#[cfg(test)]
mod tests {
    use super::AstName;
    use crate::ToAstName as _;
    use boa_interner::Interner;
    use rustc_hash::FxHashMap;
    use std::rc::Rc;

    #[test]
    fn preserves_lone_surrogates_without_lossy_utf8() {
        let lone_high: [u16; 2] = [0x0061, 0xD800];
        let lone_low: [u16; 2] = [0x0061, 0xDC00];
        let reversed: [u16; 3] = [0xDC58, 0xD83C, 0x0015];

        let high = AstName::from_utf16(&lone_high);
        let low = AstName::from_utf16(&lone_low);
        let rev = AstName::from_utf16(&reversed);

        assert_eq!(high.as_utf16(), &lone_high);
        assert_eq!(low.as_utf16(), &lone_low);
        assert_ne!(high, low);
        assert_ne!(high, "a\u{FFFD}");
        assert_ne!(low, "a\u{FFFD}");
        assert_eq!(high.to_string_escaped(), "a\\uD800");
        assert_eq!(low.to_string_escaped(), "a\\uDC00");
        assert_eq!(rev.to_string_escaped(), "\\uDC58\\uD83C\u{15}");
        assert_eq!(format!("{rev}"), "\\uDC58\\uD83C\u{15}");
    }

    #[test]
    fn preserves_non_bmp_identifiers_and_str_comparison() {
        let name = AstName::from("id_\u{1D49E}");
        // U+1D49E encodes as UTF-16 surrogate pair 0xD835, 0xDC9E.
        assert_eq!(name.as_utf16(), &[0x0069, 0x0064, 0x005F, 0xD835, 0xDC9E]);
        assert_eq!(name, "id_\u{1D49E}");
        assert_eq!(name.to_string_escaped(), "id_\u{1D49E}");
    }

    #[test]
    fn compares_and_hashes_by_content_across_interners() {
        let mut a = Interner::new();
        let mut b = Interner::new();

        // Populate b with a dummy symbol first so the numeric Sym IDs differ.
        let _dummy = b.get_or_intern_static("other", &[0x006F]);
        let sym_a = a.get_or_intern_static("alpha_\u{1D49E}", &[0x61, 0x6C, 0x70, 0x68, 0x61, 0x5F, 0xD835, 0xDC9E]);
        let sym_b = b.get_or_intern_static("alpha_\u{1D49E}", &[0x61, 0x6C, 0x70, 0x68, 0x61, 0x5F, 0xD835, 0xDC9E]);
        assert_ne!(sym_a, sym_b);

        let name_a = sym_a.to_ast_name(&a);
        let name_b = sym_b.to_ast_name(&b);
        assert_eq!(name_a, name_b);

        let mut map = FxHashMap::default();
        map.insert(name_a, 42usize);
        assert_eq!(map.get(&name_b), Some(&42));
        // Zero-allocation slice lookup via Borrow<[u16]>.
        assert_eq!(map.get(sym_b.as_utf16(&b)), Some(&42));
    }

    #[test]
    fn clone_shares_backing_allocation() {
        let a = AstName::from("shared_binding_name");
        let b = a.clone();
        assert!(Rc::ptr_eq(&a.0, &b.0));
        assert_eq!(Rc::strong_count(&a.0), 2);
    }
}
