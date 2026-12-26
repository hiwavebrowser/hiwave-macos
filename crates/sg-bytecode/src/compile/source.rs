//! Parser spans count UTF-16 units, while the shared script is UTF-8. Store only byte ranges
//! in the compiled functions. The temporary index bounds the scan even for deeply nested code.
use boa_ast::LinearSpan;
use std::cell::OnceCell;
use std::rc::Rc;

pub(super) struct SourceMap<'a> {
    input: &'a str,
    data: OnceCell<(Rc<str>, Vec<(usize, usize)>)>,
}

impl<'a> SourceMap<'a> {
    pub(super) fn new(input: &'a str) -> Self {
        Self { input, data: OnceCell::new() }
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
            let (mut units, mut byte) = index[i - 1];
            for ch in source[byte..].chars() {
                if units >= pos {
                    break;
                }
                units += ch.len_utf16();
                byte += ch.len_utf8();
            }
            (units == pos).then_some(byte)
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
