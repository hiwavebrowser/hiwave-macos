//! Page zoom (#988), as Chrome's Cmd +/-: the page is laid out in a viewport `1 / zoom` as large and
//! drawn `zoom` times as big, so text wraps anew and is rasterised at the size it is shown at.
//!
//! Three units. The engine works in CSS px. The window talks in points: the view's bounds
//! ([`ViewState::css_size`]), input, and a frame's scroll offsets are `zoom` points per CSS px
//! (`page_protocol`, `FrameCommit`). The surface is in device px, `backing` of them per point (2 on a
//! Retina display). A list is drawn at `zoom * backing` ([`ViewState::device_scale`],
//! `Renderer::set_scale`), and `rustkit_css::device_scale` tells layout where the device px are, for
//! what Chrome snaps to them.

use super::*;
use std::sync::Mutex;

/// Chrome's zoom steps (148.0.7778.216, chrome://settings/appearance).
pub const ZOOM_STEPS: [f32; 16] = [
    0.25,
    1.0 / 3.0,
    0.5,
    2.0 / 3.0,
    0.75,
    0.8,
    0.9,
    1.0,
    1.1,
    1.25,
    1.5,
    1.75,
    2.0,
    2.5,
    3.0,
    4.0,
];

/// The largest step; apart from the list so the list reads as the menu does.
pub const ZOOM_MAX: f32 = 5.0;

const SAME: f32 = 0.001;

/// The step above `zoom`, or `zoom` itself at the top.
pub fn zoom_step_up(zoom: f32) -> f32 {
    ZOOM_STEPS.into_iter().chain([ZOOM_MAX]).find(|s| *s > zoom + SAME).unwrap_or(ZOOM_MAX)
}

/// The step below `zoom`, or the smallest.
pub fn zoom_step_down(zoom: f32) -> f32 {
    ZOOM_STEPS.into_iter().rev().find(|s| *s < zoom - SAME).unwrap_or(ZOOM_STEPS[0])
}

/// Each site's zoom, by host, shared by every view of the app. As in Chrome a site's tabs zoom
/// together and `http` and `https` share a value. A host at 100% is not kept.
#[derive(Debug, Clone, Default)]
pub struct SiteZooms(Arc<Mutex<HashMap<String, f32>>>);

impl SiteZooms {
    /// The key a URL's zoom is kept under; `None` for a page that keeps none (`about:`, `data:`).
    pub fn host_of(url: &Url) -> Option<String> {
        matches!(url.scheme(), "http" | "https" | "file")
            .then(|| url.host_str().unwrap_or("").to_string())
    }

    pub fn get(&self, url: &Url) -> f32 {
        let Some(host) = Self::host_of(url) else { return 1.0 };
        self.0.lock().ok().and_then(|map| map.get(&host).copied()).unwrap_or(1.0)
    }

    /// Returns whether the value changed.
    pub fn set(&self, url: &Url, zoom: f32) -> bool {
        let (Some(host), Ok(mut map)) = (Self::host_of(url), self.0.lock()) else { return false };
        let zoom = clamp(zoom);
        let before = if (zoom - 1.0).abs() < SAME { map.remove(&host) } else { map.insert(host, zoom) };
        (before.unwrap_or(1.0) - zoom).abs() >= SAME
    }

    pub fn clear(&self) {
        if let Ok(mut map) = self.0.lock() {
            map.clear();
        }
    }

    /// Every kept value, for the file they are saved in.
    pub fn all(&self) -> std::collections::BTreeMap<String, f32> {
        self.0.lock().map(|map| map.iter().map(|(h, z)| (h.clone(), *z)).collect()).unwrap_or_default()
    }

    pub fn load(&self, saved: impl IntoIterator<Item = (String, f32)>) {
        if let Ok(mut map) = self.0.lock() {
            map.extend(saved.into_iter().filter(|(_, z)| z.is_finite()).map(|(h, z)| (h, clamp(z))));
        }
    }
}

fn clamp(zoom: f32) -> f32 {
    if zoom.is_finite() {
        zoom.clamp(ZOOM_STEPS[0], ZOOM_MAX)
    } else {
        1.0
    }
}

impl ViewState {
    /// Device px per CSS px: the page's `devicePixelRatio`.
    pub(crate) fn device_scale(&self) -> f32 {
        self.zoom * self.backing
    }

    /// `bounds` (points) as the page's viewport in CSS px. A frame's bounds are its
    /// iframe's content box, in CSS px already.
    pub(crate) fn css_size(&self, bounds: Bounds) -> (f32, f32) {
        let zoom = if self.bounds_are_css { 1.0 } else { self.zoom };
        (bounds.width as f32 / zoom, bounds.height as f32 / zoom)
    }
}

/// A CSS length as the whole number `innerWidth` and `innerHeight` report: the nearest, a half down
/// (Chrome 148 at 125%: 604.8 is 605; at 200%: 234.5 is 234).
pub(crate) fn whole_px(css: f32) -> f64 {
    f64::from((css + 0.499).floor())
}

impl Engine {
    pub fn view_zoom(&self, id: EngineViewId) -> f32 {
        self.views.get(&id).map_or(1.0, |view| view.zoom)
    }

    /// The view's viewport in whole CSS px, for reports; 0 x 0 before it has a size.
    pub(crate) fn report_viewport(&self, view: &ViewState) -> (u32, u32) {
        let bounds = view
            .headless_bounds
            .or_else(|| self.presenter.as_ref().and_then(|presenter| presenter.host_bounds(view.viewhost_id).ok()));
        bounds.map_or((0, 0), |bounds| {
            let (width, height) = view.css_size(bounds);
            (whole_px(width) as u32, whole_px(height) as u32)
        })
    }

