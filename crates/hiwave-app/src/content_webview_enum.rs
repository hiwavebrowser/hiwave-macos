//! Content webview wrapper for macOS (RustKit)

#[cfg(target_os = "macos")]
use super::content_webview_trait::{ContentWebViewOps, Rect};
#[cfg(target_os = "macos")]
use super::webview_rustkit::RustKitView;
#[cfg(target_os = "macos")]
use std::sync::Arc;

/// Content webview backed by RustKit on macOS.
#[cfg(target_os = "macos")]
#[allow(dead_code)]
pub enum ContentWebView {
    RustKit(Arc<RustKitView>),
}

#[cfg(target_os = "macos")]
impl ContentWebViewOps for ContentWebView {
    fn load_url(&self, url: &str, by: crate::NavInitiator) -> Result<(), String> {
        match self {
            ContentWebView::RustKit(v) => v.wry_load_url_by(url, by),
        }
    }

    fn load_html(&self, html: &str) -> Result<(), String> {
        match self {
            ContentWebView::RustKit(v) => v.wry_load_html(html),
        }
    }

    fn load_internal_page(&self, html: &str) -> Result<(), String> {
        match self {
            ContentWebView::RustKit(v) => v
                .load_internal_page(html)
                .map_err(|e| format!("Failed to load HTML: {}", e)),
        }
    }

    fn evaluate_script(&self, script: &str) -> Result<(), String> {
        match self {
            ContentWebView::RustKit(v) => v.wry_evaluate_script(script),
        }
    }

    fn set_bounds(&self, rect: Rect) -> Result<(), String> {
        match self {
            ContentWebView::RustKit(v) => v.wry_set_bounds(rect),
        }
    }

    fn report_console_error(&self, message: &str) {
        match self {
            ContentWebView::RustKit(v) => v.report_console_error(message),
        }
    }

    fn take_keyboard(&self) {
        match self {
            ContentWebView::RustKit(v) => v.grab_keyboard(),
        }
    }

    fn set_storage_tab(&self, tab: u64) -> bool {
        match self {
            ContentWebView::RustKit(v) => v.set_storage_tab(tab),
        }
    }

    fn set_close_rights(&self, opened_by_page: bool) {
        match self {
            ContentWebView::RustKit(v) => {
                v.set_close_rights(opened_by_page);
            }
        }
    }

    fn unload_to_blank(&self) {
        match self {
            ContentWebView::RustKit(v) => v.unload_to_blank(),
        }
    }

    fn load_asked_by(&self, url: &str, by: rustkit_engine::AskedBy) {
        match self {
            ContentWebView::RustKit(v) => v.load_asked_by(url, by),
        }
    }
}

#[cfg(target_os = "macos")]
impl ContentWebView {
    /// Process events (for RustKit)
    #[allow(dead_code)]
    pub fn process_events(&self) {
        match self {
            ContentWebView::RustKit(v) => {
                v.process_events();
            }
        }
    }

    /// Render (for RustKit)
    #[allow(dead_code)]
    pub fn render(&self) {
        match self {
            ContentWebView::RustKit(v) => v.render(),
        }
    }
}
