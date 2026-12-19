//! Content WebView trait for unified interface

use std::sync::Arc;
use wry::Rect;

/// Trait for content webview operations
pub trait ContentWebViewOps {
    fn load_url(&self, url: &str) -> Result<(), String>;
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
    /// `sessionStorage` is that tab's. A view that is not RustKit: nothing.
    fn set_storage_tab(&self, _tab: u64) {}
}

// Implement for WRY WebView
impl ContentWebViewOps for wry::WebView {
    fn load_url(&self, url: &str) -> Result<(), String> {
        wry::WebView::load_url(self, url).map_err(|e| format!("{}", e))
    }

    fn load_html(&self, html: &str) -> Result<(), String> {
        wry::WebView::load_html(self, html).map_err(|e| format!("{}", e))
    }

    fn evaluate_script(&self, script: &str) -> Result<(), String> {
        wry::WebView::evaluate_script(self, script).map_err(|e| format!("{}", e))
    }

    fn set_bounds(&self, rect: Rect) -> Result<(), String> {
        wry::WebView::set_bounds(self, rect).map_err(|e| format!("{}", e))
    }
}

// Implement for Arc<wry::WebView>
impl ContentWebViewOps for Arc<wry::WebView> {
    fn load_url(&self, url: &str) -> Result<(), String> {
        wry::WebView::load_url(self, url).map_err(|e| format!("{}", e))
    }

    fn load_html(&self, html: &str) -> Result<(), String> {
        wry::WebView::load_html(self, html).map_err(|e| format!("{}", e))
    }

    fn evaluate_script(&self, script: &str) -> Result<(), String> {
        wry::WebView::evaluate_script(self, script).map_err(|e| format!("{}", e))
    }

    fn set_bounds(&self, rect: Rect) -> Result<(), String> {
        wry::WebView::set_bounds(self, rect).map_err(|e| format!("{}", e))
    }
}

// Implement for RustKitView
#[cfg(all(target_os = "macos", feature = "rustkit"))]
impl ContentWebViewOps for super::webview_rustkit::RustKitView {
    fn load_url(&self, url: &str) -> Result<(), String> {
        self.wry_load_url(url)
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

    fn set_storage_tab(&self, tab: u64) {
        super::webview_rustkit::RustKitView::set_storage_tab(self, tab)
    }
}

// Implement for Arc<RustKitView>
#[cfg(all(target_os = "macos", feature = "rustkit"))]
impl ContentWebViewOps for Arc<super::webview_rustkit::RustKitView> {
    fn load_url(&self, url: &str) -> Result<(), String> {
        self.wry_load_url(url)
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

    fn set_storage_tab(&self, tab: u64) {
        super::webview_rustkit::RustKitView::set_storage_tab(self, tab)
    }
}

// Implement for Arc<ContentWebView>
#[cfg(target_os = "macos")]
impl ContentWebViewOps for Arc<super::content_webview_enum::ContentWebView> {
    fn load_url(&self, url: &str) -> Result<(), String> {
        (**self).load_url(url)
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

    fn set_storage_tab(&self, tab: u64) {
        (**self).set_storage_tab(tab)
    }
}
