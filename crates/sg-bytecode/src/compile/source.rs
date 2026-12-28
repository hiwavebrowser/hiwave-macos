//! Parser spans count UTF-16 units, while the shared script is UTF-8. Store only byte ranges
//! in the compiled functions. The temporary index bounds the scan even for deeply nested code.
use boa_ast::LinearSpan;
use std::cell::OnceCell;
use std::rc::Rc;

pub(super) struct SourceMap<'a> {
    input: &'a str,
    wide: OnceCell<Vec<(u32, u32)>>,
    data: OnceCell<(Rc<str>, Vec<(usize, usize)>)>,
}

impl<'a> SourceMap<'a> {
    pub(super) fn new(input: &'a str) -> Self {
        Self { input, wide: OnceCell::new(), data: OnceCell::new() }
    }

    /// The parser counts columns in code points. Stack locations count UTF-16 units.
    /// Only supplementary characters affect the difference. Discard this index after compilation.
    pub(super) fn column(&self, line: u32, column: u32) -> u32 {
        let wide = self.wide.get_or_init(|| {
            let mut wide = Vec::new();
            if self.input.as_bytes().iter().any(|&b| b >= 0xf0) {
                let (mut row, mut col, mut cr) = (1, 1, false);
                for ch in self.input.chars() {
                    if matches!(ch, '\r' | '\n' | '\u{2028}' | '\u{2029}') {
                        if !(cr && ch == '\n') {
                            row += 1;
                        }
                        col = 1;
                    } else {
                        if ch.len_utf16() == 2 {
                            wide.push((row, col));
                        }
                        col += 1;
                    }
                    cr = ch == '\r';
                }
            }
            wide
        });
        let before = wide.partition_point(|&(row, _)| row < line);
        let end = wide.partition_point(|&point| point < (line, column));
        column + (end - before) as u32
    }

    pub(super) fn slice(&self, span: LinearSpan) -> Option<(Rc<str>, u32, u32)> {
        if span.start() == span.end() {
            return None;
        }
        let (source, index) = self.data.get_or_init(|| {
            let mut index = Vec::new();
            if !self.input.is_ascii() {
                let mut units = 0;
                for (i, (byte, ch)) in self.input.char_indices().enumerate() {
                    if i % 128 == 0 {
                        index.push((units, byte));
                    }
                    units += ch.len_utf16();
                }
            }
            (Rc::from(self.input), index)
        });
        let byte_at = |pos: usize| {
            if index.is_empty() {
                return Some(pos);
            }
            let i = index.partition_point(|&(units, _)| units <= pos);
            let (units, mut byte) = index[i - 1];
            let mut remaining = pos - units;
            let mut chars = source[byte..].chars();
            while remaining != 0 {
                let ch = chars.next()?;
                // A position inside a surrogate pair has no UTF-8 boundary.
                remaining = remaining.checked_sub(ch.len_utf16())?;
                byte += ch.len_utf8();
            }
            Some(byte)
        };
        let start = byte_at(span.start().pos())?;
        let end = byte_at(span.end().pos())?;
        source.get(start..end)?;
        Some((Rc::clone(source), start.try_into().ok()?, end.try_into().ok()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use boa_ast::LinearPosition;

    #[test]
    fn columns_reuse_one_index_across_lines() {
        let map = SourceMap::new("🌊x\r\n🌊🌊y\u{2028}z");
        assert_eq!(map.column(1, 2), 3);
        let index = map.wide.get().unwrap().as_ptr();
        assert_eq!(map.column(2, 3), 5);
        assert_eq!(map.column(3, 1), 1);
        assert_eq!(index, map.wide.get().unwrap().as_ptr());
    }

    #[test]
    fn every_character_range_matches_the_original_bytes() {
        let input = "a🌊🌊é中".repeat(131);
        let map = SourceMap::new(&input);
        let mut units = 0;
        for (byte, ch) in input.char_indices() {
            let start = LinearPosition::new(units);
            units += ch.len_utf16();
            let end = LinearPosition::new(units);
            let (_, a, b) = map.slice(LinearSpan::new(start, end)).unwrap();
            assert_eq!((a as usize, b as usize), (byte, byte + ch.len_utf8()));
            if ch.len_utf16() == 2 {
                let middle = LinearPosition::new(units - 1);
                assert!(map.slice(LinearSpan::new(start, middle)).is_none());
                assert!(map.slice(LinearSpan::new(middle, end)).is_none());
            }
        }
    }

    #[test]
    fn nested_definitions_share_one_script_across_utf16_boundaries() {
        let prefix = "🌊é".repeat(130);
        let input = format!("{prefix}outer(inner)");
        let map = SourceMap::new(&input);
        assert!(map.data.get().is_none());
        let at = prefix.encode_utf16().count();
        let span = |a, b| LinearSpan::new(LinearPosition::new(a), LinearPosition::new(b));
        let (outer, start, end) = map.slice(span(at, at + 12)).unwrap();
        let (inner, a, b) = map.slice(span(at + 6, at + 11)).unwrap();
        assert!(Rc::ptr_eq(&outer, &inner));
        assert_eq!(&outer[start as usize..end as usize], "outer(inner)");
        assert_eq!(&inner[a as usize..b as usize], "inner");
        assert!(map.slice(span(1, 3)).is_none());
        assert!(map.slice(span(at, at + 13)).is_none());
    }
}
