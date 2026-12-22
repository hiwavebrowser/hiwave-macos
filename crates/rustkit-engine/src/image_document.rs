//! A generated <img> belongs to the response that created the document.
//! Only that node can use the private paint key, until its first source write.

use crate::engine_resources::image_svg;
use crate::layout_ctx::{LayoutCtx, ViewLayout};
use crate::{Engine, EngineError, EngineViewId};
use rustkit_dom::Document;
use rustkit_image::{DocumentImage, ImageError};
use std::rc::{Rc, Weak};
use url::Url;

pub(crate) struct ImageDocument {
    node: usize,
    url: Url,
    image: DocumentImage,
    svg: Option<Weak<LayoutCtx>>,
    pub(crate) valid: bool,
}

impl ImageDocument {
    pub(crate) fn matches(&self, node: usize, src: &str) -> bool {
        self.node == node && self.url.as_str() == src
    }

    pub(crate) fn key(&self) -> &Url {
        self.image.key()
    }

    pub(crate) fn paint_key(&self) -> &str {
        if self.valid {
            self.key().as_str()
        } else {
            ""
        }
    }
}

impl Engine {
    pub(crate) async fn decode_image_document(
        &self,
        id: EngineViewId,
        document: &Document,
        url: &Url,
        headers: &http::HeaderMap,
        body: bytes::Bytes,
        mut hops: Vec<Url>,
    ) -> Result<Box<ImageDocument>, EngineError> {
        let node = document
            .get_elements_by_tag_name_shadow_including("img")
            .first()
            .ok_or_else(|| EngineError::RenderError("image document missing its image".into()))?
            .id
            .raw();
        let ctx = &self.lctx;
        hops.push(url.clone());
        let mut image = DocumentImage::new(ctx.image_manager.clone(), hops)
            .map_err(|e| EngineError::RenderError(e.to_string()))?;
        let mime = rustkit_net::document_type::declared_type(headers);
        let mut svg = None;
        let valid = match image
            .decode(mime.as_deref(), body.into(), self.decode_nav(id))
            .await
        {
            Ok(()) => true,
            Err(ImageError::Svg(xml)) => match rustkit_svg::SvgDocument::parse(&xml) {
                Ok(doc) => {
                    let doc = image_svg(doc);
                    let key = image.key().to_string();
                    if let Ok(mut svgs) = ctx.canvas_svgs.lock() {
                        svgs.insert(key.clone(), std::sync::Arc::new(doc.clone()));
                    }
                    ctx.svg_cache.borrow_mut().insert(key, doc);
                    ctx.svg_images.set(ctx.svg_images.get() + 1);
                    svg = Some(Rc::downgrade(ctx));
                    true
                }
                Err(_) => false,
            },
            // A broken image must also own its result. Retrying the URL here
            // could silently replace it with an older, successful response.
            Err(_) => false,
        };
        Ok(Box::new(ImageDocument {
            node,
            url: url.clone(),
            image,
            svg,
            valid,
        }))
    }
}

impl Drop for ImageDocument {
    fn drop(&mut self) {
        if let Some(ctx) = self.svg.as_ref().and_then(Weak::upgrade) {
            let key = self.key().as_str();
            ctx.svg_cache.borrow_mut().remove(key);
            if let Ok(mut svgs) = ctx.canvas_svgs.lock() {
                svgs.remove(key);
            }
        }
    }
}

impl ViewLayout {
    pub(crate) fn install_image_document(&self, image: Box<ImageDocument>) {
        self.loaded_images.borrow_mut().due = true;
        self.image_document.replace(Some(image));
    }

    pub(crate) fn release_image_document(&self, node: usize) -> bool {
        let mut slot = self.image_document.borrow_mut();
        if slot.as_ref().is_some_and(|image| image.node == node) {
            slot.take();
            return true;
        }
        false
    }

    pub(crate) fn skip_document_image(&self, elements: &mut Vec<(usize, String, Url)>) {
        if let Some(image) = self.image_document.borrow().as_deref() {
            elements.retain(|(node, _, url)| !image.matches(*node, url.as_str()));
        }
    }
}
