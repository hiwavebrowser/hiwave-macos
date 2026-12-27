//! Segment records are made on demand. Iterators retain only their input
//! collection and position. The collection owns one shared boundary table.
use super::{array_of, canonical_list, Options, OTHER_LANGUAGE};
use crate::iterator::{result, wrong_receiver};
use crate::string::text::{fill, lend, length, work, MAX_LENGTH};
use crate::{kept, link, Out};
use sg_vm::{names, Args, Attrs, Class, Halt, Key, Local, Scope, Store};

const KINDS: [&str; 3] = ["grapheme", "word", "sentence"];

pub(super) fn install<S: Store>(outer: &Scope<'_, S>, intl: Local) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.object()?;
    let maker = cx.constructor("Segmenter", 0, construct::<S>)?;
    cx.define(maker, names::PROTOTYPE, proto, Attrs::NONE)?;
    cx.method(maker, "supportedLocalesOf", 1, supported::<S>)?;
    cx.define(intl, cx.key("Segmenter")?, maker, Attrs::HIDDEN)?;
    link(&cx, proto, maker)?;
    cx.method(proto, "resolvedOptions", 0, resolved::<S>)?;

    let segments = cx.object()?;
    let iter = cx.object_with(cx.at(kept::ITERATOR_PROTO), Class::Ordinary, 0)?;
    let segment = cx.closure("segment", 1, split::<S>, false, 1)?;
    cx.set_slot(segment, 0, segments);
    cx.define(proto, cx.key("segment")?, segment, Attrs::HIDDEN)?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string("Intl.Segmenter")?, Attrs::CONFIGURABLE)?;
    cx.method(segments, "containing", 1, containing::<S>)?;
    let iterate = cx.closure("[Symbol.iterator]", 0, iterator::<S>, false, 1)?;
    cx.set_slot(iterate, 0, iter);
    cx.define(segments, Key::ITERATOR, iterate, Attrs::HIDDEN)?;
    cx.method(iter, "next", 0, next::<S>)?;
    cx.define(iter, Key::TO_STRING_TAG, cx.string("Segmenter String Iterator")?, Attrs::CONFIGURABLE)
}

fn accepts(tag: &str) -> bool {
    matches!(tag, "en" | "en-US" | "en-GB" | "de" | "de-DE" | "ja" | "ja-JP" | "fr" | "fr-FR")
}

fn supported<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let list = canonical_list(cx, args.get(0))?;
    Options::new(cx, args.get(1), "Intl.Segmenter.supportedLocalesOf")?.one_of("localeMatcher", &["best fit", "lookup"])?;
    if !list.iter().all(|tag| accepts(tag)) {
        return Err(OTHER_LANGUAGE);
    }
    array_of(cx, &list)
}

fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let Some(target) = args.new_target() else {
        return Err(cx.type_error("Constructor Intl.Segmenter requires 'new'"));
    };
    let default = cx.get(args.callee(), names::PROTOTYPE)?;
    let proto = cx.get(target, names::PROTOTYPE)?;
    let list = canonical_list(cx, args.get(0))?;
    let opts = Options::new(cx, args.get(1), "Intl.Segmenter")?;
    opts.one_of("localeMatcher", &["best fit", "lookup"])?;
    let tag = list.first().map(String::as_str).or_else(|| cx.locale()).filter(|tag| accepts(tag)).ok_or(OTHER_LANGUAGE)?;
    let kind = opts.one_of("granularity", &KINDS)?;
    let obj = cx.object_with(if cx.is_object(proto) { proto } else { default }, Class::Segmenter, 2)?;
    cx.set_slot(obj, 0, cx.string(tag)?);
    cx.set_slot(obj, 1, cx.int(kind as i32));
    Ok(obj)
}

fn check<S: Store>(cx: &Scope<'_, S>, obj: Local, class: Class, method: &str) -> Result<(), Halt> {
    if !cx.is_object(obj) || cx.class(obj) != class {
        return Err(wrong_receiver(cx, obj, method));
    }
    Ok(())
}

fn resolved<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    check(cx, args.this(), Class::Segmenter, "Intl.Segmenter.prototype.resolvedOptions")?;
    let out = cx.object()?;
    cx.create(out, cx.key("locale")?, cx.slot(args.this(), 0)?)?;
    let kind = cx.to_int32(cx.slot(args.this(), 1)?)? as usize;
    cx.create(out, cx.key("granularity")?, cx.string(KINDS[kind])?)?;
    Ok(out)
}

