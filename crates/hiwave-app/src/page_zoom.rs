//! Page zoom in the app (#988): Cmd +/-/0, the View menu, the percentage in the address bar, and
//! each site's value kept in `site-zoom.json`. The zooming itself is the engine's
//! (`rustkit_engine::SiteZooms`, `Engine::set_view_zoom`).

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use rustkit_engine::{zoom_step_down, zoom_step_up, SiteZooms};
use tracing::{info, warn};

use crate::state::{load_json_keep_aside, write_atomic, AppState};
use crate::ChromeUi;

/// The kept values every content view reads.
pub(crate) fn site_zooms() -> &'static SiteZooms {
    static ZOOMS: OnceLock<SiteZooms> = OnceLock::new();
    ZOOMS.get_or_init(SiteZooms::default)
}

fn file(data_dir: &Path) -> PathBuf {
    data_dir.join("site-zoom.json")
}

pub(crate) fn load(zooms: &SiteZooms, data_dir: &Path) {
    let (saved, _) = load_json_keep_aside::<std::collections::BTreeMap<String, f32>>(&file(data_dir), "site zoom");
    zooms.load(saved.unwrap_or_default());
}

fn save(zooms: &SiteZooms, data_dir: &Path) -> Result<(), String> {
    let data = serde_json::to_vec_pretty(&zooms.all()).map_err(|e| e.to_string())?;
    write_atomic(&file(data_dir), &data).map_err(|e| e.to_string())
}

/// Forget every site's zoom, on disk too: part of "cookies and site data".
pub(crate) fn clear(zooms: &SiteZooms, data_dir: &Path) -> Result<(), String> {
    zooms.clear();
    match std::fs::remove_file(file(data_dir)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ZoomStep {
    In,
    Out,
    Reset,
}

/// The page zoom command: move `url`'s site one step and keep it. Returns whether it changed.
pub(crate) fn change(zooms: &SiteZooms, url: &url::Url, step: ZoomStep, data_dir: &Path) -> bool {
    let now = zooms.get(url);
    let next = match step {
        ZoomStep::In => zoom_step_up(now),
        ZoomStep::Out => zoom_step_down(now),
        ZoomStep::Reset => 1.0,
    };
    if !zooms.set(url, next) {
        return false;
    }
    info!(percent = (next * 100.0).round() as u32, "page zoom");
    if let Err(error) = save(zooms, data_dir) {
        warn!(%error, "page zoom not saved");
    }
    true
}

/// The shown tab's address, as the app keeps it.
pub(crate) fn active_url(state: &AppState) -> Option<url::Url> {
    state.shell.get_active_tab().map(|tab| tab.url.clone())
}

/// Show the zoom of the page at `url` in the address bar (nothing at 100%).
pub(crate) fn show(chrome: &impl ChromeUi, url: Option<&url::Url>) {
    let zoom = url.map_or(1.0, |url| site_zooms().get(url));
    let _ = chrome.eval(&format!("if(window.updateZoomIndicator) {{ updateZoomIndicator({zoom}); }}"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sites_zoom_is_kept_across_a_restart_and_cleared_with_site_data() {
        let dir = tempfile::tempdir().unwrap();
        let url = |s: &str| url::Url::parse(s).unwrap();
        let zooms = SiteZooms::default();
        load(&zooms, dir.path());
        assert!(change(&zooms, &url("https://example.com/a"), ZoomStep::In, dir.path()));
        assert!(change(&zooms, &url("https://example.com/b"), ZoomStep::In, dir.path()));
        assert!(change(&zooms, &url("https://other.example/"), ZoomStep::Out, dir.path()));
        assert!(!change(&zooms, &url("about:blank"), ZoomStep::In, dir.path()), "a page with no site keeps none");

        let restarted = SiteZooms::default();
        load(&restarted, dir.path());
        assert_eq!(restarted.get(&url("http://example.com/c")), 1.25);
        assert_eq!(restarted.get(&url("https://other.example/x")), 0.9);

        assert!(change(&restarted, &url("https://example.com/"), ZoomStep::Reset, dir.path()));
        assert_eq!(restarted.all().len(), 1, "100% is not kept");
        clear(&restarted, dir.path()).unwrap();
        let after = SiteZooms::default();
        load(&after, dir.path());
        assert!(after.all().is_empty());
        clear(&after, dir.path()).unwrap();
    }
}
