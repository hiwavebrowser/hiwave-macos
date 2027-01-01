//! The images one page has: every fetched image its document and its frames' documents show.
//!
//! The image cache is divided by site, as the network cache is (`Request::cache_site`): a top-level page has a
//! store of its own, its frames of the same site share it, and it goes on to the view's next document only when
//! that is of the same site. What a page can see of an image (its size, its pixels in a canvas, how soon it is
//! there) then comes from what this site asked for itself.
//!
//! An inline `<svg>` and a `data:` SVG are keyed by their own content and stay in `LayoutCtx::svg_cache`.

use std::cell::{Cell, Ref, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use rustkit_image::ImageManager;
use rustkit_net::RequestDestination;
use rustkit_svg::SvgDocument;
use url::Url;

use crate::canvas_paint::CanvasSvgs;
use crate::image_slots::ImageSlots;
use crate::layout_ctx::{LayoutCtx, ViewLayout};
use crate::{Engine, EngineViewId};

pub(crate) struct PageImages {
    /// Decoded raster images, and where each response came from.
    pub(crate) manager: Arc<ImageManager>,
    /// Fetched SVG images by URL.
    svgs: RefCell<HashMap<String, SvgDocument>>,
    /// The same, for the canvas image loader.
    pub(crate) canvas_svgs: CanvasSvgs,
    /// Where the page's images load, its frames' among them.
    pub(crate) slots: Arc<ImageSlots>,
    /// The top-level page's site; `None` when it has none, and then the next document gets a new store.
    site: Option<String>,
    /// Tells this store from every other in [`Self::generation`].
    serial: u64,
    svg_changes: Cell<u64>,
}

impl PageImages {
    /// An empty store that decodes on `decoder`'s threads.
    pub(crate) fn new(decoder: &ImageManager, site: Option<String>) -> Rc<Self> {
        Self::with_slots(decoder, site, Arc::default())
    }

    fn with_slots(decoder: &ImageManager, site: Option<String>, slots: Arc<ImageSlots>) -> Rc<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let manager = Arc::new(decoder.empty_sibling());
        manager.begin_page();
        Rc::new(Self {
            manager,
            svgs: RefCell::default(),
            canvas_svgs: Default::default(),
            slots,
            site,
            serial: NEXT.fetch_add(1, Ordering::Relaxed),
            svg_changes: Cell::new(0),
        })
    }

    /// The store of a frame whose loads are cached under `site`: the page's own, or for a frame of another site one of
    /// its own. (No document of another site loads in a frame yet. A page's frame commit names the page's images
    /// only, so whoever brings such frames has to add theirs to it: until then their images would not be drawn.)
    pub(crate) fn for_frame(self: &Rc<Self>, decoder: &ImageManager, site: &Option<String>) -> Rc<Self> {
        match self.site == *site {
            true => self.clone(),
            false => Self::with_slots(decoder, site.clone(), self.slots.clone()),
        }
    }

    pub(crate) fn svgs(&self) -> Ref<'_, HashMap<String, SvgDocument>> {
        self.svgs.borrow()
    }

    pub(crate) fn holds(&self, url: &Url) -> bool {
        self.manager.is_cached(url) || self.svgs.borrow().contains_key(url.as_str())
    }

    pub(crate) fn keep_svgs(&self, fetched: Vec<(String, SvgDocument)>) {
        if fetched.is_empty() {
            return;
        }
        if let Ok(mut svgs) = self.canvas_svgs.lock() {
            svgs.extend(fetched.iter().map(|(url, svg)| (url.clone(), Arc::new(svg.clone()))));
        }
        self.svgs.borrow_mut().extend(fetched);
        self.svg_changes.set(self.svg_changes.get() + 1);
    }

    /// Moves when an image arrives or goes, and differs between two stores.
    fn generation(&self) -> u64 {
        (self.serial << 40).wrapping_add(self.manager.cache_generation()).wrapping_add(self.svg_changes.get())
    }

    fn clear(&self) {
        self.manager.clear_cache();
        self.svgs.borrow_mut().clear();
        if let Ok(mut svgs) = self.canvas_svgs.lock() {
            svgs.clear();
        }
        self.svg_changes.set(self.svg_changes.get() + 1);
    }

    /// The network URLs held.
    fn urls(&self) -> Vec<Url> {
        let rasters = self.manager.get_all_cached().into_iter().map(|(url, _)| url);
        let svgs = self.svgs.borrow();
        rasters
            .chain(svgs.keys().filter_map(|url| Url::parse(url).ok()))
            .filter(|url| matches!(url.scheme(), "http" | "https"))
            .collect()
    }
}