    /// [`Self::enter_zoom`] for a turn of the view's script, which reads the pixel ratio and media
    /// queries of the thread: another view of it may have run last.
    pub(crate) fn enter_scale(&self, id: EngineViewId) {
        if let Some(view) = self.views.get(&id) {
            rustkit_css::device_scale::set(view.device_scale());
        }
    }

    /// Make this view's zoom the one layout and media queries on this thread use, and give its
    /// viewport in CSS px.
    pub(crate) fn enter_zoom(&self, id: EngineViewId, bounds: Bounds) -> (f32, f32) {
        rustkit_css::device_scale::set(self.views.get(&id).map_or(1.0, ViewState::device_scale));
        self.views
            .get(&id)
            .map_or((bounds.width as f32, bounds.height as f32), |view| view.css_size(bounds))
    }

    /// Zoom a view: the page is laid out again and hears `resize`. The scroll offset stays where it
    /// was in CSS px, as in Chrome. Returns whether anything changed.
    pub fn set_view_zoom(&mut self, id: EngineViewId, zoom: f32) -> Result<bool, EngineError> {
        self.rescale(id, Some(clamp(zoom)), None)
    }

    /// The device px per point of the display the view is on. The surface takes the size, and the
    /// page is laid out and drawn again at it.
    pub fn set_view_backing(&mut self, id: EngineViewId, backing: f32) -> Result<bool, EngineError> {
        if !(backing.is_finite() && (0.5..=4.0).contains(&backing)) {
            return Ok(false);
        }
        self.rescale(id, None, Some(backing))
    }

    fn rescale(&mut self, id: EngineViewId, zoom: Option<f32>, backing: Option<f32>) -> Result<bool, EngineError> {
        let view = self.views.get_mut(&id).ok_or(EngineError::ViewNotFound(id))?;
        let next = (zoom.unwrap_or(view.zoom), backing.unwrap_or(view.backing));
        if (view.zoom - next.0).abs() < SAME && (view.backing - next.1).abs() < SAME {
            return Ok(false);
        }
        let backing_moved = view.backing != next.1;
        (view.zoom, view.backing) = next;
        let framed = view.bounds_are_css;
        let frames: Vec<EngineViewId> = view.frames.values().map(|frame| frame.view).collect();
        for frame in frames {
            self.rescale(frame, zoom, backing)?;
        }
        if backing_moved && !framed {
            if let Some(bounds) = self.stored_viewport_bounds(id) {
                self.apply_view_bounds(id, bounds)?;
            }
        }
        let Some(view) = self.views.get_mut(&id).filter(|view| view.document.is_some()) else {
            return Ok(true);
        };
        // The page reads another viewport or pixel ratio even when the bounds are the same.
        view.announced_viewport = None;
        view.pending_resize = None;
        if let Some(bounds) = self.stored_viewport_bounds(id) {
            self.layout_after_resize(id, bounds)?;
        }
        Ok(true)
    }

    /// Give a view the zoom kept for its document's site. Without a store
    /// (`EngineConfig::site_zooms`) it keeps the zoom it has.
    pub fn apply_site_zoom(&mut self, id: EngineViewId) -> Result<bool, EngineError> {
        let view = self.views.get(&id).ok_or(EngineError::ViewNotFound(id))?;
        let Some(zoom) = self.site_zoom(view.url.as_ref(), view.app_owned) else { return Ok(false) };
        self.set_view_zoom(id, zoom)
    }

    /// The zoom a document at `url` starts with; `None` to keep the view's.
    pub(crate) fn site_zoom(&self, url: Option<&Url>, app_owned: bool) -> Option<f32> {
        let zooms = self.config.site_zooms.as_ref().filter(|_| !app_owned)?;
        Some(url.map_or(1.0, |url| zooms.get(url)))
    }
}

pub(crate) fn scale_point((x, y): (f32, f32), zoom: f32) -> (f32, f32) {
    (x * zoom, y * zoom)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_walk_chromes_list() {
        let mut z = 1.0;
        let mut up = Vec::new();
        for _ in 0..10 {
            z = zoom_step_up(z);
            up.push((z * 100.0).round() as u32);
        }
        assert_eq!(up, [110, 125, 150, 175, 200, 250, 300, 400, 500, 500]);
        let mut down = Vec::new();
        z = 1.0;
        for _ in 0..8 {
            z = zoom_step_down(z);
            down.push((z * 100.0).round() as u32);
        }
        assert_eq!(down, [90, 80, 75, 67, 50, 33, 25, 25]);
        assert_eq!(zoom_step_down(ZOOM_MAX), 4.0);
        // Between two steps (a value from an older list), the nearest on that side.
        assert_eq!((zoom_step_up(1.2), zoom_step_down(1.2)), (1.25, 1.1));
    }

    #[test]
    fn a_site_keeps_its_zoom_and_100_percent_is_not_kept() {
        let zooms = SiteZooms::default();
        let url = |s: &str| Url::parse(s).unwrap();
        assert!(zooms.set(&url("https://example.com/a"), 1.5));
        assert!(!zooms.set(&url("http://example.com/b"), 1.5));
        assert_eq!(zooms.get(&url("http://example.com/c?d")), 1.5);
        assert_eq!(zooms.get(&url("https://other.example/")), 1.0);
        assert_eq!(zooms.get(&url("about:blank")), 1.0);
        assert!(zooms.set(&url("https://example.com/"), 1.0));
        assert!(zooms.all().is_empty());
        zooms.load([("example.com".to_string(), 40.0), ("bad".to_string(), f32::NAN)]);
        assert_eq!(zooms.all(), [("example.com".to_string(), 5.0)].into_iter().collect());
        zooms.clear();
        assert!(zooms.all().is_empty());
    }
}
