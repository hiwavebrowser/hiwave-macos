use crate::text::{FontCacheKey, FontDisplay, FontFaceRule, FontLoader, TopLevelSite, FONT_CACHE_MAX_BYTES};
use rustkit_css::{FontStretch, FontStyle, FontWeight};

/// Past the budget the longest unused face goes, never one an open document declares.
#[test]
fn font_loader_enforces_byte_budget_and_evicts_partition() {
    let loader = FontLoader::new();
    let site_a = TopLevelSite::from_site("https://a.example");
    let site_b = TopLevelSite::from_site("https://b.example");
    let make_rule = |family: &str, src: &str| FontFaceRule {
        family: family.to_string(),
        src: src.to_string(),
        weight: FontWeight::NORMAL,
        weights: None,
        stretches: None,
        variations: None,
        style: FontStyle::Normal,
        stretch: FontStretch::Normal,
        unicode_range: None,
        display: FontDisplay::Auto,
    };
    let chunk = 16 << 20;
    let face = |i: usize| {
        let rule = make_rule(&format!("Face{i}"), &format!("https://a.example/{i}.woff2"));
        FontCacheKey::new(site_a.clone(), &rule)
    };
    for i in 0..4 {
        loader.insert_loaded(face(i), vec![0u8; chunk]);
    }
    assert!(loader.over_budget());
    loader.trim(&(0..4).map(face).collect());
    assert_eq!(loader.set_version(&site_a), (4, 0), "every face is declared: all stay");
    loader.trim(&[face(0)].into());
    assert_eq!(loader.set_version(&site_a), (3, 1));
    assert!(loader.is_loaded_key(&face(0)) && !loader.is_loaded_key(&face(1)), "the oldest spare face went");
    assert!(
        loader.loaded_bytes() <= FONT_CACHE_MAX_BYTES,
        "loaded_bytes {} exceeded budget {}",
        loader.loaded_bytes(),
        FONT_CACHE_MAX_BYTES
    );
    let (held, file) = (loader.loaded_bytes(), std::sync::Arc::new(vec![0u8; 1000]));
    loader.insert_shared(face(5), file.clone());
    loader.insert_shared(face(6), file);
    assert_eq!(loader.loaded_bytes(), held + 1000, "a file two rules share counts once");
    let rule_b = make_rule("FaceB", "https://b.example/b.woff2");
    loader.insert_loaded(FontCacheKey::new(site_b.clone(), &rule_b), vec![0u8; 1024]);
    loader.evict_partition(&site_a);
    assert_eq!(loader.faces_for(&site_a).len(), 0);
    assert_eq!(loader.faces_for(&site_b).len(), 1);
}
