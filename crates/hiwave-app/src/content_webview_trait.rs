//! Content WebView trait for unified interface

use std::sync::Arc;

/// Position and size of a view in window coordinates (replaces `wry::Rect`).
#[derive(Debug, Clone, Copy)]
pub struct Rect {
    pub position: tao::dpi::Position,
    pub size: tao::dpi::Size,
}

/// Trait for content webview operations
pub trait ContentWebViewOps {
    /// `by`: who started the load.
    fn load_url(&self, url: &str, by: crate::NavInitiator) -> Result<(), String>;
    fn load_html(&self, html: &str) -> Result<(), String>;
    /// One of the app's own pages that reads app data (the report page).
    /// A RustKit view gives it the internal page's `window.ipc`; any other
    /// view loads it as plain HTML.
    fn load_internal_page(&self, html: &str) -> Result<(), String> {
        self.load_html(html)
    }
    fn evaluate_script(&self, script: &str) -> Result<(), String>;
    fn set_bounds(&self, rect: Rect) -> Result<(), String>;
    /// An error line in the page's console from the browser itself (not
    /// run as the page's script). A view without a console drops it.
    fn report_console_error(&self, _message: &str) {}
    /// Route the keyboard to the page (the window's first responder), as a
    /// click on it does. A view that is not RustKit: nothing.
    fn take_keyboard(&self) {}
    /// #1839 R2: the next page loaded here is the app's tab `tab`'s, so its
    /// `sessionStorage` is that tab's; a view that showed another tab is
    /// emptied. Whether the view was not `tab`'s until now. A view that is
    /// not RustKit: nothing.
    fn set_storage_tab(&self, _tab: u64) -> bool {
        false
    }
    /// WINDOW-CLOSE: what this tab's page may do with `window.close()`
    /// ([`super::webview_rustkit::RustKitView::set_close_rights`]). A view that is not RustKit: nothing.
    fn set_close_rights(&self, _opened_by_page: bool) {}
    /// Unload the current page to a clean blank surface (closing the last open tab).
    fn unload_to_blank(&self) {}

    /// Who asked for `url`, right before it is loaded here ([`rustkit_engine::AskedBy`]).
    #[cfg(target_os = "macos")]
    fn load_asked_by(&self, _url: &str, _by: rustkit_engine::AskedBy) {}
}

// Implement for RustKitView
#[cfg(target_os = "macos")]
impl ContentWebViewOps for super::webview_rustkit::RustKitView {
    fn load_url(&self, url: &str, by: crate::NavInitiator) -> Result<(), String> {
        self.wry_load_url_by(url, by)
    }

    fn load_html(&self, html: &str) -> Result<(), String> {
        self.wry_load_html(html)
    }

    fn load_internal_page(&self, html: &str) -> Result<(), String> {
        super::webview_rustkit::RustKitView::load_internal_page(self, html).map_err(|e| format!("Failed to load HTML: {}", e))
    }

    fn evaluate_script(&self, script: &str) -> Result<(), String> {
        self.wry_evaluate_script(script)
    }

    fn set_bounds(&self, rect: Rect) -> Result<(), String> {
        self.wry_set_bounds(rect)
    }

    fn report_console_error(&self, message: &str) {
        super::webview_rustkit::RustKitView::report_console_error(self, message)
    }

    fn take_keyboard(&self) {
        self.grab_keyboard()
    }

    fn set_storage_tab(&self, tab: u64) -> bool {
        super::webview_rustkit::RustKitView::set_storage_tab(self, tab)
    }

    fn set_close_rights(&self, opened_by_page: bool) {
        super::webview_rustkit::RustKitView::set_close_rights(self, opened_by_page);
    }

    fn unload_to_blank(&self) {
        super::webview_rustkit::RustKitView::unload_to_blank(self);
    }

    fn load_asked_by(&self, url: &str, by: rustkit_engine::AskedBy) {
        super::webview_rustkit::RustKitView::load_asked_by(self, url, by)
    }
}

// Implement for Arc<RustKitView>
#[cfg(target_os = "macos")]
impl ContentWebViewOps for Arc<super::webview_rustkit::RustKitView> {
    fn load_url(&self, url: &str, by: crate::NavInitiator) -> Result<(), String> {
        self.wry_load_url_by(url, by)
    }

    fn load_html(&self, html: &str) -> Result<(), String> {
        self.wry_load_html(html)
    }

    fn load_internal_page(&self, html: &str) -> Result<(), String> {
        super::webview_rustkit::RustKitView::load_internal_page(self, html).map_err(|e| format!("Failed to load HTML: {}", e))
    }

    fn evaluate_script(&self, script: &str) -> Result<(), String> {
        self.wry_evaluate_script(script)
    }

    fn set_bounds(&self, rect: Rect) -> Result<(), String> {
        self.wry_set_bounds(rect)
    }

    fn report_console_error(&self, message: &str) {
        super::webview_rustkit::RustKitView::report_console_error(self, message)
    }

    fn take_keyboard(&self) {
        self.grab_keyboard()
    }

    fn set_storage_tab(&self, tab: u64) -> bool {
        super::webview_rustkit::RustKitView::set_storage_tab(self, tab)
    }

    fn set_close_rights(&self, opened_by_page: bool) {
        super::webview_rustkit::RustKitView::set_close_rights(self, opened_by_page);
    }

    fn unload_to_blank(&self) {
        super::webview_rustkit::RustKitView::unload_to_blank(self);
    }

    fn load_asked_by(&self, url: &str, by: rustkit_engine::AskedBy) {
        super::webview_rustkit::RustKitView::load_asked_by(self, url, by)
    }
}

// Implement for Arc<ContentWebView>
#[cfg(target_os = "macos")]
impl ContentWebViewOps for Arc<super::content_webview_enum::ContentWebView> {
    fn load_url(&self, url: &str, by: crate::NavInitiator) -> Result<(), String> {
        (**self).load_url(url, by)
    }

    fn load_html(&self, html: &str) -> Result<(), String> {
        (**self).load_html(html)
    }

    fn load_internal_page(&self, html: &str) -> Result<(), String> {
        (**self).load_internal_page(html)
    }

    fn evaluate_script(&self, script: &str) -> Result<(), String> {
        (**self).evaluate_script(script)
    }

    fn set_bounds(&self, rect: Rect) -> Result<(), String> {
        (**self).set_bounds(rect)
    }

    fn report_console_error(&self, message: &str) {
        (**self).report_console_error(message)
    }

    fn take_keyboard(&self) {
        (**self).take_keyboard()
    }

    fn set_storage_tab(&self, tab: u64) -> bool {
        (**self).set_storage_tab(tab)
    }

    fn set_close_rights(&self, opened_by_page: bool) {
        (**self).set_close_rights(opened_by_page)
    }

    fn unload_to_blank(&self) {
        (**self).unload_to_blank();
    }

    fn load_asked_by(&self, url: &str, by: rustkit_engine::AskedBy) {
        (**self).load_asked_by(url, by)
    }
}
