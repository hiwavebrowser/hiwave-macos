//! What a caller asks a font lookup for.

use rustkit_css::font_options::FontOptions;
use std::sync::Arc;

/// The style a face is asked for.
#[derive(Debug, Clone, Default)]
pub struct FaceRequest {
    pub weight: u16,
    pub italic: bool,
    pub options: Option<Arc<FontOptions>>,
}

impl FaceRequest {
    pub fn new(weight: u16, italic: bool) -> Self {
        FaceRequest { weight, italic, options: None }
    }

    /// With the options `list` carries.
    pub fn in_list(list: &str, weight: u16, italic: bool) -> Self {
        FaceRequest { weight, italic, options: FontOptions::of_list(list).map(Arc::new) }
    }

    /// `web_face` (`webfonts::face_id`), told apart by these options: what names a face at them.
    pub fn face_key(&self, web_face: u64) -> u64 {
        use std::hash::{Hash, Hasher};
        let Some(options) = &self.options else { return web_face };
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (web_face, options.entry()).hash(&mut hasher);
        hasher.finish()
    }

    pub fn stretch(&self) -> f32 {
        self.options.as_ref().map_or(100.0, |o| o.stretch)
    }
}