impl LayoutCtx {
    /// The images of the view being built; outside a build of a view, a store no page has.
    pub(crate) fn images(&self) -> Rc<PageImages> {
        self.with_building_lay(|lay| self.images_for(lay)).unwrap_or_else(|| self.viewless_images.clone())
    }

    pub(crate) fn images_for(&self, lay: &ViewLayout) -> Rc<PageImages> {
        lay.images.borrow().clone().unwrap_or_else(|| self.viewless_images.clone())
    }

    /// What an `<img>`'s natural size can come from has changed when this moves: a raster image entered or left
    /// the view's store, an SVG image arrived, or a load failed. The kept box tree records it at its build and is refused when
    /// it differs (#1304; the SVG half after batch 108).
    pub(crate) fn image_generation(&self, lay: &ViewLayout) -> u64 {
        let failed = lay.failed_images.borrow().moves;
        self.images_for(lay).generation().wrapping_add(self.svg_images.get()).wrapping_add(failed)
    }
}

impl Engine {
    /// The images of view `id`'s page.
    pub(crate) fn images_of(&self, id: EngineViewId) -> Rc<PageImages> {
        match self.views.get(&id) {
            Some(view) => self.lctx.images_for(&view.lay),
            None => self.lctx.viewless_images.clone(),
        }
    }

    /// View `id` has committed a document (its URL is the new one). A top-level page keeps the store of the page
    /// before it when both are of one site and the request filter would let every image in it load now; anything
    /// else starts empty. A frame has its page's store for as long as it lives.
    pub(crate) fn settle_page_images(&self, id: EngineViewId) {
        let Some(view) = self.views.get(&id).filter(|view| view.framed_in.is_none()) else { return };
        let site = self.cache_site(id);
        let held = self.lctx.images_for(&view.lay);
        let referrer = self.subresource_referrer(id);
        let kept = site.is_some()
            && held.site == site
            && held.urls().into_iter().all(|url| self.loader.permits(&referrer.get_for(url, RequestDestination::Image)));
        if kept {
            held.manager.begin_page();
        } else {
            *view.lay.images.borrow_mut() = Some(PageImages::new(&self.lctx.image_manager, site));
        }
    }

    /// Every store there is, each once.
    fn image_stores(&self) -> Vec<Rc<PageImages>> {
        let mut stores = vec![self.lctx.viewless_images.clone()];
        for view in self.views.values() {
            let store = self.lctx.images_for(&view.lay);
            if !stores.iter().any(|known| Rc::ptr_eq(known, &store)) {
                stores.push(store);
            }
        }
        stores
    }

    /// Check if an image is cached, for any page.
    pub fn is_image_cached(&self, url: &Url) -> bool {
        self.image_stores().iter().any(|store| store.manager.is_cached(url))
    }

    /// Get a cached image's dimensions.
    pub fn get_image_dimensions(&self, url: &Url) -> Option<(u32, u32)> {
        self.image_stores()
            .iter()
            .find_map(|store| store.manager.get_cached(url))
            .map(|img| (img.natural_width, img.natural_height))
    }

    /// Clear the image cache, every page's.
    pub fn clear_image_cache(&self) {
        self.image_stores().iter().for_each(|store| store.clear());
    }
}