fn split<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    check(cx, args.this(), Class::Segmenter, "Intl.Segmenter.prototype.segment")?;
    let input = cx.to_string(args.get(0))?;
    let n = length(cx, input);
    if n > MAX_LENGTH / 2 {
        return Err(Halt::Unsupported("segment table size"));
    }
    cx.charge(work(n))?;
    let locale = String::from_utf16_lossy(&cx.units(cx.slot(args.this(), 0)?));
    let kind = cx.slot(args.this(), 1)?;
    let name = KINDS[cx.to_int32(kind)? as usize];
    let offsets = cx.store().with_string(cx.peek(input), |units| cx.segment(&locale, name, units))
        .ok_or(Halt::Unsupported("segment data"))?;
    if offsets.len() % 2 != 0 || offsets.len() / 2 > n || offsets.is_empty() != (n == 0) {
        return Err(Halt::Unsupported("segment table shape"));
    }
    let obj = cx.object_with(cx.slot(args.callee(), 0)?, Class::Segments, 3)?;
    cx.set_slot(obj, 0, input);
    cx.set_slot(obj, 1, cx.string_units(&offsets)?);
    cx.set_slot(obj, 2, kind);
    Ok(obj)
}

fn iterator<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    check(cx, args.this(), Class::Segments, "Segments.prototype[Symbol.iterator]")?;
    let iter = cx.object_with(cx.slot(args.callee(), 0)?, Class::SegmentIterator, 2)?;
    cx.set_slot(iter, 0, args.this());
    cx.set_slot(iter, 1, cx.int(0));
    Ok(iter)
}

fn boundary<S: Store>(cx: &Scope<'_, S>, table: Local, i: usize) -> (usize, bool) {
    lend(cx, table, |s| {
        let high = s.at(i * 2 + 1);
        (usize::from(s.at(i * 2)) | (usize::from(high & 0x7fff) << 16), high >= 0x8000)
    })
}

fn record<'s, S: Store>(cx: &'s Scope<'_, S>, obj: Local, table: Local, i: usize) -> Out<'s> {
    let input = cx.slot(obj, 0)?;
    if i >= length(cx, table) / 2 {
        return Err(Halt::Unsupported("segment index"));
    }
    let start = if i == 0 { 0 } else { boundary(cx, table, i - 1).0 };
    let (end, word) = boundary(cx, table, i);
    let len = length(cx, input);
    if start >= end || end > len {
        return Err(Halt::Unsupported("segment bounds"));
    }
    // A single word or grapheme can span the whole input. Reuse its rooted string.
    let text = if start == 0 && end == len {
        input
    } else {
        fill(cx, end - start, true, |out| {
            lend(cx, input, |s| out.put(s.cut(start, end)));
            Ok(())
        })?
    };
    let value = cx.object()?;
    cx.create(value, cx.key("segment")?, text)?;
    cx.create(value, cx.key("index")?, cx.int(start as i32))?;
    cx.create(value, cx.key("input")?, input)?;
    if cx.to_int32(cx.slot(obj, 2)?)? == 1 {
        cx.create(value, cx.key("isWordLike")?, cx.boolean(word))?;
    }
    Ok(value)
}

fn containing<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let obj = args.this();
    check(cx, obj, Class::Segments, "Segments.prototype.containing")?;
    let at = cx.to_integer(args.get(0))?;
    if at < 0.0 || at >= length(cx, cx.slot(obj, 0)?) as f64 {
        return Ok(cx.undefined());
    }
    let table = cx.slot(obj, 1)?;
    let (mut low, mut high) = (0, length(cx, table) / 2);
    while low < high {
        let mid = low + (high - low) / 2;
        if boundary(cx, table, mid).0 <= at as usize {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    record(cx, obj, table, low)
}

fn next<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let iter = args.this();
    check(cx, iter, Class::SegmentIterator, "Segment Iterator.prototype.next")?;
    let obj = cx.slot(iter, 0)?;
    if cx.is_undefined(obj) {
        return result(cx, cx.undefined(), true);
    }
    let table = cx.slot(obj, 1)?;
    let i = cx.to_int32(cx.slot(iter, 1)?)? as usize;
    if i >= length(cx, table) / 2 {
        cx.set_slot(iter, 0, cx.undefined());
        return result(cx, cx.undefined(), true);
    }
    let value = record(cx, obj, table, i)?;
    cx.set_slot(iter, 1, cx.int((i + 1) as i32));
    result(cx, value, false)
}
