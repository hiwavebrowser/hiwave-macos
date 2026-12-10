//! SCROLL-LAG phase 1: the frame log. Stub (red): the line and the hooks are not written yet.

/// The input a frame answered.
#[derive(Debug, Clone, PartialEq)]
pub struct InputNote {
    pub kind: &'static str,
    pub dx: f32,
    pub dy: f32,
    pub phase: &'static str,
    pub events: u32,
}

/// The page side of a frame.
#[derive(Debug, Clone, PartialEq)]
pub struct PageWork {
    pub thread: String,
    pub view: u64,
    pub role: &'static str,
    pub url: String,
    pub input: Option<InputNote>,
    pub dispatch_ms: f64,
    pub script_ms: f64,
    pub style_ms: f64,
    pub layout_ms: f64,
    pub paint_ms: f64,
    pub elements_restyled: u64,
    pub boxes_laid_out: u64,
    pub display_items: u64,
    pub layout_passes: u64,
    pub style_builds: u64,
    pub full_rebuilds: u64,
}

/// The presenter's side of a frame.
#[derive(Debug, Clone, PartialEq)]
pub struct PresentWork {
    pub thread: String,
    pub composite_ms: f64,
    pub raster_ms: f64,
    pub present_ms: f64,
    pub commands: u64,
    pub culled: u64,
    pub quads: u64,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn frame_line(
    _t_ms: f64,
    _interval_ms: f64,
    _view: u64,
    _nav: u64,
    _generation: u64,
    _new: bool,
    _page: Option<&PageWork>,
    _present: &PresentWork,
    _input_to_present_ms: Option<f64>,
) -> String {
    String::new()
}

#[cfg(test)]
pub(crate) fn capture_for_this_thread(_on: bool) -> std::rc::Rc<std::cell::RefCell<Vec<String>>> {
    Default::default()
}
