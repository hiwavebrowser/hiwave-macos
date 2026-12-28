//! ICU indexes the original UTF-16 input. Store one packed end per segment,
//! so iterators and containing() share the same immutable boundary table.
use icu_segmenter::{
    options::{SentenceBreakOptions, WordBreakOptions},
    GraphemeClusterSegmenter, SentenceSegmenter, WordSegmenter,
};

pub(super) fn boundaries(locale: &str, kind: &str, input: &[u16]) -> Option<Vec<u16>> {
    let data = boa_icu_provider::buffer();
    let id = locale.parse::<icu_locale::LanguageIdentifier>().ok()?;
    let mut out = Vec::new();
    let mut end = 0;
    let mut push = |offset: usize, word: bool| {
        if offset <= end || offset > input.len() || offset > i32::MAX as usize {
            return None;
        }
        out.try_reserve(2).ok()?;
        out.push(offset as u16);
        out.push((offset >> 16) as u16 | (u16::from(word) << 15));
        end = offset;
        Some(())
    };
    match kind {
        "grapheme" => {
            let seg = GraphemeClusterSegmenter::try_new_with_buffer_provider(&data).ok()?;
            for offset in seg.as_borrowed().segment_utf16(input).skip(1) {
                push(offset, false)?;
            }
        }
        "word" => {
            let mut options = WordBreakOptions::default();
            options.content_locale = Some(&id);
            let seg = WordSegmenter::try_new_auto_with_buffer_provider(&data, options).ok()?;
            for (offset, ty) in seg.as_borrowed().segment_utf16(input).iter_with_word_type().skip(1) {
                push(offset, ty.is_word_like())?;
            }
        }
        "sentence" => {
            let mut options = SentenceBreakOptions::default();
            options.content_locale = Some(&id);
            let seg = SentenceSegmenter::try_new_with_buffer_provider(&data, options).ok()?;
            for offset in seg.as_borrowed().segment_utf16(input).skip(1) {
                push(offset, false)?;
            }
        }
        _ => return None,
    }
    (end == input.len()).then_some(out)
}
