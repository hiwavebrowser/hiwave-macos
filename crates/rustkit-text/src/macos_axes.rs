//! Reading and setting a Core Text font's variation axes, by tag. (Core Graphics sets them by name,
//! and Core Text then overrides an optical size set that way with the text size's.)

use core_foundation::base::{CFType, TCFType};
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use core_text::font::{CTFont, CTFontRef};
use core_text::font_descriptor::{kCTFontVariationAttribute, new_from_attributes, CTFontDescriptorRef};

extern "C" {
    static kCTFontVariationAxisIdentifierKey: CFStringRef;
    static kCTFontVariationAxisMinimumValueKey: CFStringRef;
    static kCTFontVariationAxisMaximumValueKey: CFStringRef;
    fn CTFontCopyVariation(font: CTFontRef) -> CFDictionaryRef;
    fn CTFontCreateCopyWithAttributes(
        font: CTFontRef,
        size: f64,
        matrix: *const std::ffi::c_void,
        attributes: CTFontDescriptorRef,
    ) -> CTFontRef;
}

/// `font` at its size with its axes at `values`. They replace the font's own, so an axis left
/// out stands at the file's default.
pub(crate) fn with_axes(font: CTFont, values: &[(u32, f32)]) -> CTFont {
    if values.is_empty() {
        return font;
    }
    let pairs: Vec<(CFNumber, CFType)> = values
        .iter()
        .map(|&(tag, value)| (CFNumber::from(i64::from(tag)), CFNumber::from(f64::from(value)).as_CFType()))
        .collect();
    let values = CFDictionary::from_CFType_pairs(&pairs);
    // SAFETY: a constant string Core Text exports.
    let key = unsafe { CFString::wrap_under_get_rule(kCTFontVariationAttribute) };
    let descriptor = new_from_attributes(&CFDictionary::from_CFType_pairs(&[(key, values.as_CFType())]));
    // SAFETY: `font` and `descriptor` are live, and the copy follows the create rule.
    unsafe {
        let copy = CTFontCreateCopyWithAttributes(
            font.as_concrete_TypeRef(),
            font.pt_size(),
            std::ptr::null(),
            descriptor.as_concrete_TypeRef(),
        );
        if copy.is_null() { font } else { CTFont::wrap_under_create_rule(copy) }
    }
}

/// The values `font` has set, those at the file's default left out.
fn set_in(font: &CTFont) -> Vec<(u32, f32)> {
    // SAFETY: a copied dictionary of numbers by number, or null.
    let values: CFDictionary<CFNumber, CFNumber> = unsafe {
        let values = CTFontCopyVariation(font.as_concrete_TypeRef());
        if values.is_null() {
            return Vec::new();
        }
        CFDictionary::wrap_under_create_rule(values)
    };
    let (keys, numbers) = values.get_keys_and_values();
    keys.into_iter()
        .zip(numbers)
        .filter_map(|(key, number)| {
            // SAFETY: borrowed from `values`, which outlives them.
            let (key, number) = unsafe { (CFNumber::wrap_under_get_rule(key.cast()), CFNumber::wrap_under_get_rule(number.cast())) };
            Some((u32::try_from(key.to_i64()?).ok()?, number.to_f64()? as f32))
        })
        .collect()
}

/// Each axis's tag and limits.
fn limits_of(font: &CTFont) -> Vec<(u32, f32, f32)> {
    let Some(axes) = font.get_variation_axes() else { return Vec::new() };
    // SAFETY: constant strings Core Text exports.
    let [id, low, high] = unsafe {
        [kCTFontVariationAxisIdentifierKey, kCTFontVariationAxisMinimumValueKey, kCTFontVariationAxisMaximumValueKey]
            .map(|key| CFString::wrap_under_get_rule(key))
    };
    axes.iter()
        .filter_map(|axis| {
            let number = |key: &CFString| axis.find(key)?.downcast::<CFNumber>()?.to_f64();
            let (low, high) = (number(&low)? as f32, number(&high)? as f32);
            (low <= high).then_some((number(&id)? as u32, low, high))
        })
        .collect()
}

/// An installed font with `request`'s `font-variation-settings` (the registry sets a web face's).
/// The system font's weight is one of its axes, so what the font has set is kept; `font-stretch`
/// moves its width (Chrome 148).
pub fn with_font_options(font: CTFont, request: &crate::FaceRequest) -> CTFont {
    const WDTH: [u8; 4] = *b"wdth";
    let Some(options) = &request.options else { return font };
    let system = options.stretch != 100.0 && font.family_name().starts_with('.');
    let stretch = system.then_some((WDTH, options.stretch));
    // The settings come last: they win.
    let asked: Vec<([u8; 4], f32)> = stretch.into_iter().chain(options.variations.iter().copied()).collect();
    if asked.is_empty() {
        return font;
    }
    let limits = limits_of(&font);
    let mut values = set_in(&font);
    let mut changed = false;
    for (tag, value) in &asked {
        let tag = u32::from_be_bytes(*tag);
        if let Some((_, low, high)) = limits.iter().find(|(t, ..)| *t == tag) {
            values.retain(|(t, _)| *t != tag);
            values.push((tag, value.clamp(*low, *high)));
            changed = true;
        }
    }
    if changed { with_axes(font, &values) } else { font }
}
