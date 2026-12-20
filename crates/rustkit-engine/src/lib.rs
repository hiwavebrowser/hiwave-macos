//! # RustKit Engine
//!
//! Browser engine orchestration layer that integrates all RustKit components
//! to provide a complete multi-view browser engine.
//!
//! ## Design Goals
//!
//! 1. **Multi-view support**: Manage multiple independent browser views
//! 2. **Unified API**: Single entry point for all browser functionality
//! 3. **Event coordination**: Route events between views and host
//! 4. **Resource sharing**: Share compositor and network resources

use std::collections::HashMap;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use rustkit_bindings::{DomBindings, DomDirty};
// Re-export IpcMessage for external use
pub use rustkit_bindings::IpcMessage;
pub use rustkit_bindings::{DialogAnswer, DialogKind, DialogRequest};
/// The network identity profile (docs/NETWORK_IDENTITY.md).
pub use rustkit_http::identity;
/// The clipboard edit commands use (CH2.E1); a platform one plugs in with
/// [`Engine::set_clipboard`].
pub use rustkit_dom::clipboard::{self, Clipboard, MemoryClipboard, SharedClipboard};
pub use rustkit_dom::forms::EditCommand;
#[cfg(test)]
use rustkit_compositor::Compositor;

/// Test-only: create a `Compositor` while holding this crate's GPU guard.
///
/// `Compositor::new` builds a wgpu instance, requests an adapter and a device.
/// Run from many test threads at once on a machine with a real GPU (seen on
/// Windows/DX12 with an RTX 4090), those calls can stall the whole process:
/// the parallel test binary stops making progress with no slow-test warnings,
/// while `--test-threads=1` always passes. Tests only; `Engine::new` and every
/// test that builds an engine by hand go through this.
///
/// Serialising only the creation (#306) cut the stalls from 5/5 parallel runs
/// to 2/35: the remaining hangs were a device being created while another
/// test's device was still in use or being dropped. So the guard is held for
/// the rest of the test, not just the call: see [`test_gpu::hold_for_this_test`].
#[cfg(test)]
pub(crate) fn test_compositor() -> Result<Compositor, rustkit_compositor::CompositorError> {
    use std::sync::OnceLock;
    // One wgpu instance, adapter and device for the whole test process; each test's compositor shares them
    // and keeps its own surfaces and textures (T41b). Building a device was ~0.15 s of every engine a test
    // creates (and its teardown is what the guard below is mostly for); the guard still serialises whole
    // tests, so what changes is only that no test builds or drops a device of its own.
    // Known limit (R1 nit 3, a follow-up): a device lost partway through a test run stays in this
    // `OnceLock` (it cannot be reset), so later GPU tests in the same process fail with it instead of
    // building a fresh one; before this change each test built its own.
    static SHARED_COMPOSITOR: OnceLock<Compositor> = OnceLock::new();
    test_gpu::hold_for_this_test();
    if let Some(shared) = SHARED_COMPOSITOR.get() {
        // wgpu frees what a dropped engine held (textures, buffers, bind groups) only when its
        // device is maintained. With one device for the whole process, the previous test's are
        // freed here, before this test allocates its own: on a software adapter (WARP, a hosted
        // Windows runner) they are process memory, and ~10 MB a test reached 9 GB and ended the
        // test binary partway through the suite.
        shared.device().poll(wgpu::Maintain::Wait);
        return Ok(shared.share_device());
    }
    let compositor = Compositor::new()?;
    let shared = SHARED_COMPOSITOR.get_or_init(|| compositor.share_device());
    Ok(shared.share_device())
}

/// Test-only GPU guard: at most one unit test at a time owns GPU devices.
///
/// The first device a test thread creates takes the guard; a thread-local
/// token gives it back when that thread exits. libtest runs every test on its
/// own thread, so the guard spans the whole test: device creation, use, AND
/// teardown (locals drop before thread-locals). Tests that never touch the GPU
/// never take it and still run in parallel.
///
/// A second engine on the same thread is free (the thread already holds the
/// guard). A helper thread that builds its own engine takes the guard for
/// itself, so a test must not keep a GPU engine alive on its own thread while
/// waiting for such a helper; that would wait on itself.
///
/// Waiting is bounded per holder: when one test has held the guard for
/// [`test_gpu::MAX_WAIT`] the waiter panics and names it, so a test that
/// hangs while holding the GPU fails the tests queued behind it loudly
/// instead of stalling the binary silently. The limit used to be on the
/// waiter's whole time in the queue: in a full run on a loaded machine the
/// queue of GPU tests is longer than that, and tests failed naming whichever
/// test happened to hold the GPU at the time.
#[cfg(test)]
#[path = "tests/test_gpu.rs"]
pub(crate) mod test_gpu;
use rustkit_core::{LoadEvent, NavigationRequest, NavigationStateMachine};
use rustkit_css::background::{
    parse_background_origin, parse_background_position,
    parse_background_repeat, parse_background_size, split_top_level_whitespace,
};
use rustkit_css::{css_ident, ComputedStyle, CustomProperties, Rule, Stylesheet};
use rustkit_dom::{Document, Node, NodeId, NodeType};
use rustkit_image::ImageManager;
use rustkit_js::JsRuntime;
use rustkit_layout::{
    BoxType, Dimensions, DisplayList, ElementIdentity, LayoutBox, LayoutStyle, Position, Rect,
};
use std::borrow::Cow;
use std::cell::Cell;
mod accessibility;
pub use accessibility::AccessibilityKey;
pub mod inspector;
mod inspector_glue;
mod svg_computed;
mod media;
mod console_log;
pub mod console_file;
mod relayout_cause;
mod selection;
mod focus_pseudo;
mod text_input;
pub use text_input::{TextInputCaret, TextInputState};
#[cfg(test)]
#[path = "tests/selection_tests.rs"]
mod selection_tests;
#[cfg(test)]
#[path = "tests/background_longhand_order_tests.rs"]
mod background_longhand_order_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/box_splice_style_tests.rs"]
mod box_splice_style_tests;
#[cfg(test)]
#[path = "tests/button_background_tests.rs"]
mod button_background_tests;
#[cfg(test)]
#[path = "tests/text_transform_layout_tests.rs"]
mod text_transform_layout_tests;
mod drag_drop;
mod tab_focus;
mod select_popup;
mod select_popup_engine;
#[cfg(test)]
#[path = "tests/select_popup_engine_tests.rs"]
mod select_popup_engine_tests;
#[cfg(test)]
#[path = "tests/select_popup_overlay_tests.rs"]
mod select_popup_overlay_tests;
mod restyle_invalidation;
mod style_paint_check;
mod incremental_layout;
mod forced_reuse;
mod background_patch;
mod root_restyle;
#[cfg(test)]
#[path = "tests/restyle_invalidation_tests.rs"]
mod restyle_invalidation_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/incremental_layout_tests.rs"]
mod incremental_layout_tests;
mod window_scroll;
pub use window_scroll::{WheelFrame, WheelStep, WindowScroll};
mod presenter;
pub use presenter::FrameCommit;
mod painted_region;
pub use painted_region::{painted_boxes, BACKDROP_COVER};
/// The display list's rect, for `painted_boxes` (CH3.A3b).
pub use rustkit_layout::Rect as PaintRect;
#[cfg(test)]
#[path = "tests/painted_region_tests.rs"]
mod painted_region_tests;
#[cfg(test)]
#[path = "tests/transparent_frame_tests.rs"]
mod transparent_frame_tests;
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub use presenter::WindowSurface;
mod page_protocol;
pub use page_protocol::{
    connect, content_turn_wait, LiveClock, DevtoolsAnswer, DevtoolsQuery, DialogReply, LoadState, PageCmd, PageEndpoint,
    PageEvent, PageHandle, PageInput, EVAL_CANCELLED,
};
mod content_thread;
/// Tell script runtimes made on the calling thread how much native stack they may use before a
/// built-in that recurses in Rust throws a `RangeError` (see `rustkit_js`). Call it first thing
/// on a thread whose stack size is known.
pub use rustkit_js::set_thread_native_stack_budget;
/// FLIGHT-RECORDER: the event recorder, for hosts to switch on and drain (`rustkit_flight::drain`).
pub use rustkit_flight;

/// FLIGHT-RECORDER: records `kind` (a view's relayout or live turn ending) when dropped, so every
/// return path ends the span; `b` is the microseconds since `started`. Compiled out, the drop is
/// empty.
struct FlightEndOnDrop(rustkit_flight::Kind, u64, std::time::Instant);

impl Drop for FlightEndOnDrop {
    fn drop(&mut self) {
        if rustkit_flight::on() {
            rustkit_flight::record(self.0, self.1, self.2.elapsed().as_micros() as u64, "");
        }
    }
}

/// Where the app stops a live script that is still running: 30 s (owner,
/// 2026-11-21, up from the 5 s turn allowance that also stopped scripts; a
/// Chrome-style "page unresponsive" prompt is a later row). The app's content
/// views and parity-capture's live loop with `--interrupt-scripts` use it
/// (`EngineConfig::live_script_stop_ms`).
pub const LIVE_SCRIPT_STOP_MS: u64 = 30_000;

/// The timer horizon of a page that runs live (`EngineConfig::timer_horizon_ms`): none. The app's
/// content views and parity-capture's `--live-ms` run take it, so no timer or animation frame runs
/// after `load` before its time on the real clock, as in Chrome (TOPLEVEL-CLOCK-REAL,
/// `docs/diagnostics/2026-12-03/toplevel_clock_real`). With the engine's 5 s default, which captures
/// keep for the board's settle, 2.5 s of a top-level page's timed work after `load` ran in 1 ms of
/// real time and `performance.now()` jumped with it.
pub const LIVE_TIMER_HORIZON_MS: u64 = 0;
pub use content_thread::{
    content_stack_bytes, content_thread_enabled, ContentThread, ContentThreadError, PageAccessibility,
};
mod wgate;
use wgate::ListBuild;
pub use wgate::{InputClass, InputMark, VisitTag};
mod web_storage;
/// #1839 R2: the app closed tab `app_tab`; its `sessionStorage` goes
/// (Chrome: a session area ends with its tab).
pub fn close_storage_tab(app_tab: u64) {
    web_storage::close_app_tab(app_tab);
}
/// The `sessionStorage` areas kept for the app's tab `app_tab` (tests).
#[doc(hidden)]
pub fn storage_tab_session_areas(app_tab: u64) -> usize {
    web_storage::session_areas_of_app_tab(app_tab)
}
mod frame_log;
pub use frame_log::flush_on_exit as flush_frame_log_on_exit;
mod frame_stages;
pub use frame_stages::{
    frame_stage_line, frame_stage_totals, host_call_rows_line, set_frame_stage_timing, FrameStageTotals,
    FRAME_STAGE_FIELDS,
};
mod work_counters;
pub use work_counters::{work_counters, work_counters_final_collection, WorkCounters};
#[cfg(test)]
#[path = "tests/send_bounds_tests.rs"]
mod send_bounds_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/frame_commit_tests.rs"]
mod frame_commit_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/frame_log_tests.rs"]
mod frame_log_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/wgate_engine_tests.rs"]
mod wgate_engine_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/frame_stages_tests.rs"]
mod frame_stages_tests;
mod diagnostics;
pub use diagnostics::{
    DiagnosticTarget, DiagnosticsDump, DiagnosticsOptions, ElementDiagnostics, DIAGNOSTICS_SCHEMA,
    DEFAULT_MAX_ELEMENTS, STYLE_PROPERTIES,
};
#[cfg(all(test, feature = "headless"))]
#[path = "tests/diagnostics_tests.rs"]
mod diagnostics_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/dialogs_tests.rs"]
mod dialogs_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/nav_initiator_metadata_tests.rs"]
mod nav_initiator_metadata_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/nested_body_tests.rs"]
mod nested_body_tests;
mod inspector_page;
pub use inspector_page::{
    diff_root_record, inspector_page_html, inspector_select_script, InspectorInputError, InspectorSelection,
    INSPECTOR_DIFF_SCHEMA, INSPECTOR_PAGE_TEMPLATE,
};
#[cfg(all(test, feature = "headless"))]
#[path = "tests/inspector_page_tests.rs"]
mod inspector_page_tests;
mod devtools;
pub use devtools::{
    devtools_console_entries, devtools_held_text, devtools_network, devtools_node_of, devtools_path, DevtoolsBoxModel,
    DevtoolsConsole, DevtoolsConsoleEntry, DevtoolsCrumb, DevtoolsNetwork, DevtoolsRequest, DevtoolsElement, DevtoolsFrame, DevtoolsNode, DevtoolsRect,
    DEVTOOLS_TREE_DEPTH, DEVTOOLS_TREE_MAX_NODES, RULE_SOURCES_UNAVAILABLE,
};
#[cfg(all(test, feature = "headless"))]
#[path = "tests/devtools_tests.rs"]
mod devtools_tests;
mod devtools_service;
pub use devtools_service::{
    ask_console as devtools_ask_console, ask_network as devtools_ask_network, watch as devtools_watch, DevtoolsCount,
    DevtoolsCounters,
};
#[cfg(test)]
#[path = "tests/consent_click_tests.rs"]
mod consent_click_tests;
use presenter::Presenter;
use relayout_cause::{time_stage, PendingCauses, Stage};
mod shadow_tree;
mod canvas_paint;
#[cfg(test)]
#[path = "tests/canvas_frame_cost_tests.rs"]
mod canvas_frame_cost_tests;
mod container_query;
pub use relayout_cause::{CauseCounts, RelayoutCause, RelayoutStats, StageMs};
pub use inspector::{
    ConsoleLevel, EndReason, Inspector, InspectorConfig, InspectorEvent, InspectorRecord, InspectorSink,
    InspectorSnapshot, InspectorSummary, SourceLocation, UnsupportedApiCount, FailureStage, ResourceType,
};
pub use rustkit_bindings::MutationKind;
mod script_net;
mod module_prefetch;
mod layout_ctx;
mod svg_prepass;
#[cfg(test)]
#[path = "tests/script_net_tests.rs"]
mod script_net_tests;
#[cfg(test)]
#[path = "tests/script_net_t7_tests.rs"]
mod script_net_t7_tests;
#[cfg(test)]
#[path = "tests/script_net_body_size_tests.rs"]
mod script_net_body_size_tests;
#[cfg(test)]
#[path = "tests/frames_stage2_tests.rs"]
mod frames_stage2_tests;
#[cfg(test)]
#[path = "tests/frame_parent_repaint_tests.rs"]
mod frame_parent_repaint_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/frame_release_tests.rs"]
mod frame_release_tests;
#[cfg(test)]
#[path = "tests/frames_sync_blank_tests.rs"]
mod frames_sync_blank_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/frame_round_tests.rs"]
mod frame_round_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/clock_at_present_tests.rs"]
mod clock_at_present_tests;
mod script_cors;
mod script_error_detail;
#[cfg(test)]
#[path = "tests/window_error_event_tests.rs"]
mod window_error_event_tests;
#[cfg(test)]
#[path = "tests/frame_canvas_tests.rs"]
mod frame_canvas_tests;
#[cfg(test)]
#[path = "tests/frame_stage_timer_tests.rs"]
mod frame_stage_timer_tests;
#[cfg(test)]
#[path = "tests/frame_sandbox_tests.rs"]
mod frame_sandbox_tests;
#[cfg(test)]
#[path = "tests/inspector_tests.rs"]
mod inspector_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/inspector_engine_tests.rs"]
mod inspector_engine_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/console_file_tests.rs"]
mod console_file_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/inspector_network_tests.rs"]
mod inspector_network_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/script_crossorigin_mode_tests.rs"]
mod script_crossorigin_mode_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/script_lifecycle_tests.rs"]
mod script_lifecycle_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/relayout_cause_engine_tests.rs"]
mod relayout_cause_engine_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/data_attr_write_tests.rs"]
mod data_attr_write_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/decode_pool_tests.rs"]
mod decode_pool_tests;
mod nav_cancel;
pub use nav_cancel::NavCanceller;
use nav_cancel::{load_phase, LoadInProgress, NavWatch};
#[cfg(all(test, feature = "headless"))]
#[path = "tests/load_cancel_tests.rs"]
mod load_cancel_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/load_turns_tests.rs"]
mod load_turns_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/live_pacing_tests.rs"]
mod live_pacing_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/frame_rate_tests.rs"]
mod frame_rate_tests;
#[cfg(test)]
#[path = "tests/live_clock_tests.rs"]
mod live_clock_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/script_stream_tests.rs"]
mod script_stream_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/error_page_script_tests.rs"]
mod error_page_script_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/resource_url_log_tests.rs"]
mod resource_url_log_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/font_face_src_tests.rs"]
mod font_face_src_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/form_submit_entries_engine_tests.rs"]
mod form_submit_entries_engine_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/form_data_form_engine_tests.rs"]
mod form_data_form_engine_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/module_rejection_engine_tests.rs"]
mod module_rejection_engine_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/redirect_base_tests.rs"]
mod redirect_base_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/script_loading_tests.rs"]
mod script_loading_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/script_net_engine_tests.rs"]
mod script_net_engine_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/worker_url_e2e_tests.rs"]
mod worker_url_e2e_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/script_module_tests.rs"]
mod script_module_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/css_display_tests.rs"]
mod css_display_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/computed_display_tests.rs"]
mod computed_display_tests;
#[cfg(test)]
#[path = "tests/empty_block_box_tests.rs"]
mod empty_block_box_tests;
#[cfg(test)]
#[path = "tests/clamp_height_tests.rs"]
mod clamp_height_tests;
#[cfg(test)]
#[path = "tests/inline_size_ignored_tests.rs"]
mod inline_size_ignored_tests;
#[cfg(test)]
#[path = "tests/aspect_ratio_width_tests.rs"]
mod aspect_ratio_width_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/attr_write_style_tests.rs"]
mod attr_write_style_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/pseudo_custom_props_var_tests.rs"]
mod pseudo_custom_props_var_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/keyframes_opacity_tests.rs"]
mod keyframes_opacity_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/flight_recorder_tests.rs"]
mod flight_recorder_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/float_margin_tests.rs"]
mod float_margin_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/ua_em_margin_tests.rs"]
mod ua_em_margin_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/ua_heading_font_size_tests.rs"]
mod ua_heading_font_size_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/ua_control_margin_tests.rs"]
mod ua_control_margin_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/var_uses_part_tests.rs"]
mod var_uses_part_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/wrapped_span_strut_tests.rs"]
mod wrapped_span_strut_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/ch_font_size_tests.rs"]
mod ch_font_size_tests;
#[cfg(test)]
#[path = "tests/font_cascade_tests.rs"]
mod font_cascade_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/svg_child_computed_style_tests.rs"]
mod svg_child_computed_style_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/svg_shape_visual_rect_tests.rs"]
mod svg_shape_visual_rect_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/svg_use_box_tests.rs"]
mod svg_use_box_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/sync_xhr_tests.rs"]
mod sync_xhr_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/inline_mid_line_tests.rs"]
mod inline_mid_line_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/logical_size_tests.rs"]
mod logical_size_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/window_event_path_tests.rs"]
mod window_event_path_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/window_open_tests.rs"]
mod window_open_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/window_frame_element_tests.rs"]
mod window_frame_element_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/window_stop_tests.rs"]
mod window_stop_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/flex_remeasure_tests.rs"]
mod flex_remeasure_tests;
#[cfg(all(test, feature = "headless", target_os = "macos"))]
#[path = "tests/emoji_presentation_fallback_tests.rs"]
mod emoji_presentation_fallback_tests;
#[cfg(all(test, feature = "headless", target_os = "macos"))]
#[path = "tests/inline_block_scroll_baseline_tests.rs"]
mod inline_block_scroll_baseline_tests;
#[cfg(all(test, feature = "headless", target_os = "macos"))]
#[path = "tests/inline_content_area_tests.rs"]
mod inline_content_area_tests;
#[cfg(all(test, feature = "headless", target_os = "macos"))]
#[path = "tests/inline_flex_baseline_tests.rs"]
mod inline_flex_baseline_tests;
#[cfg(all(test, feature = "headless", target_os = "macos"))]
#[path = "tests/float_in_items_tests.rs"]
mod float_in_items_tests;
#[cfg(all(test, feature = "headless", target_os = "macos"))]
#[path = "tests/cleared_float_width_tests.rs"]
mod cleared_float_width_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/dom1_attr_order_hit_tests.rs"]
mod dom1_attr_order_hit_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/str8_web_api_tests.rs"]
mod str8_web_api_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/spd1_key_click_tests.rs"]
mod spd1_key_click_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/lay2_fixed_containing_block_tests.rs"]
mod lay2_fixed_containing_block_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/html1_noscript_tests.rs"]
mod html1_noscript_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/html1_noscript_serialize_tests.rs"]
mod html1_noscript_serialize_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/html2_noscript_owner_document_tests.rs"]
mod html2_noscript_owner_document_tests;
#[cfg(all(test, feature = "headless", target_os = "macos"))]
#[path = "tests/spd3_range_rects_tests.rs"]
mod spd3_range_rects_tests;
// Menlo: the expected rects are Chrome's on macOS.
#[cfg(all(test, feature = "headless", target_os = "macos"))]
#[path = "tests/wrapped_inline_align_tests.rs"]
mod wrapped_inline_align_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/ro_hidden_target_tests.rs"]
mod ro_hidden_target_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/root_class_paint_tests.rs"]
mod root_class_paint_tests;
// Menlo: the expected boxes are Chrome's on macOS.
#[cfg(all(test, feature = "headless", target_os = "macos"))]
#[path = "tests/root_rem_tests.rs"]
mod root_rem_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/root_rem_cross_view_tests.rs"]
mod root_rem_cross_view_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/rule_index_part_tests.rs"]
mod rule_index_part_tests;
#[cfg(all(test, feature = "headless", target_os = "macos"))]
#[path = "tests/svg2_svg_geometry_events_tests.rs"]
mod svg2_svg_geometry_events_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/r1_stack_pins_tests.rs"]
mod r1_stack_pins_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/whl1_trusted_wheel_tests.rs"]
mod whl1_trusted_wheel_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/whl2_discrete_wheel_tests.rs"]
mod whl2_discrete_wheel_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/whl3_wheel_sequence_tests.rs"]
mod whl3_wheel_sequence_tests;
#[cfg(all(test, feature = "headless", target_os = "macos"))]
#[path = "tests/grid_item_final_width_tests.rs"]
mod grid_item_final_width_tests;
#[cfg(all(test, feature = "headless", target_os = "macos"))]
#[path = "tests/icon_box_shrink_tests.rs"]
mod icon_box_shrink_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/idle_turns_tests.rs"]
mod idle_turns_tests;
#[cfg(all(test, feature = "headless", target_os = "macos"))]
#[path = "tests/stretched_row_height_tests.rs"]
mod stretched_row_height_tests;
#[cfg(all(test, feature = "headless", target_os = "macos"))]
#[path = "tests/select_height_tests.rs"]
mod select_height_tests;
#[cfg(all(test, feature = "headless", target_os = "macos"))]
#[path = "tests/input_height_tests.rs"]
mod input_height_tests;
#[cfg(all(test, feature = "headless", target_os = "macos"))]
#[path = "tests/input_width_tests.rs"]
mod input_width_tests;
#[cfg(test)]
#[path = "tests/intrinsic_relative_width_tests.rs"]
mod intrinsic_relative_width_tests;
#[cfg(all(test, feature = "headless", target_os = "macos"))]
#[path = "tests/set5_input_content_width_tests.rs"]
mod set5_input_content_width_tests;
#[cfg(all(test, feature = "headless", target_os = "macos"))]
#[path = "tests/inline_line_pitch_tests.rs"]
mod inline_line_pitch_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/opacity_value_tests.rs"]
mod opacity_value_tests;
#[cfg(test)]
#[path = "tests/aspect_ratio_apply_tests.rs"]
mod aspect_ratio_apply_tests;
#[cfg(test)]
#[path = "tests/color_shorthand_keep_tests.rs"]
mod color_shorthand_keep_tests;
#[cfg(test)]
#[path = "tests/depth_perspective_refuse_tests.rs"]
mod depth_perspective_refuse_tests;
#[cfg(test)]
#[path = "tests/detached_query_tests.rs"]
mod detached_query_tests;
#[cfg(test)]
#[path = "tests/outline_apply_tests.rs"]
mod outline_apply_tests;
#[cfg(test)]
#[path = "tests/computed_read_unit_tests.rs"]
mod computed_read_unit_tests;
#[cfg(test)]
#[path = "tests/fetch_referrer_policy_tests.rs"]
mod fetch_referrer_policy_tests;
#[cfg(test)]
#[path = "tests/redirect_url_tests.rs"]
mod redirect_url_tests;
#[cfg(test)]
#[path = "tests/request_dest_headers_tests.rs"]
mod request_dest_headers_tests;
#[cfg(test)]
#[path = "tests/late_sheet_slot_tests.rs"]
mod late_sheet_slot_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/adopted_sheets_tests.rs"]
mod adopted_sheets_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/named_collections_engine_tests.rs"]
mod named_collections_engine_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/element_internals_engine_tests.rs"]
mod element_internals_engine_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/xpath_engine_tests.rs"]
mod xpath_engine_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/unhandled_rejection_engine_tests.rs"]
mod unhandled_rejection_engine_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/unicode_range_web_font_tests.rs"]
mod unicode_range_web_font_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/video_poster_box_tests.rs"]
mod video_poster_box_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/style_media_disabled_tests.rs"]
mod style_media_disabled_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/sheet_reuse_tests.rs"]
mod sheet_reuse_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/script_fresh_layout_tests.rs"]
mod script_fresh_layout_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/load_geometry_read_tests.rs"]
mod load_geometry_read_tests;
#[cfg(test)]
#[path = "tests/load_virtual_frame_tests.rs"]
mod load_virtual_frame_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/forced_layout_cause_tests.rs"]
mod forced_layout_cause_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/forced_layout_reuse_tests.rs"]
mod forced_layout_reuse_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/flex_item_child_max_height_tests.rs"]
mod flex_item_child_max_height_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/forced_subtree_build_tests.rs"]
mod forced_subtree_build_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/flex_item_paint_order_tests.rs"]
mod flex_item_paint_order_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/fixed_zindex_paint_order_tests.rs"]
mod fixed_zindex_paint_order_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/lifted_clip_tests.rs"]
mod lifted_clip_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/hit_test_cost_tests.rs"]
mod hit_test_cost_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/query_scope_tests.rs"]
mod query_scope_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/range_hit_tests.rs"]
mod range_hit_tests;
#[cfg(test)]
#[path = "tests/content_string_tests.rs"]
mod content_string_tests;
#[cfg(test)]
#[path = "tests/html_element_ancestor_tests.rs"]
mod html_element_ancestor_tests;
#[cfg(test)]
#[path = "tests/is_complex_argument_tests.rs"]
mod is_complex_argument_tests;
/// The CSS generic family keywords: written bare they name the generic, quoted a family.
const GENERIC_FONT_FAMILIES: &[&str] = &[
    "serif", "sans-serif", "cursive", "fantasy", "monospace", "system-ui", "ui-serif",
    "ui-sans-serif", "ui-monospace", "ui-rounded", "math", "emoji", "fangsong",
];

/// The items of a `font-family` list, split at commas outside quotes, each trimmed.
fn font_family_items(list: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for c in list.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => {
                quote = None;
                current.push(c);
            }
            (None, '"' | '\'') => {
                quote = Some(c);
                current.push(c);
            }
            (None, ',') => items.push(std::mem::take(&mut current).trim().to_string()),
            _ => current.push(c),
        }
    }
    items.push(current.trim().to_string());
    items.retain(|i| !i.is_empty());
    items
}

/// A `font-family` value as stored on the computed style: the families joined with ", ".
/// A quoted name loses its quotes unless it is a generic keyword (then it is a family name, and
/// the quotes say so); an unquoted run of identifiers is one name, its whitespace collapsed.
fn parse_font_family_list(value: &str) -> String {
    font_family_items(value)
        .into_iter()
        .map(|item| {
            let quoted = item.len() >= 2
                && ((item.starts_with('"') && item.ends_with('"')) || (item.starts_with('\'') && item.ends_with('\'')));
            if quoted {
                let inner = &item[1..item.len() - 1];
                if GENERIC_FONT_FAMILIES.iter().any(|g| inner.eq_ignore_ascii_case(g)) {
                    format!("\"{inner}\"")
                } else {
                    inner.to_string()
                }
            } else {
                item.split_whitespace().collect::<Vec<_>>().join(" ")
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Whether `name` is a single CSS identifier (no escapes considered).
fn is_css_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    let start_ok = |c: char| c.is_ascii_alphabetic() || c == '_' || !c.is_ascii();
    match chars.next() {
        Some('-') => match chars.next() {
            Some(c) if start_ok(c) || c == '-' => {}
            _ => return false,
        },
        Some(c) if start_ok(c) => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || !c.is_ascii())
}

/// `getComputedStyle(...).fontFamily` as Chrome serializes it, per family: a quoted generic keeps
/// its quotes, a bare generic stays bare, any other name is bare when it is one CSS identifier and
/// a double-quoted string otherwise (Chrome for Testing 148.0.7778.216,
/// docs/diagnostics/2026-11-21/font_family_serialization_cft148.json).
fn serialize_font_family_list(stored: &str) -> String {
    font_family_items(stored)
        .into_iter()
        .map(|item| {
            if item.starts_with('"') {
                item
            } else if GENERIC_FONT_FAMILIES.iter().any(|g| item.eq_ignore_ascii_case(g)) || is_css_identifier(&item) {
                item
            } else {
                format!("\"{}\"", item.replace('\\', "\\\\").replace('"', "\\\""))
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
#[path = "tests/ancestor_attribute_query_tests.rs"]
mod ancestor_attribute_query_tests;
#[cfg(test)]
#[path = "tests/annex_b_tests.rs"]
mod annex_b_tests;
#[cfg(test)]
#[path = "tests/font_family_serialization_tests.rs"]
mod font_family_serialization_tests;
#[cfg(test)]
#[path = "tests/match_media_tests.rs"]
mod match_media_tests;
#[cfg(all(test, feature = "headless", target_os = "macos"))]
#[path = "tests/max_content_line_break_tests.rs"]
mod max_content_line_break_tests;
#[cfg(test)]
#[path = "tests/computed_content_tests.rs"]
mod computed_content_tests;
mod computed_read;
pub(crate) mod image_source;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/image_source_engine_tests.rs"]
mod image_source_engine_tests;
#[cfg(test)]
#[path = "tests/computed_read_tests.rs"]
mod computed_read_tests;
#[cfg(test)]
#[path = "tests/style_attr_declaration_tests.rs"]
mod style_attr_declaration_tests;
#[cfg(test)]
#[path = "tests/style_string_brace_tests.rs"]
mod style_string_brace_tests;
#[cfg(test)]
#[path = "tests/canvas_context_tests.rs"]
mod canvas_context_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/canvas_path2d_tests.rs"]
mod canvas_path2d_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/canvas_path2d_cost_tests.rs"]
mod canvas_path2d_cost_tests;
#[cfg(test)]
#[path = "tests/canvas_pixels_tests.rs"]
mod canvas_pixels_tests;
#[cfg(all(test, target_os = "macos", feature = "headless"))]
#[path = "tests/capture_exact_glyphs_tests.rs"]
mod capture_exact_glyphs_tests;
#[cfg(test)]
#[path = "tests/canvas_gpu_screen_tests.rs"]
mod canvas_gpu_screen_tests;
#[cfg(test)]
#[path = "tests/flex_percent_cross_tests.rs"]
mod flex_percent_cross_tests;
#[cfg(test)]
#[path = "tests/flex_cross_size_tests.rs"]
mod flex_cross_size_tests;
#[cfg(test)]
#[path = "tests/flex_fit_content_tests.rs"]
mod flex_fit_content_tests;
#[cfg(test)]
#[path = "tests/empty_declaration_tests.rs"]
mod empty_declaration_tests;
#[cfg(test)]
#[path = "tests/inner_text_style_tests.rs"]
mod inner_text_style_tests;
#[cfg(test)]
#[path = "tests/control_percent_height_tests.rs"]
mod control_percent_height_tests;
#[cfg(test)]
#[path = "tests/flex_hidden_gap_tests.rs"]
mod flex_hidden_gap_tests;
#[cfg(test)]
#[path = "tests/flex_column_definite_height_tests.rs"]
mod flex_column_definite_height_tests;
#[cfg(test)]
#[path = "tests/percent_height_chain_tests.rs"]
mod percent_height_chain_tests;
#[cfg(test)]
#[path = "tests/computed_pseudo_tests.rs"]
mod computed_pseudo_tests;
#[cfg(test)]
#[path = "tests/css_display_apply_tests.rs"]
mod css_display_apply_tests;
#[cfg(test)]
#[path = "tests/display_inherit_apply_tests.rs"]
mod display_inherit_apply_tests;
#[cfg(test)]
#[path = "tests/border_medium_apply_tests.rs"]
mod border_medium_apply_tests;
#[cfg(test)]
#[path = "tests/appearance_apply_tests.rs"]
mod appearance_apply_tests;
#[cfg(test)]
#[path = "tests/pointer_reads_has_tests.rs"]
mod pointer_reads_has_tests;
#[cfg(test)]
#[path = "tests/pointer_reads_lat20_tests.rs"]
mod pointer_reads_lat20_tests;
#[cfg(test)]
#[path = "tests/border_shorthand_no_style_apply_tests.rs"]
mod border_shorthand_no_style_apply_tests;
#[cfg(test)]
#[path = "tests/transform_parse_pure_tests.rs"]
mod transform_parse_pure_tests;
#[cfg(test)]
#[path = "tests/individual_translate_parse_tests.rs"]
mod individual_translate_parse_tests;
#[cfg(test)]
#[path = "tests/author_svg_stroke_tests.rs"]
mod author_svg_stroke_tests;
#[cfg(test)]
#[path = "tests/pseudo_display_none_tests.rs"]
mod pseudo_display_none_tests;
#[cfg(test)]
#[path = "tests/positioned_paint_order_tests.rs"]
mod positioned_paint_order_tests;
#[cfg(test)]
#[path = "tests/abspos_percent_height_image_tests.rs"]
mod abspos_percent_height_image_tests;
#[cfg(test)]
#[path = "tests/accessibility_tests.rs"]
mod accessibility_tests;
#[cfg(test)]
#[path = "tests/flex_abspos_static_position_tests.rs"]
mod flex_abspos_static_position_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/mm_count_change_tests.rs"]
mod mm_count_change_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/observer_tick_skip_tests.rs"]
mod observer_tick_skip_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/offscreen_animation_frame_tests.rs"]
mod offscreen_animation_frame_tests;
#[cfg(test)]
#[path = "tests/offset_parent_tests.rs"]
mod offset_parent_tests;
#[cfg(test)]
#[path = "tests/details_tests.rs"]
mod details_tests;
#[cfg(test)]
#[path = "tests/aspect_ratio_tests.rs"]
mod aspect_ratio_tests;
#[cfg(test)]
#[path = "tests/relative_offset_tests.rs"]
mod relative_offset_tests;
#[cfg(test)]
#[path = "tests/checked_sibling_tests.rs"]
mod checked_sibling_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/svg_attr_var_tests.rs"]
mod svg_attr_var_tests;
#[cfg(test)]
#[path = "tests/svg_background_clip_tests.rs"]
mod svg_background_clip_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/script_scroll_tests.rs"]
mod script_scroll_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/resize_coalesce_tests.rs"]
mod resize_coalesce_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/flex_percent_basis_tests.rs"]
mod flex_percent_basis_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/flex_pplx_centering_tests.rs"]
mod flex_pplx_centering_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/flex_aspect_ratio_tests.rs"]
mod flex_aspect_ratio_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/render_on_change_tests.rs"]
mod render_on_change_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/image_budget_tests.rs"]
mod image_budget_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/image_load_event_tests.rs"]
mod image_load_event_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/scroll_paints_first_tests.rs"]
mod scroll_paints_first_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/scroll_repaint_probe_tests.rs"]
mod scroll_repaint_probe_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/scroll_after_yielded_load_tests.rs"]
mod scroll_after_yielded_load_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/feed_reveal_trigger_tests.rs"]
mod feed_reveal_trigger_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/web_animations_tests.rs"]
mod web_animations_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/web_storage_tests.rs"]
mod web_storage_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/css_transitions_tests.rs"]
mod css_transitions_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/css_transitions_colors_tests.rs"]
mod css_transitions_colors_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/css_transitions_individual_transforms_tests.rs"]
mod css_transitions_individual_transforms_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/css_transitions_sizes_tests.rs"]
mod css_transitions_sizes_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/css_transitions_visibility_tests.rs"]
mod css_transitions_visibility_tests;
#[cfg(test)]
#[path = "tests/css_var_depth_tests.rs"]
mod css_var_depth_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/custom_property_resolution_tests.rs"]
mod custom_property_resolution_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/css_transitions_property_tests.rs"]
mod css_transitions_property_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/registered_transition_fastpath_tests.rs"]
mod registered_transition_fastpath_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/css_transitions_lists_tests.rs"]
mod css_transitions_lists_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/css_transitions_grid_tests.rs"]
mod css_transitions_grid_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/svg_computed_paint_tests.rs"]
mod svg_computed_paint_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/svg_custom_props_memo_tests.rs"]
mod svg_custom_props_memo_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/svg_gradient_fill_tests.rs"]
mod svg_gradient_fill_tests;
#[cfg(test)]
#[path = "tests/block_in_inline_tests.rs"]
mod block_in_inline_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/block_replaced_margin_tests.rs"]
mod block_replaced_margin_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/css_transitions_svg_paint_tests.rs"]
mod css_transitions_svg_paint_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/media_box_tests.rs"]
mod media_box_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/media_controls_tests.rs"]
mod media_controls_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/media_load_tests.rs"]
mod media_load_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/media_fetch_tests.rs"]
mod media_fetch_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/media_host_tests.rs"]
mod media_host_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/media_mse_attach_tests.rs"]
mod media_mse_attach_tests;
// AAC through AVFoundation (`Media::mse_audio`, `rustkit_media::audio_sync`): macOS only.
#[cfg(all(test, feature = "headless", target_os = "macos"))]
#[path = "tests/media_mse_audio_tests.rs"]
mod media_mse_audio_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/media_mse_decode_error_tests.rs"]
mod media_mse_decode_error_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/media_mse_frame_tests.rs"]
mod media_mse_frame_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/media_mse_play_tests.rs"]
mod media_mse_play_tests;
// macOS only: it reads the AVFoundation audio output (`mse_audio`, macOS-only).
#[cfg(all(test, feature = "headless", target_os = "macos"))]
#[path = "tests/media_mse_switch_tests.rs"]
mod media_mse_switch_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/media_play_tests.rs"]
mod media_play_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/replaced_float_avoid_tests.rs"]
mod replaced_float_avoid_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/form_control_float_avoid_tests.rs"]
mod form_control_float_avoid_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/anim_read_jump_tests.rs"]
mod anim_read_jump_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/css_transitions_cost_tests.rs"]
mod css_transitions_cost_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/border_radius_computed_tests.rs"]
mod border_radius_computed_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/css_animations_tests.rs"]
mod css_animations_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/css_timeline_tests.rs"]
mod css_timeline_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/paint_only_animation_tests.rs"]
mod paint_only_animation_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/layout_per_frame_tests.rs"]
mod layout_per_frame_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/script_restyle_tests.rs"]
mod script_restyle_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/lat19_animation_rect_read_tests.rs"]
mod lat19_animation_rect_read_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/lat22_forced_read_build_tests.rs"]
mod lat22_forced_read_build_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/lazy_computed_style_tests.rs"]
mod lazy_computed_style_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/hidden_box_model_tests.rs"]
mod hidden_box_model_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/hidden_tiles_build_tests.rs"]
mod hidden_tiles_build_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/retained_style_tests.rs"]
mod retained_style_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/paint_only_web_font_tests.rs"]
mod paint_only_web_font_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/paint_style_read_tests.rs"]
mod paint_style_read_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/animation_layer_reset_tests.rs"]
mod animation_layer_reset_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/pseudo_animation_tests.rs"]
mod pseudo_animation_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/chrome_bridge_tests.rs"]
mod chrome_bridge_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/waapi_layer_tests.rs"]
mod waapi_layer_tests;
#[cfg(test)]
#[path = "tests/wasm_engine_tests.rs"]
mod wasm_engine_tests;
#[cfg(test)]
#[path = "tests/clock_live_timer_tests.rs"]
mod clock_live_timer_tests;
#[cfg(test)]
#[path = "tests/clock_flag_tests.rs"]
mod clock_flag_tests;
mod animations;
mod registered_props;
mod custom_properties;
mod css_values;
use css_values::*;
mod var_resolve;
mod computed_snapshot;
use computed_snapshot::*;
mod export_json;
use export_json::*;
mod selector_match;
pub(crate) use selector_match::SelectorMatcher;
mod selector_index;
use selector_index::*;
mod rule_index;
mod style_cascade;
mod style_apply;
mod style_share;
use style_share::*;
mod restyle_plan;
use restyle_plan::*;
mod style_memo;
pub use restyle_plan::splice_differences;
mod layout_build;
use layout_build::*;
mod box_build;
mod svg_layout;
use svg_layout::*;
use style_memo::*;
use rule_index::*;
use var_resolve::*;
#[cfg(test)]
#[path = "tests/ancestor_attribute_tests.rs"]
mod ancestor_attribute_tests;
#[cfg(test)]
#[path = "tests/attribute_flag_tests.rs"]
mod attribute_flag_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/attr_value_escape_tests.rs"]
mod attr_value_escape_tests;
#[cfg(test)]
#[path = "tests/css_has_tests.rs"]
mod css_has_tests;
#[cfg(test)]
#[path = "tests/container_query_tests.rs"]
mod container_query_tests;
#[cfg(test)]
#[path = "tests/subgrid_tests.rs"]
mod subgrid_tests;
#[cfg(test)]
#[path = "tests/cq_units_tests.rs"]
mod cq_units_tests;
#[cfg(test)]
#[path = "tests/is_complex_selector_tests.rs"]
mod is_complex_selector_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/nav_forms2_tests.rs"]
mod nav_forms2_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/nav_state_reset_tests.rs"]
mod nav_state_reset_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/live_turn_budget_tests.rs"]
mod live_turn_budget_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/clipboard_edit_tests.rs"]
mod clipboard_edit_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/app_bridge_tests.rs"]
mod app_bridge_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/deep_relayout_cost_tests.rs"]
mod deep_relayout_cost_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/text_input_tests.rs"]
mod text_input_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/text_control_select_tests.rs"]
mod text_control_select_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/leaving_input_tests.rs"]
mod leaving_input_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/letter_spacing_break_tests.rs"]
mod letter_spacing_break_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/letter_spacing_edges_tests.rs"]
mod letter_spacing_edges_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/live_timer_slice_tests.rs"]
mod live_timer_slice_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/clock_chain_live_tests.rs"]
mod clock_chain_live_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/inserted_script_live_tests.rs"]
mod inserted_script_live_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/vm_interrupt_tests.rs"]
mod vm_interrupt_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/layout_memo_exact_tests.rs"]
mod layout_memo_exact_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/layout_once_tests.rs"]
mod layout_once_tests;
#[cfg(test)]
#[path = "tests/loop_limit_tests.rs"]
mod loop_limit_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/sort_comparator_tests.rs"]
mod sort_comparator_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/navigation_release_tests.rs"]
mod navigation_release_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/script_budget_tests.rs"]
mod script_budget_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/button_fit_content_tests.rs"]
mod button_fit_content_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/button_line_height_tests.rs"]
mod button_line_height_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/button_width_tests.rs"]
mod button_width_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/microtask_cap_tests.rs"]
mod microtask_cap_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/mm_style_write_tests.rs"]
mod mm_style_write_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/record_elapsed_tests.rs"]
mod record_elapsed_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/script_nav_image_wait_tests.rs"]
mod script_nav_image_wait_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/post_form_referrer_tests.rs"]
mod post_form_referrer_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/post_navigation_tests.rs"]
mod post_navigation_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/post_onload_requests_tests.rs"]
mod post_onload_requests_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/pre_wrap_newline_before_inline_tests.rs"]
mod pre_wrap_newline_before_inline_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/pre_wrap_newline_inline_end_tests.rs"]
mod pre_wrap_newline_inline_end_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/form_action_url_tests.rs"]
mod form_action_url_tests;
#[cfg(test)]
#[path = "tests/form_empty_submit_tests.rs"]
mod form_empty_submit_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/glyph_atlas_overflow_tests.rs"]
mod glyph_atlas_overflow_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/outline_tests.rs"]
mod outline_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/monospace_size_tests.rs"]
mod monospace_size_tests;
#[cfg(all(test, feature = "headless", target_os = "macos"))]
#[path = "tests/glyph_phase_tests.rs"]
mod glyph_phase_tests;
#[cfg(all(test, feature = "headless", target_os = "macos"))]
#[path = "tests/text_coverage_tests.rs"]
mod text_coverage_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/vector_clip_tests.rs"]
mod vector_clip_tests;
#[cfg(all(test, feature = "headless", target_os = "macos"))]
#[path = "tests/vertical_align_text_top_tests.rs"]
mod vertical_align_text_top_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/form_control_decoration_tests.rs"]
mod form_control_decoration_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/color_space_syntax_tests.rs"]
mod color_space_syntax_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/polygon_transform_tests.rs"]
mod polygon_transform_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/fixed_under_scroll_tests.rs"]
mod fixed_under_scroll_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/render_no_clone_tests.rs"]
mod render_no_clone_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/layer_frame_time_tests.rs"]
mod layer_frame_time_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/hover_miss_label_tests.rs"]
mod hover_miss_label_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/hover_restyle_tests.rs"]
mod hover_restyle_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/svg_paint_state_tests.rs"]
mod svg_paint_state_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/focus_pseudo_tests.rs"]
mod focus_pseudo_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/form_setter_calls_tests.rs"]
mod form_setter_calls_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/document_title_tests.rs"]
mod document_title_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/template_in_head_tests.rs"]
mod template_in_head_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/timer_beacon_wait_tests.rs"]
mod timer_beacon_wait_tests;
#[cfg(test)]
#[path = "tests/track_size_nesting_tests.rs"]
mod track_size_nesting_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/dispatch_event_argument_tests.rs"]
mod dispatch_event_argument_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/submit_toggle_trusted_tests.rs"]
mod submit_toggle_trusted_tests;

#[cfg(test)]
thread_local! {
    /// How many times this thread's engines read a document for its title
    /// after a script turn (`Engine::follow_script_title`).
    static TITLE_READS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// [`TITLE_READS`], for the test that a page pays nothing for the title
/// unless a write touched one.
#[cfg(test)]
pub(crate) fn title_reads() -> u64 {
    TITLE_READS.with(|reads| reads.get())
}
#[cfg(all(test, feature = "headless"))]
#[path = "tests/hover_after_layout_tests.rs"]
mod hover_after_layout_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/inline_svg_prepass_tests.rs"]
mod inline_svg_prepass_tests;
#[cfg(test)]
thread_local! {
    /// Inline svg markups serialized on this thread (LAT4b's tests).
    pub(crate) static INLINE_SVG_MARKUP_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Svg elements whose author paint style was computed afresh (SVG-PREPASS-CACHE's tests).
    pub(crate) static SVG_PAINT_COMPUTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Nodes whose custom properties an svg `var()` read folded afresh (SVG-CUSTOM-PROPS-MEMO's tests).
    pub(crate) static SVG_CUSTOM_FOLDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Svg paint rule selector lists split into members, or members' specificities
    /// computed, on this thread (SVG-PAINT-SELECTOR-CACHE's tests).
    pub(crate) static SVG_PAINT_SELECTOR_PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
#[cfg(all(test, feature = "headless"))]
#[path = "tests/drag_drop_tests.rs"]
mod drag_drop_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/mouse_surface_tests.rs"]
mod mouse_surface_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/grid_flexible_row_tests.rs"]
mod grid_flexible_row_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/place_shorthand_tests.rs"]
mod place_shorthand_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/grid_block_axis_align_tests.rs"]
mod grid_block_axis_align_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/grid_item_abspos_tests.rs"]
mod grid_item_abspos_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/positioned_form_control_tests.rs"]
mod positioned_form_control_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/form_control_author_size_tests.rs"]
mod form_control_author_size_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/form_control_min_max_tests.rs"]
mod form_control_min_max_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/flex_justify_overflow_tests.rs"]
mod flex_justify_overflow_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/grid_item_lone_text_tests.rs"]
mod grid_item_lone_text_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/grid_item_min_max_tests.rs"]
mod grid_item_min_max_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/grid_justify_content_auto_tests.rs"]
mod grid_justify_content_auto_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/grid_sparse_step1_tests.rs"]
mod grid_sparse_step1_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/unitless_zero_tests.rs"]
mod unitless_zero_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/border_medium_tests.rs"]
mod border_medium_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/border_shorthand_no_style_tests.rs"]
mod border_shorthand_no_style_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/float_percent_height_tests.rs"]
mod float_percent_height_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/abspos_static_block_cb_tests.rs"]
mod abspos_static_block_cb_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/abspos_static_margin_tests.rs"]
mod abspos_static_margin_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/abspos_static_rest_tests.rs"]
mod abspos_static_rest_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/abspos_inline_line_tests.rs"]
mod abspos_inline_line_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/flex_basis_calc_tests.rs"]
mod flex_basis_calc_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/gradient_two_position_stop_tests.rs"]
mod gradient_two_position_stop_tests;
#[cfg(test)]
#[path = "tests/grid_in_flex_tests.rs"]
mod grid_in_flex_tests;
#[cfg(test)]
#[path = "tests/grid_item_aspect_ratio_tests.rs"]
mod grid_item_aspect_ratio_tests;
#[cfg(test)]
#[path = "tests/clear_beside_float_tests.rs"]
mod clear_beside_float_tests;
#[cfg(test)]
#[path = "tests/grid_inline_item_percent_tests.rs"]
mod grid_inline_item_percent_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/has_checked_property_tests.rs"]
mod has_checked_property_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/rotated_clip_tests.rs"]
mod rotated_clip_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/grid_auto_repeat_percent_tests.rs"]
mod grid_auto_repeat_percent_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/grid_item_flex_percent_tests.rs"]
mod grid_item_flex_percent_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/grid_item_viewport_height_tests.rs"]
mod grid_item_viewport_height_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/grid_item_percent_block_tests.rs"]
mod grid_item_percent_block_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/grid_item_percent_padding_tests.rs"]
mod grid_item_percent_padding_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/grid_percent_height_cyclic_tests.rs"]
mod grid_percent_height_cyclic_tests;
#[cfg(test)]
#[path = "tests/grid_percent_height_indefinite_tests.rs"]
mod grid_percent_height_indefinite_tests;
#[cfg(test)]
#[path = "tests/grid_percent_width_contribution_tests.rs"]
mod grid_percent_width_contribution_tests;
#[cfg(test)]
#[path = "tests/grid_span_calc_tests.rs"]
mod grid_span_calc_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/image_sizing_matrix_tests.rs"]
mod image_sizing_matrix_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/indeterminate_default_pseudo_tests.rs"]
mod indeterminate_default_pseudo_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/grid_maximize_tracks_tests.rs"]
mod grid_maximize_tracks_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/grid_fit_content_tests.rs"]
mod grid_fit_content_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/flex_float_tests.rs"]
mod flex_float_tests;
#[cfg(test)]
#[path = "tests/nested_layout_matrix_tests.rs"]
mod nested_layout_matrix_tests;
#[cfg(test)]
#[path = "tests/network_identity_tests.rs"]
mod network_identity_tests;
#[cfg(test)]
#[path = "tests/zero_font_size_tests.rs"]
mod zero_font_size_tests;
#[cfg(test)]
#[path = "tests/zero_size_overflow_clip_tests.rs"]
mod zero_size_overflow_clip_tests;
#[cfg(test)]
#[path = "tests/table_engine_tests.rs"]
mod table_engine_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/ws_beside_block_replaced_tests.rs"]
mod ws_beside_block_replaced_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/shadow_focus_nav_tests.rs"]
mod shadow_focus_nav_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/shadow_tree_tests.rs"]
mod shadow_tree_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/skip_identical_render_tests.rs"]
mod skip_identical_render_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/box_sizing_inherit_tests.rs"]
mod box_sizing_inherit_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/display_inherit_tests.rs"]
mod display_inherit_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/element_scroll_tests.rs"]
mod element_scroll_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/styled_scrollbar_tests.rs"]
mod styled_scrollbar_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/transform_parse_tests.rs"]
mod transform_parse_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/transform_rect_tests.rs"]
mod transform_rect_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/replaced_ratio_tests.rs"]
mod replaced_ratio_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/visually_hidden_tests.rs"]
mod visually_hidden_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/wheel_routing_tests.rs"]
mod wheel_routing_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/work_counters_tests.rs"]
mod work_counters_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/scroll_into_view_tests.rs"]
mod scroll_into_view_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/inert_sheet_tests.rs"]
mod inert_sheet_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/inserted_link_tests.rs"]
mod inserted_link_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/live_turn_panic_tests.rs"]
mod live_turn_panic_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/lend_safe_point_tests.rs"]
mod lend_safe_point_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/link_sheet_cssom_tests.rs"]
mod link_sheet_cssom_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/link_sheet_order_tests.rs"]
mod link_sheet_order_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/svg_paint_sheet_order_tests.rs"]
mod svg_paint_sheet_order_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/sticky_scroll_tests.rs"]
mod sticky_scroll_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/sticky_flex_grid_tests.rs"]
mod sticky_flex_grid_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/sticky_table_paint_tests.rs"]
mod sticky_table_paint_tests;
#[cfg(test)]
#[path = "tests/flex_shorthand_tests.rs"]
mod flex_shorthand_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/lazy_geometry_tests.rs"]
mod lazy_geometry_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/snapshot_stage_tests.rs"]
mod snapshot_stage_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/feed_fill_paint_tests.rs"]
mod feed_fill_paint_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/backdrop_filter_tests.rs"]
mod backdrop_filter_tests;
#[cfg(test)]
#[path = "tests/beacon_tests.rs"]
mod beacon_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/box_shadow_blur_tests.rs"]
mod box_shadow_blur_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/clip_path_shape_tests.rs"]
mod clip_path_shape_tests;
#[cfg(all(test, feature = "headless"))]
#[path = "tests/script_global_lexical_tests.rs"]
mod script_global_lexical_tests;
use rustkit_net::policy::FetchPolicy;
use rustkit_net::{LoaderConfig, NetError, ReferrerPolicy, Request, RequestDestination, ResourceLoader};
pub use rustkit_renderer::RenderStats;
#[cfg(windows)]
pub use rustkit_renderer::CaptureMetadata as ScreenshotMetadata;
use rustkit_viewhost::{Bounds, ViewId, WindowHandle};
use thiserror::Error;
use tokio::sync::mpsc;
use tracing::{debug, info, trace, warn};
use url::Url;

#[cfg(target_os = "windows")]
use windows::Win32::Foundation::HWND;

use rustkit_net::{str_url_for_log, url_for_log};

#[cfg(test)]
#[path = "tests/url_for_log_tests.rs"]
mod url_for_log_tests;

/// Errors that can occur in the engine.
#[derive(Error, Debug)]
pub enum EngineError {
    #[error("View error: {0}")]
    ViewError(String),

    #[error("Network error: {0}")]
    NetworkError(#[from] NetError),

    #[error("Navigation error: {0}")]
    NavigationError(String),

    #[error("Render error: {0}")]
    RenderError(String),

    #[error("JS error: {0}")]
    JsError(String),

    #[error("View not found: {0:?}")]
    ViewNotFound(EngineViewId),
}

/// Unique identifier for an engine view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EngineViewId(u64);

impl EngineViewId {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(1);
        Self(COUNTER.fetch_add(1, Ordering::Relaxed))
    }

    pub fn raw(&self) -> u64 {
        self.0
    }
}

/// Engine events emitted to the host application.
#[derive(Debug, Clone)]
pub enum EngineEvent {
    /// Navigation started.
    NavigationStarted { view_id: EngineViewId, url: Url },
    /// Navigation committed (first bytes received).
    NavigationCommitted { view_id: EngineViewId, url: Url },
    /// Page fully loaded.
    PageLoaded {
        view_id: EngineViewId,
        url: Url,
        title: Option<String>,
    },
    /// Navigation failed.
    NavigationFailed {
        view_id: EngineViewId,
        url: Url,
        error: String,
    },
    /// Title changed.
    TitleChanged {
        view_id: EngineViewId,
        title: String,
    },
    /// Console message from JavaScript.
    ConsoleMessage {
        view_id: EngineViewId,
        level: String,
        message: String,
    },
    /// View resized.
    ViewResized {
        view_id: EngineViewId,
        width: u32,
        height: u32,
    },
    /// View received focus.
    ViewFocused { view_id: EngineViewId },
    /// Download started.
    DownloadStarted { url: Url, filename: String },
    /// Image loaded.
    ImageLoaded {
        view_id: EngineViewId,
        url: Url,
        width: u32,
        height: u32,
    },
    /// Image failed to load.
    ImageError {
        view_id: EngineViewId,
        url: Url,
        error: String,
    },
    /// Favicon detected.
    FaviconDetected { view_id: EngineViewId, url: Url },
    /// A laid-out frame, when this engine has no presenter of its own.
    /// The content thread's load publishes these while the load is still
    /// running; the window presents them. A commit with no display list
    /// is not sent.
    FrameCommitted(FrameCommit),
}

/// The `Accept` of an image request: Chrome's image header without
/// `image/avif`, which rustkit-codecs cannot decode. Without a header of
/// its own an image request carried the transport's navigation default,
/// which lists AVIF, and the image CDNs answered with it (44 `<img>`s on
/// microsoft, shopify and walmart failed as "Unknown image format").
/// Add `image/avif` back when a decoder lands.
const IMAGE_ACCEPT: &str = rustkit_net::fetch_metadata::IMAGE_ACCEPT;

/// Frame spares built in this process and the time spent building them
/// (`Engine::refill_spare`), logged at INFO on each build for the stress
/// harness's record (SPARE-COST). Process-wide: a stress run is one engine.
static SPARES_BUILT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static SPARE_BUILD_US: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// View state.
#[allow(dead_code)]
/// The document side of a subresource request (see
/// [`Engine::subresource_referrer`]).
#[derive(Debug, Clone, Default)]
struct SubresourceReferrer {
    url: Option<Url>,
    policy: ReferrerPolicy,
}

impl SubresourceReferrer {
    /// A GET for `url` that carries this referrer and policy, with the fetch
    /// destination the shield classifies by.
    fn get_for(&self, url: Url, destination: RequestDestination) -> Request {
        let mut request = Request::get(url)
            .referrer_policy(self.policy)
            .destination(destination);
        if destination == RequestDestination::Image {
            request = request.header(
                http::header::ACCEPT,
                http::HeaderValue::from_static(IMAGE_ACCEPT),
            );
        }
        match &self.url {
            Some(referrer) => request.referrer(referrer.clone()),
            None => request,
        }
    }
}

/// The SVG sweep breaks a non-convex fill into consecutive trapezoids.
/// Pack them once, so moving this list into a containing frame shares the
/// points and the renderer can process a run with one transform and clip.
/// Limit each run to keep batch growth and clipping at the edges bounded.
fn append_svg_paint(out: &mut Vec<rustkit_layout::DisplayCommand>, paint: Vec<rustkit_layout::DisplayCommand>) {
    use rustkit_layout::DisplayCommand as Cmd;
    let mut iter = paint.into_iter();
    while let Some(cmd) = iter.next() {
        if let Cmd::FillPolygon { points, color } = &cmd {
            if let Ok(first) = <[(f32, f32); 4]>::try_from(points.as_slice()) {
                let rest = iter.as_slice().iter().take(127).take_while(|c| {
                    matches!(c, Cmd::FillPolygon { points, color: next } if points.len() == 4 && color == next)
                }).count();
                if rest >= 7 {
                    let mut quads = Vec::with_capacity(rest + 1);
                    quads.push(first);
                    for piece in iter.by_ref().take(rest) {
                        if let Cmd::FillPolygon { points, .. } = piece {
                            quads.push(points.as_slice().try_into().expect("four points"));
                        }
                    }
                    out.push(Cmd::FillQuads { quads: quads.into(), color: *color });
                    continue;
                }
            }
        }
        out.push(cmd);
    }
}

/// Tiles one SVG background may paint before the rest are dropped: each
/// tile is the document's whole command list again, so a 1px pattern
/// repeated across a page would otherwise multiply into millions. The
/// gradient lane caps at 50 per axis; this is the same total.
const MAX_SVG_BACKGROUND_TILES: usize = 2500;

/// The vector commands that paint `svg` as a CSS background of the box
/// `rect`: the document rendered once per tile the raster lane would draw
/// ([`rustkit_layout::background_tiles`]), clipped to the box. The
/// renderer only knows textures, so a `BackgroundImage` naming an SVG is
/// replaced by these, as an `<img>` of one is.
///
/// An SVG with no `width`/`height` has no size of its own: with a
/// `viewBox` it has a ratio and `auto` sizes it like `contain`; with
/// neither it fills the box (CSS Images 3, default sizing).
fn svg_background_commands(
    svg: &rustkit_svg::SvgDocument,
    rect: rustkit_layout::Rect,
    size: &rustkit_layout::BackgroundSize,
    position: (f32, f32),
    offset: (f32, f32),
    repeat: rustkit_layout::BackgroundRepeat,
) -> Vec<rustkit_layout::DisplayCommand> {
    let (width, height) = match (&svg.width, &svg.height, &svg.view_box) {
        (Some(_), Some(_), _) => svg.get_size(rect.width, rect.height),
        (_, _, Some(vb)) if vb.width > 0.0 && vb.height > 0.0 => {
            let scale = (rect.width / vb.width).min(rect.height / vb.height);
            (vb.width * scale, vb.height * scale)
        }
        _ => (rect.width, rect.height),
    };
    let mut tiles = rustkit_layout::background_tiles(rect, size, position, offset, repeat, width, height);
    if tiles.is_empty() {
        return Vec::new();
    }
    if tiles.len() > MAX_SVG_BACKGROUND_TILES {
        warn!(tiles = tiles.len(), "SVG background tile count over the cap; painting the first {MAX_SVG_BACKGROUND_TILES}");
        tiles.truncate(MAX_SVG_BACKGROUND_TILES);
    }
    let mut commands = vec![rustkit_layout::DisplayCommand::PushClip(rect)];
    for tile in tiles {
        // A standalone SVG document: `currentColor` is the initial black.
        for command in svg.render(tile.x, tile.y, tile.width, tile.height) {
            rustkit_layout::clip_vector_command(command, rect, &mut commands);
        }
    }
    commands.push(rustkit_layout::DisplayCommand::PopClip);
    commands
}

/// `svg` as an image document (`<img>`, CSS background): with no `viewBox`,
/// one is synthesized from an absolute `width`/`height` with
/// `preserveAspectRatio="none"`, as Blink does for SVG images, so the
/// document stretches to the box it is drawn in like a raster. Without
/// it `render` drew it at its own size: a 100x100 data: square stayed
/// 100x100 in a 48px `<img>`. An inline `<svg>` gets no such viewBox.
fn image_svg(mut svg: rustkit_svg::SvgDocument) -> rustkit_svg::SvgDocument {
    if svg.view_box.is_none() {
        if let (Some(w), Some(h)) = (&svg.width, &svg.height) {
            let absolute = |l: &rustkit_svg::SvgLength| !matches!(l, rustkit_svg::SvgLength::Percent(_));
            let (width, height) = (w.to_px(0.0), h.to_px(0.0));
            if absolute(w) && absolute(h) && width > 0.0 && height > 0.0 {
                svg.view_box = Some(rustkit_svg::ViewBox { min_x: 0.0, min_y: 0.0, width, height });
                svg.stretch = true;
            }
        }
    }
    svg
}

/// A raster image for `url`, fetched like every other subresource: through
/// the resource loader, so the shield sees the request, it carries the
/// Referer the document's policy allows, and the caller's deadline bounds
/// it. The image manager decodes what arrives on its decode pool and caches
/// it, unless `nav` was superseded by then (threads plan D1). A cached
/// image or a `data:` URL needs no request.
///
/// `inspector` records the request, if one is made; a caller that bounds
/// the future with a deadline gets an `over_budget` failure when it drops it.
async fn fetch_raster_image(
    loader: &ResourceLoader,
    image_manager: &ImageManager,
    referrer: &SubresourceReferrer,
    url: Url,
    nav: rustkit_image::DecodeNav,
    inspector: Option<(&Arc<Inspector>, &'static str, tokio::time::Instant)>,
) -> Result<Arc<rustkit_image::LoadedImage>, rustkit_image::ImageError> {
    use rustkit_image::ImageError;

    if url.scheme() == "data" || image_manager.is_cached(&url) {
        return image_manager.load(url).await;
    }
    let guard = inspector
        .and_then(|(inspector, initiator, deadline)| {
            inspector
                .begin_request(&url, "GET", ResourceType::Image, Some(initiator))
                .map(|g| g.over_budget_at(deadline, "subresource budget spent"))
        });
    let response = match loader.fetch(referrer.get_for(url.clone(), RequestDestination::Image)).await {
        Ok(response) => response,
        Err(e) => {
            inspector::fail_net(guard, &e);
            return Err(ImageError::FetchError(format!("{e} for {url}")));
        }
    };
    let received = guard.map(|g| g.received(&response));
    if !response.ok() {
        if let Some(received) = received {
            received.unread();
        }
        return Err(ImageError::FetchError(format!(
            "HTTP {} for {}",
            response.status, url
        )));
    }
    // Where the response came from, for a canvas's origin checks.
    image_manager.record_response_urls(
        &url,
        response.redirect_chain.iter().map(|(u, _)| u.clone()).chain([response.url.clone()]),
    );
    let content_type = response.content_type.as_ref().map(|mime| mime.to_string());
    let body = match response.bytes().await {
        Ok(body) => body,
        Err(e) => {
            if let Some(received) = received {
                received.fail(FailureStage::Connect, "body cut off");
            }
            return Err(ImageError::FetchError(format!("{e} for {url}")));
        }
    };
    // Read before the body moves to the decode pool.
    let body_len = body.len();
    let decoded = image_manager
        .decode_fetched(&url, content_type.as_deref(), body.to_vec(), nav)
        .await;
    if let Some(received) = received {
        match &decoded {
            // An SVG served under an image URL goes on to the SVG lane; a
            // superseded decode still had its response arrive whole.
            Ok(_) | Err(ImageError::Svg(_)) | Err(ImageError::Superseded) => received.read(body_len),
            Err(_) => received.fail(FailureStage::Decode, "image did not decode"),
        }
    }
    decoded
}

/// What one image pass is to fetch, and everything the fetch needs
/// ([`Engine::plan_image_loads`]). It owns its parts, so the fetch can
/// outlive the call that planned it.
struct ImagePlan {
    /// Raster images (and anything not named `.svg`).
    pending: Vec<Url>,
    svg_urls: Vec<Url>,
    /// Images already in a cache that the pass counts as loaded.
    already_loaded: usize,
    /// The URLs only an `<img>` outside the document asks for (E54).
    offscreen: std::collections::HashSet<Url>,
    /// Each image's own budget, counted from when its request starts
    /// (`subresource_budget_ms`; LAT9).
    budget: std::time::Duration,
    /// How long a load waits for the pass: the budget from when the pass
    /// was planned, as before LAT9. What is still out then goes on as live
    /// work and is put in on the live turn it arrives.
    wait_until: tokio::time::Instant,
    /// An image not started by then fails without a request: the cap on
    /// one pass ([`IMAGE_PASS_START_BUDGETS`] budgets from planning).
    start_by: tokio::time::Instant,
    referrer: SubresourceReferrer,
    loader: Arc<ResourceLoader>,
    image_manager: Arc<ImageManager>,
    /// The navigation the decodes belong to.
    nav: rustkit_image::DecodeNav,
    inspector: Arc<Inspector>,
    /// What asked for the images: `parser`, or `script` for a pass over
    /// what scripts added. A CSS background is always `css`.
    initiator: &'static str,
    css_urls: std::collections::HashSet<Url>,
}

impl ImagePlan {
    /// Nothing to fetch.
    fn is_empty(&self) -> bool {
        self.pending.is_empty() && self.svg_urls.is_empty()
    }
}

/// What a load found: its stylesheet links in document order, the sheets
/// that arrived within the budget by URL (`None`: fetched, not a sheet), and
/// the fetches still out at the budget.
type LoadedSheets = (
    Vec<SheetLink>,
    std::collections::HashMap<Url, Option<Stylesheet>>,
    Vec<script_net::LiveFuture<(Url, Option<Stylesheet>)>>,
);

/// One `<link rel=stylesheet href>` of the document (CH2.E20): the element
/// and its resolved URL. Its `media` attribute is read when the cascade
/// places the sheet (`sheet_document_order`), so a change applies at once.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SheetLink {
    pub(crate) owner: NodeId,
    pub(crate) url: Url,
}

/// What an image pass fetched ([`Engine::fetch_planned_images`]). Raster
/// images are already in the image manager's cache; the SVG documents wait
/// here for the engine's.
struct FetchedImages {
    loaded: usize,
    svgs: Vec<(String, rustkit_svg::SvgDocument)>,
    /// The URLs whose load failed (LAT9-r1): an error status, a failed
    /// connection, bytes that do not decode. What Chrome would show as a
    /// broken image. See [`layout_ctx::FailedImages`].
    failed: Vec<String>,
    /// The URLs the engine stopped loading on its own account: the image's
    /// budget ran out, or it got no slot within the pass's cap. Such an
    /// image was slow or queued, not broken; Chrome would still load it.
    /// It is not a failure to the page: nothing of it is kept, the element
    /// goes on painting what it painted and reads as still loading.
    gave_up: Vec<String>,
    /// Loaded images that no box shows (E54): the image of an `<img>` that
    /// is in no document tree. Its element hears `load`; the page is not
    /// laid out again for it.
    offscreen: usize,
}

/// An event the engine owes an `<img>` (raw NodeId) about its image (E54).
enum ImageEvent {
    /// The image is in: its own size, and the URL it came from (empty for
    /// a `data:` URL, which is the element's own `src`).
    Load { node: usize, width: u32, height: u32, url: String },
    /// Its load failed.
    Error { node: usize },
    /// The engine gave up on it: no event, a pending `decode()` resolves.
    GaveUp { node: usize },
}

impl FetchedImages {
    fn loaded(count: usize, svgs: Vec<(String, rustkit_svg::SvgDocument)>) -> Self {
        Self { loaded: count, svgs, failed: Vec::new(), gave_up: Vec::new(), offscreen: 0 }
    }

    /// The image's load failed: the page is told ([`FetchedImages::failed`]).
    fn failed(url: &Url) -> Self {
        Self { failed: vec![url.to_string()], ..Self::loaded(0, Vec::new()) }
    }

    /// The engine gave up on the image; the page is not told
    /// ([`FetchedImages::gave_up`]).
    fn gave_up(url: &Url) -> Self {
        Self { gave_up: vec![url.to_string()], ..Self::loaded(0, Vec::new()) }
    }
}

/// Images one pass fetches at once. SVG and raster images share them, so
/// a slow SVG holds one slot, not the pass (LAT9).
const MAX_CONCURRENT_IMAGE_LOADS: usize = 8;

/// How many budgets after a pass is planned its last image may start: with
/// 8 slots and an 8 s budget, a pass ends within 40 s however many images
/// the page names, and an image still queued at 32 s fails unrequested.
const IMAGE_PASS_START_BUDGETS: u32 = 4;

/// One image of a pass ([`Engine::start_planned_images`]): what it needs,
/// owned, so it can run on the network runtime.
struct ImageJob {
    url: Url,
    /// Named `.svg`: the SVG lane. Anything else is raster, and an SVG
    /// served under it is handed back by its type.
    svg: bool,
    slots: Arc<tokio::sync::Semaphore>,
    start_by: tokio::time::Instant,
    budget: std::time::Duration,
    referrer: Arc<SubresourceReferrer>,
    loader: Arc<ResourceLoader>,
    image_manager: Arc<ImageManager>,
    nav: rustkit_image::DecodeNav,
    inspector: Arc<Inspector>,
    initiator: &'static str,
}

/// What a view's last presented frame was drawn from: the frame is drawn
/// again when any of it no longer holds.
struct PresentedFrame {
    /// `ViewState::frame_generation` of the display list it drew.
    generation: u64,
    scroll_offset: (f32, f32),
    surface: (u32, u32),
    /// Images the display list names that were not in the cache yet.
    missing_images: Vec<Url>,
    at: std::time::Instant,
}

/// A frame older than this is drawn again at the next wake, changed or
/// not, so that an input to the frame this bookkeeping does not know about
/// costs a second of staleness and not a stuck window.
const PRESENTED_FRAME_MAX_AGE: std::time::Duration = std::time::Duration::from_secs(1);

/// SKIP-IDENTICAL-RENDER: whether `next`, a new commit, is the frame already on screen. `shown` is what
/// was presented and `previous` the commit it was drawn from. True only when everything the frame is
/// drawn from is known and equal: the document, scroll, viewport, background, popup state and the
/// display list's commands, with no image the presented frame missed that has `arrived` since, and no
/// video or GPU canvas named in the list (their content changes under a key the list names unchanged).
/// Fonts: a web face that loads changes the shaped runs, so the list. Anything else (a resize, an input
/// this does not know) is the presented frame's own bookkeeping: [`Engine::frame_is_current`] and the
/// one-second refresh draw it.
fn same_frame(
    previous: &presenter::FrameCommit,
    shown: &PresentedFrame,
    next: &presenter::FrameCommit,
    arrived: impl Fn(&Url) -> bool,
) -> bool {
    let (Some(old), Some(new)) = (previous.list.as_deref(), next.list.as_deref()) else {
        return false;
    };
    shown.generation == previous.generation
        && shown.scroll_offset == previous.scroll_offset
        && previous.nav_generation == next.nav_generation
        && previous.scroll_offset == next.scroll_offset
        && previous.max_scroll_offset == next.max_scroll_offset
        && previous.laid_out_for == next.laid_out_for
        && previous.canvas == next.canvas
        && previous.modal_popup == next.modal_popup
        && previous.root_scrollbar == next.root_scrollbar
        && previous.web_fonts.same_as(&next.web_fonts)
        && !shown.missing_images.iter().any(|url| arrived(url))
        && (std::ptr::eq(old, new) || (!old.commands.is_panel_edit()
            && !new.commands.is_panel_edit() && old.commands == new.commands))
        && (new.commands.is_panel_edit() || !new.commands.iter().any(names_live_content))
}

/// A list command whose pixels live outside the list, under a key it names unchanged while they move.
fn names_live_content(cmd: &rustkit_layout::DisplayCommand) -> bool {
    use rustkit_layout::DisplayCommand as C;
    match cmd {
        C::Image { url, .. } | C::BackgroundImage { url, .. } | C::MaskedColor { url, .. } => {
            media::is_video_key(url) || canvas_paint::is_gpu_key(url)
        }
        _ => false,
    }
}

/// The most inputs a view holds for its next commit (LAT1c); more are
/// counted `no_frame`. A page that commits nothing through 256 inputs is
/// already the story.
const MAX_PENDING_INPUTS: usize = 256;

/// What a view holds for the document it shows: the document, its script
/// bindings, style and layout data, display list, scroll position and the
/// bookkeeping of its load. Split out of [`ViewState`] (Stage 0 of the
/// nested-browsing-contexts plan) so that a nested document can own one
/// too. A pure move: no field changed name, type or meaning, and
/// `ViewState` derefs to it, so `view.document` reads as before.
/// HTML §2.4.1 "document base URL": the first `<base>` with an `href`, in tree order,
/// its `href` parsed against the document's URL; else (none, or it does not parse) the
/// document's URL. The base for a followed link, a form's action and the document's
/// resources (NAV-FORMS); script reads the same through `document.baseURI`.
fn document_base_url(document: &Document, doc_url: Option<&Url>) -> Option<Url> {
    fn first_base_href(node: &Rc<Node>) -> Option<String> {
        if let NodeType::Element { tag_name, attributes, .. } = &node.node_type {
            if tag_name.eq_ignore_ascii_case("base") {
                if let Some(href) = attributes.get("href") {
                    return Some(href.clone());
                }
            }
        }
        node.children().iter().find_map(first_base_href)
    }
    let href = first_base_href(document.root());
    match (href, doc_url) {
        (Some(href), Some(doc)) => doc.join(href.trim()).ok().or_else(|| Some(doc.clone())),
        (Some(href), None) => Url::parse(href.trim()).ok(),
        (None, doc) => doc.cloned(),
    }
}

impl DocState {
    /// The document base URL ([`document_base_url`]), worked out again only after the
    /// DOM or the document's URL changed.
    fn base_url(&self) -> Option<Url> {
        let generation = rustkit_dom::mutation_generation();
        if let Some((at, url, base)) = self.base_url_cache.borrow().as_ref() {
            if *at == generation && *url == self.url {
                return base.clone();
            }
        }
        let base = match &self.document {
            Some(document) => document_base_url(document, self.url.as_ref()),
            None => self.url.clone(),
        };
        *self.base_url_cache.borrow_mut() = Some((generation, self.url.clone(), base.clone()));
        base
    }
}

struct DocState {
    url: Option<Url>,
    /// The document base URL as last worked out ([`DocState::base_url`]), with the
    /// DOM generation and document URL it was worked out for.
    base_url_cache: std::cell::RefCell<Option<(u64, Option<Url>, Option<Url>)>>,
    title: Option<String>,
    /// The HTTP status the view's document came with; None for a document
    /// that came from no response (`load_html`).
    http_status: Option<u16>,
    document: Option<Rc<Document>>,
    #[allow(dead_code)]
    layout: Option<Rc<LayoutBox>>,
    /// Where `layout` has its `position: fixed` boxes that the scroll
    /// leaves in place (`LayoutBox::held_fixed_paths`), read when the
    /// layout is stored. With none, a hit test is the pruned walk of the
    /// page; with some, those boxes and that walk. `None` (not known) is
    /// always safe: the boxes are then looked for on every hit test.
    held_fixed: Option<Vec<Vec<usize>>>,
    /// The view's display list, shared with the presenter's newest
    /// `FrameCommit` for it (`Arc`: one allocation, two owners; a new
    /// layout replaces it, nothing writes into it).
    #[allow(dead_code)]
    display_list: Option<Arc<DisplayList>>,
    #[allow(dead_code)]
    bindings: Option<DomBindings>,
    /// The canvases of the page's bindings, held apart from them: the
    /// display list reads what they drew while the page's own scripts have
    /// the bindings out of the view (`run_page_scripts`).
    canvases: Option<rustkit_bindings::CanvasSource>,
    /// Each canvas's paint from the last display list, by node
    /// (`canvas_paint::CanvasPaint`): a canvas whose recording and box did
    /// not change is not painted again.
    canvas_paints: HashMap<usize, canvas_paint::CanvasPaint>,
    /// The element the pointer was over at its last move (raw NodeId).
    hovered_node: Option<usize>,
    /// What the script writes flushed for the next relayout could restyle
    /// (incremental-restyle PR 1: logged, not acted on). Taken by
    /// `relayout`, which keeps it in `last_dirty`.
    pending_dirty: Option<restyle_invalidation::DirtySet>,
    /// RETAINED-STYLES-SPLICE cluster B: the elements whose class or id the flushed writes changed,
    /// and the parents whose children changed: the identity selectors under them may have changed
    /// with no restyle (`identity_roots`). Taken by `relayout` with `pending_dirty`.
    pending_identity: Vec<usize>,
    /// TREE-REUSE (a): the per-element styles of this view's last build, kept for the next one
    /// while `RUSTKIT_RETAINED_STYLES` is on (`RetainedStylesScope`).
    retained_styles: Option<StyleMemo>,
    /// Script wrote to the DOM since the title was last compared with the
    /// document's (`Engine::follow_script_title`).
    title_stale: bool,
    /// The most recent dirty set, including a flush that proved no relayout was needed.
    last_dirty: Option<restyle_invalidation::DirtySet>,
    /// A chain a sheet reads has changed since the last build.
    pointer_restyle: bool,
    /// Set by `relayout` for the build it is about to run: nothing but a
    /// pointer restyle asked for it, so it may keep the laid-out tree
    /// (`Engine::repaint_restyled`).
    restyle_only: bool,
    /// IDLE-RELAYOUT F1: paint-only animation frames out of view moved the
    /// laid-out boxes but built no display list, so `display_list` paints an
    /// older frame of them. The next render builds the list first.
    animation_list_behind: bool,
    /// What the last full layout was built with: the chains and the view's
    /// size (`Engine::repaint_restyled`).
    laid_with: Option<LaidWith>,
    /// The document selection as the engine paints it (`selection.rs`),
    /// and the drag that is moving it.
    doc_selection: Option<selection::DocSelection>,
    /// Current scroll offset (x, y) in pixels.
    scroll_offset: (f32, f32),
    /// Maximum scroll offset based on content size.
    max_scroll_offset: (f32, f32),
    /// External stylesheets loaded from <link> elements. Shared, so a
    /// relayout takes them without copying every rule, and so the rule
    /// index can tell the same list from a new one by identity
    /// (`SheetsFingerprint`).
    external_stylesheets: Rc<Vec<Stylesheet>>,
    /// The load skipped its pre-stylesheet layout because the document has
    /// `<link rel=stylesheet>` (render-blocking, as in Chrome): the layout
    /// with no sheets was cascaded in full and then thrown away.
    /// `load_subresources` takes this and lays out even if every sheet failed.
    initial_layout_deferred: bool,
    /// What the current document's scripts did on load (see [`ScriptRecord`]).
    script_log: Vec<ScriptRecord>,
    /// A panic came out of this document's JS (a live turn's timers): the context may be left mid-call
    /// (a frame pushed, the realm and recursion depth unrestored), so no more script runs in it. The load
    /// paths stop at their own `poisoned`; this is the same for the turns after the load.
    script_retired: bool,
    /// The document response's `Referrer-Policy` header, if it had a valid one.
    header_referrer_policy: Option<ReferrerPolicy>,
    /// Every image URL the last full `load_images` pass and the post-script
    /// passes after it looked at, loaded or not. The post-script pass
    /// fetches only what is not in here.
    images_attempted: std::collections::HashSet<Url>,
    /// The `<img>` elements (node ids) a `window.stop()` let go of: written and not yet fetched when
    /// it ran. An element written again after it, and any other element with the same URL, loads.
    stopped_images: std::collections::HashSet<usize>,
    /// The `frame_generation` the live loop last looked for script-added
    /// images at. A layout a live turn did not make itself (a scroll's
    /// observers and listeners, a click, a key) can show images too.
    images_planned_for: u64,
    /// The current document's fetch policy: a URL-loaded page with
    /// JavaScript on has one, anything else has none. The load's script
    /// requests and the live loop's go through the same one, so its request
    /// counters cover both.
    script_policy: Option<Arc<FetchPolicy>>,
    /// Script requests the live loop has started for the current document
    /// and not yet delivered.
    live_requests: Vec<script_net::LiveRequest>,
    /// Modules a dynamic `import()` asked for after the load that the live
    /// loop has started and not yet supplied, and how many it has started
    /// for the current document (the page's module cap).
    live_modules: Vec<script_net::LiveModule>,
    live_modules_started: usize,
    /// Image fetches the live loop has started for what the current
    /// document's scripts added, and not yet kept.
    live_images: Vec<script_net::LiveFuture<FetchedImages>>,
    /// MEDIA-AVF: the document's `<video>` / `<audio>` elements and their resources'
    /// fetches in flight (`media.rs`).
    media: media::MediaElements,
    /// Each with the element and run it is for: a fetch nobody waits on is dropped.
    live_media: Vec<(usize, u64, script_net::LiveFuture<media::MediaFetched>)>,
    /// Stylesheet fetches still out: the load's past its subresource
    /// budget (Z row S6) and those for links scripts inserted (CH2.E20).
    /// Each lands in `fetched_sheets` under its URL on a live turn.
    live_sheets: Vec<script_net::LiveFuture<(Url, Option<Stylesheet>)>>,
    /// The document's `<link rel=stylesheet>` elements in document order,
    /// each with its resolved URL: the load's, then as the live loop
    /// finds them. `external_stylesheets` is the sheet of each link whose
    /// fetch has landed, in this order ([`sheets_in_link_order`]), so a
    /// link cascades where it stands, the same URL in two links is two
    /// sheets, and a removed link takes its sheet with it (#984 R1 HOLD:
    /// an inserted link used to take a slot after every load sheet).
    sheet_links: Vec<SheetLink>,
    /// The `<link>` that owns each entry of `external_stylesheets`, so the
    /// cascade can place it among the `<style>` sheets in document order
    /// (`sheet_document_order`; #984 second HOLD: every external sheet
    /// used to come after every `<style>` sheet).
    external_sheet_owners: Rc<Vec<NodeId>>,
    /// Every sheet this document has fetched, by URL; `None` when the
    /// fetch failed or the body was not a sheet. A URL is fetched once per
    /// document (`sheet_urls_seen`) however many links name it.
    fetched_sheets: std::collections::HashMap<Url, Option<Stylesheet>>,
    /// Every stylesheet link URL this document has requested, the load's
    /// and those its scripts inserted since (CH2.E20), so a link is
    /// fetched once.
    sheet_urls_seen: std::collections::HashSet<Url>,
    /// YAHOO-Y1: the stylesheet links that have fired `load` or `error`, by
    /// owner, with the URL they fired for (an `href` change fires again).
    sheet_link_events: std::collections::HashMap<NodeId, Url>,
    /// YAHOO-Y1: the document's `<link rel=preload as=style>` elements: each
    /// URL is fetched once into `fetched_sheets` (a stylesheet link naming
    /// it later takes that sheet) and the link fires `load` or `error`.
    style_preloads: Vec<SheetLink>,
    /// The frame generation at which the live loop last looked for
    /// stylesheet links the page's scripts inserted; `None` until the
    /// first live turn of this document.
    sheets_checked_for: Option<u64>,
    /// External classic scripts the page inserted whose fetches are still
    /// out, or finished and not yet run. The fetch is not tied to a turn
    /// deadline. A live turn runs one whose fetch has finished (an
    /// `async = false` script waits for the in-order scripts before it) and
    /// fires `load` or `error`. A new document retires the queue.
    live_inserted: script_net::InsertedScripts,
    /// Navigation whose `window` `load` is waiting on [`Self::live_inserted`].
    /// Set only by [`Engine::load_url_yielding`], after `DOMContentLoaded`,
    /// when an inserted script is still queued. `None` for [`Engine::load_url`]
    /// and for a page that inserted nothing: those fire `load` before they
    /// return. A newer document clears it without firing `load`.
    load_tail: Option<u64>,
    /// POST-NAVIGATION: a form POST handed to the embedder as a navigation to its action URL and
    /// not yet loaded. The embedder navigates by URL, so the body waits here and the next load of
    /// exactly that URL sends it ([`Engine::arm_submission`]).
    armed_post: std::cell::RefCell<Option<ArmedPost>>,
    /// Who started the navigation the embedder was last handed (`take_script_navigation*`), for the load of
    /// that URL: its Sec-Fetch-Site, Sec-Fetch-User and Referer (NAV-INITIATOR-METADATA).
    nav_initiator: std::cell::RefCell<Option<NavInitiator>>,
    /// WINDOW-OPEN: the bodies of POST forms aimed at a new tab, by action URL, until
    /// [`Engine::take_open_requests`] hands them out with their requests.
    open_posts: std::cell::RefCell<Vec<(String, OpenPost)>>,
    /// Navigations this view has begun (`begin_nav_as`): an armed POST is for the next one only.
    navs_begun: u64,
    /// Causes noted since the last relayout (see `relayout_cause`).
    relayout_pending: PendingCauses,
    /// Relayouts since the current document was committed, by cause.
    relayout_stats: RelayoutStats,
    /// What the style and layout build reads and writes of this view
    /// (`layout_ctx::ViewLayout`): focus, the pointer chains, control
    /// state, the sheet cache, the rule index, html's overflow.
    lay: Rc<layout_ctx::ViewLayout>,
}

/// A same-origin `<iframe>`'s document, loaded into a child realm of its
/// view's runtime (nested browsing contexts, Stage 2; only with
/// `EngineConfig::nested_contexts`).
struct FrameState {
    /// The frame's document as an offscreen view of this engine: its own
    /// style, layout, display list, timers and script network, with the
    /// child realm's bindings (Stage 3). Its display list is painted into
    /// the parent's at the iframe's content box.
    view: EngineViewId,
    scroll_index: rustkit_renderer::ScrollIndex,
    #[allow(dead_code)]
    url: Url,
}

/// The display-list key of the iframe element `node`'s replaced box.
fn frame_key(node: usize) -> String {
    format!("rustkit-frame:{node}")
}

fn frame_node(key: &str) -> Option<usize> {
    key.strip_prefix("rustkit-frame:").and_then(|n| n.parse().ok())
}

/// The document that started a navigation, held for the load of its URL ([`DocState::nav_initiator`]). As an
/// [`ArmedPost`], it goes with navigation `after_nav + 1` of that URL and no other, within `ARMED_POST_TTL`.
#[derive(Debug, Clone)]
struct NavInitiator {
    url: Url,
    /// The page that asked: the request's referrer (Sec-Fetch-Site's other side, the Referer's source).
    from: Url,
    policy: ReferrerPolicy,
    /// The page had transient user activation when the navigation was taken (a click, a key press).
    user: bool,
    armed_at: std::time::Instant,
    after_nav: u64,
}

/// A form POST waiting for its navigation to load (POST-NAVIGATION).
struct ArmedPost {
    /// The action URL the embedder was told to navigate to.
    url: Url,
    body: Vec<u8>,
    content_type: String,
    /// The page that submitted the form: the Referer's source and the Origin's.
    from: Url,
    /// That page's referrer policy: the POST's Referer, and whether its Origin is `null` (POST-FORM-REFERRER).
    policy: ReferrerPolicy,
    armed_at: std::time::Instant,
    /// `navs_begun` when armed: the POST goes with navigation `after_nav + 1` and no other.
    after_nav: u64,
}

/// How long an armed POST waits for its load. The embedder starts the load in the same turn (a
/// channel hop); a navigation that never comes must not turn a later typed address into a POST.
const ARMED_POST_TTL: std::time::Duration = std::time::Duration::from_secs(10);

struct ViewState {
    /// The top-level document's state (see [`DocState`]).
    doc: DocState,
    /// The view's frames by the parent document's iframe node id
    /// (`EngineConfig::nested_contexts`), and the navigation they belong to.
    frames: HashMap<usize, FrameState>,
    frames_nav: u64,
    /// What the last wheel moved, while a run of wheels holds to it.
    wheel_gesture: Option<WheelGesture>,
    /// CH2.E7: a styled scrollbar's thumb being dragged, from the press to
    /// the release.
    scrollbar_drag: Option<ScrollbarDrag>,
    /// CH2.E7: the scroller whose thumb the pointer is over (`:hover`).
    scrollbar_hover: Option<WheelTarget>,
    /// CH2.E7: the element a press on a styled scrollbar went to (the
    /// scroller, or the root element for the viewport's bar). Until the
    /// release, the press's mouse events target it, and the release fires
    /// no `click` (Chrome).
    scrollbar_pressed: Option<usize>,
    id: EngineViewId,
    /// Counts the display lists this view has been given.
    frame_generation: u64,
    presented: Option<PresentedFrame>,
    /// Counts the frames this view has presented (a diagnostic: the threads
    /// plan's per-view frame count; the tests read it to see how many draws
    /// one input cost).
    frames_presented: u64,
    /// SKIP-IDENTICAL-RENDER: commits that were the frame on screen, so not drawn again.
    frames_unchanged: u64,
    /// CH3.A7: the app owns this view (its chrome, a panel). Only a
    /// document the app loads into such a view (`load_html`) gets the app
    /// bridge (`window.ipc`, `window.hiwaveChrome`); web content never does.
    app_owned: bool,
    viewhost_id: ViewId,
    /// The element the developer tools outline on this page
    /// (`Engine::devtools_highlight`), drawn over the display list.
    devtools_highlight: Option<usize>,
    /// The inputs the view took since its last commit
    /// (`Engine::note_input`; moves sampled, the earliest kept); they ride
    /// the next commit for the input-to-present log (LAT1c), or are
    /// counted `no_frame` when their turn changed no frame.
    input_pending: Vec<InputMark>,
    /// Inputs since the last commit that presented no frame of their own.
    inputs_unpresented: u32,
    /// The host of the view's current visit, as `wgate::begin_visit` was
    /// told it (`-` for an HTML load), for the commit's [`wgate::VisitTag`].
    visit_host: Arc<str>,
    /// The view's stop state: the interrupt word another thread (the
    /// watchdog, later the user's Stop) sets to end its running script.
    /// Lives as long as the view; each new document's bindings get it.
    control: Arc<rustkit_js::ViewControl>,
    navigation: NavigationStateMachine,
    /// This view's newest navigation (threads plan M3b): one more for each
    /// `load_url` or `load_html`, never for Stop. A load captures it before
    /// its first await and re-checks it, and the view's cancel watermark
    /// (`ViewControl::cancel_nav`), at every await and between its scripts
    /// and subresource phases. A newer navigation, `Engine::stop` or a
    /// [`NavCanceller`] on another thread makes the load stale, and a stale
    /// load abandons without touching view state.
    ///
    /// Fetches still out when a load is cancelled are dropped with the
    /// load's future; their responses never reach the engine.
    nav_id: u64,
    /// Wakes a load waiting on the network when its navigation is
    /// cancelled from another thread ([`NavCanceller`]).
    nav_signal: Arc<tokio::sync::Notify>,
    /// The decode pool's key (D1): a decode that comes back with an older
    /// one is dropped. Bridged to `nav_id`, not replaced by it: it moves on
    /// with every new `nav_id` and also on every Stop and observed cancel,
    /// so Stop on a loaded page still drops the decodes it has out while
    /// later images on the same document (and `nav_id`) decode normally.
    decode_epoch: u64,
    #[allow(dead_code)]
    nav_event_rx: mpsc::UnboundedReceiver<LoadEvent>,
    /// A listener cancelled the `pointerdown` of the press in progress:
    /// its `mousedown` and `mouseup` are not fired (Pointer Events §11.3).
    compat_mouse_suppressed: bool,
    /// CH2.E22: the last focus the user moved was moved by the pointer
    /// (Chromium's last focus type): script's focus then matches
    /// `:focus-visible` only on a control that takes typed text. False
    /// until the first, and after a focus moved from the keyboard. Kept
    /// across documents, as Chromium keeps it per page.
    focus_by_pointer: bool,
    /// CH2.E22: the focused button a Space keydown went to; its keyup
    /// clicks it.
    space_armed: Option<usize>,
    /// MULTI-VIEW-TABS: the keys whose keydown the page heard and whose
    /// keyup it has not (key code, key), so a tab hidden mid-press hears
    /// their keyup (`tab_focus.rs`).
    keys_held: Vec<(u32, String)>,
    /// Where the pointer was at its last move, in viewport coordinates.
    pointer_at: Option<(f32, f32)>,
    /// The frame (`frame_generation`, scroll offset) the hovered chain was
    /// last hit-tested against (CH2.E15): a frame whose boxes or scroll
    /// moved since hit-tests the still pointer again.
    hover_hit_at: Option<(u64, (f32, f32))>,
    /// The primary button is held: between a press and its release.
    primary_button_down: bool,
    /// The element the press in progress landed on (raw NodeId).
    press_target: Option<usize>,
    /// The image button the person's click being handled hit, and where in it from
    /// its padding edge, for the submission's `name.x`/`name.y` (`click_at_point`).
    image_click: std::cell::Cell<Option<(usize, i32, i32)>>,
    select_drag: Option<selection::SelectDrag>,
    /// Which press of a multi-click the button went down for (1 single,
    /// 2 double...): the release fires `dblclick` after the second.
    press_clicks: u32,
    /// The click count the press or release being dispatched reports as
    /// `detail` (`mousedown`, `mouseup`, `click`, `auxclick`; CH2.E4).
    event_clicks: u32,
    /// What the window was last told about the pointer: the cursor and
    /// the tooltip (CH2.E4, `PageEvent::Cursor` / `Tooltip`).
    hover_reported: Option<HoverFeedback>,
    /// HTML drag and drop: the press's drag candidate, or the drag in
    /// progress (drag_drop.rs).
    drag: drag_drop::DragState,
    /// The press in progress has had its say on the focus (it moved it, or
    /// a listener cancelled the press): the release leaves the focus alone.
    press_settled_focus: bool,
    /// Whether the view itself has focus.
    view_focused: bool,
    /// The view host said the view lost the system focus and has not said
    /// it came back: `document.hasFocus()` is false. A view that was never
    /// told either way (a headless one) reads as focused.
    view_blurred: bool,
    /// Headless bounds (only set for headless views, None for window-based views).
    headless_bounds: Option<Bounds>,
    /// Bounds the view was given since its last layout (`set_view_bounds`):
    /// the next live turn lays out once, at these, and fires `resize`.
    pending_resize: Option<Bounds>,
    /// The viewport last published to the page (`window.innerWidth` /
    /// `innerHeight`). A later resize at this size is not an event, and a
    /// queued size the view has already left is not dispatched.
    announced_viewport: Option<(u32, u32)>,
    /// The view's Inspector record (see `inspector`).
    inspector: Arc<Inspector>,
    /// WEB-STORAGE-ORIGIN: the view's browsing context for web storage. It
    /// outlives navigations: `sessionStorage` is the tab's, per origin.
    storage_tab: web_storage::Tab,
    /// #1839 R2: the app's tab this view shows ([`Engine::set_storage_tab`]).
    /// The app shows every tab in one view, so `sessionStorage` is keyed by
    /// this when it is set, and by the view's own tab otherwise.
    app_storage_tab: Option<u64>,
}

impl Engine {
    /// Whether a panic retired this view's script (`DocState::script_retired`).
    #[cfg(test)]
    pub(crate) fn script_retired(&self, id: EngineViewId) -> bool {
        self.views.get(&id).is_some_and(|view| view.doc.script_retired)
    }
}

impl DocState {
    /// The page's script context, unless a panic retired it (`script_retired`): then none, and every
    /// path that would run page script (input events, `execute_script`, a live turn) sees a document
    /// without one.
    fn live_bindings(&self) -> Option<&DomBindings> {
        if self.script_retired {
            None
        } else {
            self.bindings.as_ref()
        }
    }
}

impl std::ops::Deref for ViewState {
    type Target = DocState;
    fn deref(&self) -> &DocState {
        &self.doc
    }
}

impl std::ops::DerefMut for ViewState {
    fn deref_mut(&mut self) -> &mut DocState {
        &mut self.doc
    }
}

impl ViewState {
    /// WEB-STORAGE-ORIGIN: the store key of the tab this view shows: the
    /// app's tab when the app named one, else the view's own.
    fn storage_key(&self) -> u64 {
        self.app_storage_tab.map_or_else(|| self.storage_tab.id(), web_storage::app_tab_key)
    }

    /// `external_stylesheets` and `external_sheet_owners` from the links
    /// and the fetched sheets, in document order, each sheet under its
    /// link's media (CH2.E20). A new `Rc` each time: the build's sheet
    /// fingerprint tells the lists apart by identity.
    fn rebuild_link_sheets(&mut self) {
        let (owners, sheets) = link_sheets(&self.sheet_links, &self.fetched_sheets);
        self.external_sheet_owners = Rc::new(owners);
        self.external_stylesheets = Rc::new(sheets);
        self.publish_link_sheets();
    }

    /// Row LINK-STYLESHEET-CSSRULES: give the document each stylesheet
    /// link's loaded sheet, so its CSSOM `cssRules` are the sheet's rules
    /// (web_cssom.js parses the text as it does a `<style>`'s). Another
    /// origin's sheet is published without text: its `cssRules` throws.
    fn publish_link_sheets(&self) {
        let Some(document) = self.document.as_deref() else {
            return;
        };
        let sheets = self
            .sheet_links
            .iter()
            .filter_map(|link| {
                let sheet = self.fetched_sheets.get(&link.url)?.as_ref()?;
                Some((link.owner, sheet.cssom_text.clone()))
            })
            .collect();
        document.set_link_sheets(sheets);
    }

    /// What `log`'s writes could restyle, against the rule index this view
    /// was last built with (see `restyle_invalidation`).
    fn dirty_set(&self, log: &rustkit_bindings::MutationLog) -> restyle_invalidation::DirtySet {
        let Some(document) = self.document.as_deref() else {
            return restyle_invalidation::DirtySet::full("no_document");
        };
        let index = self.lay.rule_reads.borrow();
        let trees = self.lay.tree_styles.borrow();
        restyle_invalidation::DirtySet::compute_in_trees(
            log,
            document,
            index.as_deref().map(|ix| &ix.reads.invalidation),
            Some(&*trees as &dyn restyle_invalidation::TreeIndexes),
        )
    }

    /// An empty selector invalidation set alone is insufficient. Only skip a
    /// complete batch of unobserved HTML data or ARIA attributes. No structural
    /// writes, lost records, shadow selectors, inline styles or forced tree
    /// can ride along. The caller still runs observers and follows focus.
    fn only_unread_metadata(&self, log: &rustkit_bindings::MutationLog) -> bool {
        if log.full || log.records.is_empty()
            || !log.records.iter().all(|r| r.kind == rustkit_bindings::MutationKind::Attribute
                && r.attr.as_deref().is_some_and(|name| name.starts_with("data-") || name.starts_with("aria-")))
            || self.layout.is_none() || self.display_list.is_none()
            || self.pending_dirty.is_some() || !self.relayout_pending.is_empty()
            || self.pointer_restyle || self.lay.forced_tree.borrow().is_some()
            || incremental_layout::mode() != incremental_layout::Mode::Off || !retained_styles_off()
            || forced_reuse::animations_refuse(&self.lay).is_some()
        {
            return false;
        }
        let Some(document) = self.document.as_deref() else { return false };
        if document.has_shadow_roots() {
            return false;
        }
        let reads = self.lay.attr_reads.borrow();
        let Some(names) = reads.as_ref() else { return false };
        log.records.iter().all(|r| {
            !names.iter().any(|name| Some(name) == r.attr.as_ref())
                && document.get_node(rustkit_dom::NodeId::new(r.node)).is_some_and(|node| {
                    matches!(&node.node_type, NodeType::Element { namespace, .. }
                        if namespace.is_empty() || namespace == "http://www.w3.org/1999/xhtml")
                        // Plain inline declarations cannot read an attribute.
                        // Keep the conservative path for functions (attr,
                        // var, ...), escapes and unknown substitutions.
                        && node.get_attribute("style").is_none_or(|s| !s.contains(['(', '\\']))
                        && drawing_ancestor(document, r.node).is_none()
                })
        })
    }

    /// Log the outgoing document's relayout totals and start counting
    /// afresh. Both load paths call this before they store the new URL.
    fn summarize_relayouts_for_navigation(&mut self) {
        let stats = std::mem::take(&mut self.relayout_stats);
        self.relayout_pending = PendingCauses::default();
        // FORCED-READ: the outgoing document's forced builds, by stage.
        let (forced_build_ms, forced_layout_ms) = self.lay.forced_stage_ms.take();
        if stats.relayouts == 0 {
            return;
        }
        let url = self
            .url
            .as_ref()
            .map(relayout_cause::summary_url)
            .unwrap_or_default();
        info!(
            "relayout summary url={} relayouts={} by_cause={} causes={} mutations={} trees_reused={} total_ms={:.1} layouts_skipped={} animation_frames_painted={} animation_paint_ms={:.1} forced_layouts={} forced_ms={:.1} forced_build_ms={:.1} forced_layout_ms={:.1} forced_styles={} forced_style_ms={:.1}",
            url,
            stats.relayouts,
            stats.by_first_cause,
            stats.by_cause,
            stats.mutations,
            stats.trees_reused,
            stats.total_ms,
            stats.layouts_skipped,
            stats.animation_frames_painted,
            stats.animation_paint_ms,
            stats.forced_layouts,
            stats.forced_ms,
            forced_build_ms,
            forced_layout_ms,
            stats.forced_styles,
            stats.forced_style_ms
        );
        // LAT22 probe: why the document's forced reads built the tree.
        let reasons = std::mem::take(&mut *self.lay.forced_build_reasons.borrow_mut());
        if !reasons.is_empty() {
            let field = reasons.iter().map(|(why, n)| format!("{why:?}:{n}")).collect::<Vec<_>>().join(",");
            // No URL: the relayout summary just above names the document.
            info!("forced read builds reasons={{{}}}", field);
        }
    }

    /// Drops what belonged to the last document. Both load paths call
    /// this where they store the new one, before anything is laid out.
    fn reset_for_new_document(&mut self) {
        // A new document invalidates every per-node side table. NodeId is
        // PER-DOCUMENT (each Document restarts its counter at 1), so a
        // surviving entry keyed by raw id 4 would be read as the NEW page's
        // node 4: the previous page's typed text painted into a fresh
        // control, with first-focus seeding skipped because the key already
        // exists. The old doc comment claimed reload dropped this map; it
        // did not, and asserting a lifetime the code does not implement is
        // how a silent correctness bug hides in plain sight.
        // (Prometheus, #110 R1 must-fix.)
        svg_prepass::clear_custom();
        self.lay.edit_states.borrow_mut().clear();
        self.lay.tree_styles.borrow_mut().clear();
        self.lay.checked_states.borrow_mut().clear();
        self.lay.shown_images.borrow_mut().clear();
        *self.lay.failed_images.borrow_mut() = layout_ctx::FailedImages::default();
        *self.lay.loaded_images.borrow_mut() = layout_ctx::LoadedImages::default();
        self.lay.select_popup.borrow_mut().take();
        self.lay.select_popup_release.set(false);
        self.lay.select_popup_opening_press.set(false);
        self.lay.element_scrolls.borrow_mut().clear();
        self.lay.scrollbar_marks.borrow_mut().clear();
        self.lay.root_scrollbar.set(false);
        self.lay.container_sizes.borrow_mut().clear();
        *self.lay.container_facts.borrow_mut() = container_query::BuildFacts::default();
        self.lay.container_rules.set(false);
        self.lay.cq_units_seen.set(false);
        self.lay.incremental_layout.borrow_mut().take();
        self.lay.focused_node.set(None);
        // Likewise the old page's transitions and their per-node values.
        self.lay.animations.borrow_mut().reset();
        // LAT14: and the animated-style layer the page's Web Animations
        // wrote, with the CSS animations published to script and script's
        // controls of them: per raw NodeId as well, and shared with every
        // document's bindings. Until 2026-11-08 it survived the swap: the
        // next document's animation frames found a layer entry for a node
        // the new page never captured and every one was laid out in full
        // (`LayoutCtx::animation_frame`), and a new element that took the
        // old node's id painted the old page's animated values.
        *self.lay.animated.borrow_mut() = rustkit_bindings::AnimatedStyles::default();
        self.wheel_gesture = None;
        self.animation_list_behind = false;
        self.scrollbar_drag = None;
        self.scrollbar_hover = None;
        self.scrollbar_pressed = None;
        self.hovered_node = None;
        self.lay.hover_chain.borrow_mut().clear();
        self.lay.active_chain.borrow_mut().clear();
        self.lay.focus_chain.borrow_mut().clear();
        self.lay.focus_visible.set(false);
        self.lay.rule_reads.borrow_mut().take();
        self.pending_dirty = None;
        self.pending_identity.clear();
        self.retained_styles = None;
        self.last_dirty = None;
        self.pointer_restyle = false;
        self.restyle_only = false;
        self.laid_with = None;
        self.pointer_at = None;
        self.hover_hit_at = None;
        self.primary_button_down = false;
        self.press_target = None;
        self.drag = drag_drop::DragState::default();
        self.press_settled_focus = false;
        self.doc_selection = None;
        self.select_drag = None;
        self.compat_mouse_suppressed = false;
        self.script_log.clear();
        self.script_policy = None;
        // The last document's canvases: the next bindings install their own
        // (Prometheus, #905 R1: a failed bindings creation must not leave
        // the old page's canvases painting into same-id nodes).
        self.canvases = None;
        self.canvas_paints.clear();
        // The last document's requests are nobody's now.
        self.live_requests.clear();
        self.live_modules.clear();
        self.live_modules_started = 0;
        self.live_images.clear();
        self.media = media::MediaElements::default();
        self.live_media.clear();
        self.lay.media_sizes.borrow_mut().clear();
        self.live_sheets.clear();
        self.sheet_links.clear();
        self.external_sheet_owners = Rc::default();
        self.fetched_sheets.clear();
        self.sheet_urls_seen.clear();
        self.sheet_link_events.clear();
        self.style_preloads.clear();
        self.sheets_checked_for = None;
        // The previous document's inserted scripts must not run here. A
        // fetch still out is discarded when its result arrives. A load tail
        // parked on that document must not fire `load` on this one.
        if let Some(nav_id) = self.load_tail.take() {
            self.control.end_load(nav_id);
        }
        self.live_inserted.retire(self.nav_id);
        // The last document's sheets, before the first layout of this one.
        // `load_subresources` assigns the new document's when they have
        // been fetched, which is after a document that links none has been
        // laid out; and `load_html` fetches nothing at all.
        self.external_stylesheets = Rc::default();
        // And the parsed `<style>` sheets: correct to keep (they are keyed
        // by text), but the new document is unlikely to share them.
        self.lay.sheet_cache.borrow_mut().clear();
        self.lay.prepared_sheets.borrow_mut().take();
        self.initial_layout_deferred = false;
        self.images_attempted.clear();
        self.stopped_images.clear();
    }
}

/// Engine configuration.
#[derive(Debug, Clone)]
pub struct EngineConfig {
    /// User agent string.
    pub user_agent: String,
    /// Enable JavaScript.
    pub javascript_enabled: bool,
    /// Enable cookies.
    pub cookies_enabled: bool,
    /// Default background color.
    pub background_color: [f64; 4],
    /// Disable animations and transitions for deterministic parity captures.
    /// When true, all CSS animations and transitions are ignored during rendering.
    pub disable_animations: bool,
    /// The page clock has no real time in it (virtual time plus a fixed step per read), so a capture
    /// that steps the timers reproduces every `t`-driven frame. Off by default: a live page reads a
    /// clock that flows. Its own switch, not a side effect of `disable_animations`.
    pub deterministic_page_clock: bool,
    /// The document timeline reads each animation frame's exact grid time, with no real time in it
    /// (TIMELINE1): script animations compute from it, so a capture reads the same animation times
    /// every run, however long its turns take in real time. Frame callbacks' timestamps and
    /// `performance.now()` still flow. Off by default: a live page's timeline is its frames' stamps.
    pub grid_frame_stamps: bool,
    /// The load's timer horizon is cut into frames of virtual time (LOAD-VIRTUAL-TIME): the page is
    /// laid out and its observers are told between timers of different 16 ms frames of the timers'
    /// clock, never inside one. Off, a slice ends once 16 ms of real time has passed, so where the
    /// layouts and observer callbacks fall among the timers depends on how fast the engine runs
    /// (walmart: a faster layout put more timers in a slice, and the page opened a dialog it did not
    /// open at the slower speed). Off by default: a window publishes frames on the real clock.
    pub virtual_load_frames: bool,
    /// How long the page's scripts may execute on the load path. Only
    /// JavaScript counts: a fetch, a module load, or any other network
    /// wait does not. Once the executions so far have used it, a script
    /// not yet started is recorded as over budget. A script already
    /// running is bounded by the loop-iteration limit, and by this only
    /// with `interrupt_scripts_at_budget` (the watchdog is armed for that
    /// one execution: the script, a callback, or a microtask drain).
    /// An external script the page inserted while the document was still
    /// loading does not spend this budget on its fetch, and it does not
    /// delay `DOMContentLoaded`. It does delay `window` `load` and
    /// `readyState` `complete` until that script has run and fired `load`
    /// or `error`.
    pub script_budget_ms: u64,
    /// CAPTURE-SCRIPT-BUDGET: charge the load's `script_budget_ms` in units of JavaScript work
    /// (`rustkit_js::work_units`: one per function call and one per loop back-edge), each counted as
    /// this many nanoseconds, instead of in wall-clock time. Whether a later script runs then depends
    /// on the work the earlier ones did, not on how fast the machine did it (walmart's offline replay,
    /// 2026-11-26: 3.7 s of script idle, 5.3 to 11 s with the memo off or every core busy, the 5 s
    /// budget in between, and its header scripts ran only in the first). `None`, the default and the
    /// app's: wall-clock time. With `interrupt_scripts_at_budget` too (a capture's default,
    /// REPLAY-INTERRUPT-DEFAULT), the units still decide whether a later script runs, and the
    /// watchdog only stops an execution that reaches its stop (`live_script_stop_ms`) in real
    /// time. A live turn's budget stays wall-clock time.
    pub script_budget_unit_ns: Option<u64>,
    /// With `script_budget_unit_ns`: the units of work charged for each element a layout forced by
    /// script lays out (a geometry read after a write in the same execution, which builds the
    /// document's styles and boxes before the script goes on). The units of JavaScript do not see
    /// that work; on a layout-heavy page it is most of the script's time (squarespace's offline
    /// replay, 2026-11-29: with layout uncounted its timers ran on to 405 callbacks and 35 relayouts,
    /// where real time had stopped them at 256 and 9). A count, not a time, so a fixed replay stops
    /// at the same place on every run. 0 leaves layout uncounted.
    pub script_budget_layout_units_per_element: u64,
    /// With `script_budget_unit_ns`: the real time the load's scripts may still take, so a page whose
    /// time goes to work the units do not count (layout, native built-ins) still ends its load. The
    /// load's timers count too: on github's live page (2026-11-27) they ran 10 s of mostly native
    /// work, where the 5 s wall-clock budget had stopped them, and lyft's capture then passed the
    /// board's 30 s timeout. 10 s, twice the default budget: above walmart's script time with every
    /// core busy and the layout memo on (6.2 s), below a capture's timeout.
    pub script_budget_wall_backstop_ms: u64,
    /// How far the page's virtual timer clock runs after `load`.
    pub timer_horizon_ms: u64,
    /// Iterations any single loop in a page script may run before Boa
    /// throws an error the script cannot catch. It is the guard for a config
    /// without `interrupt_scripts_at_budget`; with the watchdog on, the time
    /// budget stops a runaway and this is only a backstop. 10M ended a
    /// legitimate heavy loop in 50 to 70 ms in an optimized build (JS1).
    pub script_loop_iteration_limit: u64,
    /// Device pixel ratio an image's `srcset` is selected for (E54b): 1.0 for the headless and
    /// parity captures, the display's scale in the app. Not a layout scale: boxes stay in CSS px.
    pub device_pixel_ratio: f32,
    /// Wall-clock budget for each subresource phase of a load (stylesheets,
    /// then web fonts, then images). A fetch not finished when its phase's
    /// budget runs out is dropped, and the page renders without it. The
    /// network client's own timeout (30s) equals the real-site board's
    /// whole capture budget, so one stalled stylesheet used to blank the page.
    pub subresource_budget_ms: u64,
    /// Register the script-network bridge on pages loaded from a URL, so
    /// the page's `XMLHttpRequest`/`fetch` (built on the bridge) can reach
    /// the network, always under the page's `FetchPolicy`. Off: those
    /// names do not exist on the page at all.
    pub script_network_enabled: bool,
    /// Rounds of take-requests / fetch / deliver the engine runs after the
    /// page's scripts and after each lifecycle step. A response handler can
    /// start more requests; whatever is still pending after the last round
    /// completes with a network error.
    pub script_network_rounds: u32,
    /// Same-origin `<iframe>` documents (nested browsing contexts, Stage 2
    /// of docs/diagnostics/2026-11-11/nested-browsing-contexts-plan.md).
    /// Off by default: an iframe stays an empty box with `contentWindow`
    /// null, as before.
    pub nested_contexts: bool,
    /// `WebAssembly` in every realm (WASM W1, docs/design/WASM-W1.md). Off
    /// unless `HIWAVE_WEBASSEMBLY=1`: defining it changes what real pages do
    /// (they take their wasm path), and W1 has stated gaps (no memory grow).
    pub webassembly: bool,
    /// With nested contexts on: pre-built spare frames, so a frame inserted
    /// by script has its about:blank document at once (JETSTREAM-IFRAME-SYNC).
    /// On by default; tests can set this to `false` to compare late attach.
    pub frame_spares: bool,
    /// Optional replay proxy URL (test-only, for deterministic HAR replay).
    pub replay_proxy: Option<Url>,
    /// A cookie jar shared with other engines (MULTI-VIEW-TABS: the app's one
    /// jar for every tab). `None`: the engine's loader keeps a jar of its own.
    pub cookie_jar: Option<Arc<rustkit_net::CookieJar>>,
    /// Stop a page script that is still running when `script_budget_ms` is
    /// spent, at its next call into the host (a read or write of the
    /// document: most DOM methods; a property the bindings keep in script
    /// is not one), with an error the script cannot catch. Off by default: the board is
    /// measured with scripts that run to their end, and a script cut at
    /// the budget is a different frame. The live app turns it on, where a
    /// script that does not end is a window that does not answer. With
    /// [`Self::live_script_stop_ms`] set (the app) a started script is
    /// stopped there instead, and the spent budget only keeps the next one
    /// in that phase from starting (each load phase installs its budget).
    pub interrupt_scripts_at_budget: bool,
    /// How long the script of one live-loop turn may execute
    /// (`pump_live`: timer callbacks and response handlers), and how long
    /// the listeners of one input event may (a mouse event, a key, the
    /// `input` of a typed key, a `resize`). Network waits inside the turn
    /// do not count. Read only with `interrupt_scripts_at_budget`; the
    /// watchdog is armed once per execution, and script still running when
    /// its allowance is spent is stopped.
    ///
    /// This is the turn's **allowance**, what frame pacing rests on: once
    /// the turn's JavaScript has spent it, no further callback starts in the
    /// turn (the rest go out on the next turn, after this one's frame). With
    /// [`Self::live_script_stop_ms`] unset it is also where a running script
    /// is stopped.
    pub live_turn_budget_ms: u64,
    /// Where a live script is **stopped**, apart from the allowance (owner,
    /// 2026-11-21: stop a script at 30 s, [`LIVE_SCRIPT_STOP_MS`]; how much
    /// script a turn runs before yielding to rendering stays
    /// [`Self::live_turn_budget_ms`]). With it set, one execution of a live
    /// turn (a timer callback, a response handler, a microtask drain) and
    /// the listeners of one input event may each run this long before they
    /// are stopped, however much of the turn's allowance is left; the turn
    /// still starts no further callback once its allowance is spent. Never
    /// below the allowance: a raised allowance raises the stop with it.
    /// `None` (the engine's default): the stop is the allowance, as before.
    ///
    /// A load's executions are stopped here too, never below
    /// [`Self::script_budget_ms`], which then only decides whether the next
    /// one starts (load budget fix B, owner 2026-12-02).
    pub live_script_stop_ms: Option<u64>,
    /// Copy, cut and paste use the system clipboard (macOS `NSPasteboard`,
    /// CH2.E3) instead of an in-memory one. Off by default: tests and
    /// captures must not touch the user's clipboard. The app turns it on.
    pub system_clipboard: bool,
    /// The embedder loads the URL a page's script asks for
    /// ([`Engine::take_script_navigation`]), as the live app does. A load
    /// whose scripts have asked to leave then does not wait for the images
    /// those scripts added: nobody will see that page. Off by default: a
    /// capture never follows the page, and shows it as it was.
    pub follows_script_navigation: bool,
    /// What the page asks of the network once its `load` event has fired
    /// (a load handler's `fetch`, an XHR, an `<img>` a beacon appends, and
    /// the same from the load's timers) is left to the live loop
    /// ([`Engine::pump_live`]): the load neither waits for it nor delays
    /// `PageLoaded`. What was asked before `load` keeps the load waiting,
    /// as it does today. The live app turns it on: those requests are
    /// tracking pings that may never stop. Off by default: a capture shows
    /// the page once what it asked for has arrived.
    pub post_load_requests_live: bool,
    /// Whether views keep an Inspector buffer, and how URLs in its events
    /// are shown (see `inspector`). By default a view records nothing until
    /// a panel attaches, then keeps a
    /// [`TAB_RING_CAPACITY`](inspector::TAB_RING_CAPACITY) ring
    /// ([`InspectorConfig::tab`]; `HIWAVE_DEVTOOLS_RING=1` keeps it from
    /// the start); a sink attached with
    /// [`Engine::add_inspector_sink`] turns recording on for its view.
    pub inspector: InspectorConfig,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            // HiWave's one network identity (docs/NETWORK_IDENTITY.md).
            user_agent: rustkit_http::default_user_agent(),
            javascript_enabled: true,
            cookies_enabled: true,
            background_color: [1.0, 1.0, 1.0, 1.0], // White
            disable_animations: false,
            deterministic_page_clock: false,
            grid_frame_stamps: false,
            virtual_load_frames: false,
            script_budget_ms: 5_000,
            script_budget_unit_ns: None,
            script_budget_layout_units_per_element: SCRIPT_LAYOUT_UNITS_PER_ELEMENT,
            script_budget_wall_backstop_ms: 10_000,
            timer_horizon_ms: 5_000,
            script_loop_iteration_limit: 1_000_000_000,
            device_pixel_ratio: 1.0,
            subresource_budget_ms: 8_000,
            script_network_enabled: true,
            script_network_rounds: 8,
            // Off unless `HIWAVE_NESTED_CONTEXTS=1`: the switch for trying
            // frames in a built app or parity-capture before the flip.
            nested_contexts: std::env::var("HIWAVE_NESTED_CONTEXTS").ok().as_deref() == Some("1"),
            webassembly: std::env::var("HIWAVE_WEBASSEMBLY").ok().as_deref() == Some("1"),
            frame_spares: true,
            replay_proxy: None,
            cookie_jar: None,
            interrupt_scripts_at_budget: false,
            live_turn_budget_ms: 5_000,
            live_script_stop_ms: None,
            follows_script_navigation: false,
            post_load_requests_live: false,
            inspector: InspectorConfig::tab(),
            system_clipboard: false,
        }
    }
}

/// Timer callbacks one load may run (a 16ms `requestAnimationFrame` loop
/// across the default 5s horizon is ~300).
const MAX_TIMER_CALLBACKS: u32 = 10_000;

/// Most timer callbacks one turn of the live loop runs (`Engine::pump_live`).
/// A page that owes more keeps them for the next turn, so input and paint
/// get a turn in between.
const MAX_LIVE_TIMER_CALLBACKS: u32 = 1_000;

/// Wall-clock budget of one live turn's timer phase. A rendering update
/// can happen between tasks (HTML event loop): once this much real time
/// has passed, the turn publishes its frame and leaves timers that are
/// still due for the next turn. Callbacks that finish inside the budget
/// still run in the one turn, which is what a pump of a few timers observes.
const LIVE_FRAME_MS: u64 = 16;

thread_local! {
    /// ANIM-UPDATE-ORDER: the frame time this thread's current turn updated its animations to
    /// before its round (`Engine::presample_animations`).
    static PRESAMPLED_FRAME: std::cell::Cell<Option<f64>> = const { std::cell::Cell::new(None) };
    /// Views whose animations were already painted and counted by `presample_animations` in
    /// the current live turn, so a subsequent empty-change post-rAF flush on the same view
    /// does not double-count `layouts_skipped` / `animation_frames_painted`.
    static PRESAMPLED_PAINTED: std::cell::RefCell<std::collections::HashSet<EngineViewId>> =
        std::cell::RefCell::new(std::collections::HashSet::new());
}

/// The animation clock a turn leaves (ANIM-UPDATE-ORDER): the frame's stamp `clock`, or the time
/// the turn updated its animations to before its round (`presampled`) when the stamp is within a
/// millisecond of it (the stamp carries the clock's reads), so the settle does not draw the same
/// frame again. Never below the presampled time: the animations were already drawn at it, and a
/// stamp read lower (a real clock against the grid) would step the painted time back.
fn turn_animation_clock(clock: f64, presampled: Option<f64>) -> f64 {
    match presampled {
        Some(at) if (clock - at).abs() < 1.0 => at,
        Some(at) => clock.max(at),
        None => clock,
    }
}

#[cfg(all(test, feature = "headless"))]
pub(crate) fn turn_animation_clock_for_tests(clock: f64, presampled: Option<f64>) -> f64 {
    turn_animation_clock(clock, presampled)
}

/// What a load lends the engine to at its safe points (LAT15): the content
/// thread's endpoint, which applies the window's commands that may run
/// there. See [`Engine::safe_point`].
pub(crate) type ServeFn<'s> = dyn FnMut(&mut Engine) -> Served + 's;

/// What one safe point's serve did.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Served {
    /// At least one command was applied.
    pub ran: bool,
    /// A command applied asked to leave the page: a followed link, a
    /// submit, a script navigation. The window loads that page next.
    pub leave: bool,
}

thread_local! {
    /// Set while a load has lent the engine out at a safe point.
    static SERVING: Cell<bool> = const { Cell::new(false) };
}

/// A document whose load ended early (Stop, a cancel after the commit)
/// reads `complete`, as Chrome's does after a stop, rather than the
/// `loading` it has read since the commit. No `readystatechange` fires: no
/// page code runs for a stopped load. Not for a runtime that panicked
/// (nothing more runs on it; its `readyState` stays as it was).
fn settle_ready_state(bindings: Option<&DomBindings>) {
    let Some(bindings) = bindings else { return };
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        bindings.host_script("if (document.readyState !== 'complete') { __rk.setDocState(document, 'readyState', 'complete'); }")
    }));
}

/// Whether this thread is inside a load's safe point.
fn serving() -> bool {
    SERVING.with(|s| s.get())
}

/// Marks this thread as inside a safe point until dropped.
struct ServingScope;

impl ServingScope {
    fn enter() -> Self {
        SERVING.with(|s| s.set(true));
        ServingScope
    }
}

impl Drop for ServingScope {
    fn drop(&mut self) {
        SERVING.with(|s| s.set(false));
    }
}

/// Longest one turn of the live loop spends on the script requests that are
/// out (XHR, fetch). The loop is the UI thread: a request is started on the
/// turn that finds it and delivered on the turn after its answer comes, and
/// no turn waits for one. Until 2026-10-05 a turn waited up to two seconds
/// for its requests and then failed them, so one slow request stopped
/// input, timers and paint for two seconds and never arrived.
const LIVE_NETWORK_SLICE: std::time::Duration = std::time::Duration::from_millis(2);

/// How long a turn waits for a fetch that was queued while a response was
/// being delivered, so the request is on the wire before a navigation in
/// the same task can drop it. [`script_net::settle_live`] returns as soon
/// as one answer is ready, so a loopback beacon does not wait this long.
const LIVE_HANDOFF_SLICE: std::time::Duration = std::time::Duration::from_millis(50);

/// How long a request started by the live loop may take before the page gets
/// a network error for it.
const LIVE_REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// How long one script fetch may wait: a parser script, an inserted script,
/// a module, or an XHR/`fetch` during the load. The same 30 s as
/// [`LIVE_REQUEST_TIMEOUT`]. It is not the script budget. When it runs out
/// that request fails; it never arms the watchdog and never refuses a host
/// call, and a script whose body did arrive still runs.
///
/// These waits already ran on the window thread before the budget counted
/// JavaScript time only: `load_url` is `block_on` there. They were not
/// moved onto that thread. They are no longer cut off by the script
/// budget, so a slow page can hold the thread for the waits plus the
/// JavaScript. Giving the app's chrome a turn during a wait is a
/// follow-up of its own: it needs the window thread's event-loop lock
/// to be re-entrant, which tao's is not.
const SCRIPT_NETWORK_CAP: std::time::Duration = LIVE_REQUEST_TIMEOUT;

/// Most records the live loop adds to a view's script log. A timer that
/// throws on every tick would otherwise grow it for as long as the page is
/// open.
const MAX_LIVE_SCRIPT_RECORDS: usize = 2_000;

/// How long the console line about a stopped script may take
/// ([`end_live_turn`]).
const STOP_NOTE_BUDGET: std::time::Duration = std::time::Duration::from_millis(50);

/// How a page `<script>` is scheduled, per its `type`, `src`, `async`
/// and `defer` attributes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScriptTiming {
    /// Parser-blocking: runs in document order.
    Classic,
    /// `defer` external script: after the document is parsed, in order.
    Defer,
    /// `async` external script: when it arrives (here, after the deferred ones).
    Async,
}

/// The largest page script `run_page_scripts` starts. It was 4 MiB while
/// Boa's parse and compile grew with the square of a scope's variables:
/// YouTube's 10.9 MB `kevlar_base` bundle ran for 12.7 s. Since the scope
/// name index (#1376) that bundle parses in about 1.4 s and compiles in about
/// 0.6 s, so the limit now bounds memory, not time: Boa peaks at about 85
/// bytes per source byte, about 1.4 GB for a 16 MiB script.
const MAX_PAGE_SCRIPT_BYTES: usize = 16 * 1024 * 1024;

/// Why an inline HTML load (`load_html`) does not run a script: it runs
/// inline classic scripts only. Every other `Skipped` there is a script it
/// meant to run and could not.
pub const HTML_LOAD_RUNS_INLINE_CLASSIC_ONLY: &str = "an inline HTML load runs inline classic scripts only";

/// One `<script>` after fetching: its log label, then its source text or
/// the reason it will not run.
/// `(label, node id, fetched source or why not, is a module script, its
/// Inspector facts)`. A module's label is the URL it was finally served
/// from (`inline#n` for an inline one).
type FetchedScript = (String, usize, Result<(ScriptTiming, String), ScriptOutcome>, bool, ScriptFetched);

/// The page's `<script>`s as they arrive (LAT17). Each fetch fills its
/// document-order slot when it lands, so the run can start a script as soon
/// as it and the scripts before it are in, instead of after every fetch.
///
/// The driver owns the fetches. Whoever awaits on the load polls it: the
/// subresource phase ([`ScriptFeed::alongside`]), and the script run while
/// it waits for a slot or awaits anything else. Dropping the feed drops
/// every fetch still out.
struct ScriptFeed {
    /// Per script, in document order: its label before any fetch, its
    /// Inspector kind, and its pass (0 classic or not runnable, 1 `defer`
    /// and module, 2 `async`).
    entries: Vec<(String, &'static str, u8)>,
    parser_sheets: Rc<rustkit_dom::ParserSheets>,
    slots: Rc<std::cell::RefCell<Vec<Option<FetchedScript>>>>,
    driver: Option<futures::future::LocalBoxFuture<'static, ()>>,
    prefetch: module_prefetch::ModulePrefetch,
}

impl ScriptFeed {
    /// Poll the fetches once. `true` once they are all in.
    fn poll_driver(&mut self, cx: &mut std::task::Context<'_>) -> bool {
        if let Some(driver) = self.driver.as_mut() {
            if std::future::Future::poll(driver.as_mut(), cx).is_ready() {
                self.driver = None;
            }
        }
        self.driver.is_none()
    }

    /// Script `index`, if it has arrived. A script whose fetch was lost
    /// (the driver ended without it) is reported as skipped.
    fn take(&mut self, index: usize) -> Option<FetchedScript> {
        // The borrow ends with this statement: none is held across a poll.
        let arrived = self.slots.borrow_mut()[index].take();
        if arrived.is_some() {
            return arrived;
        }
        if self.driver.is_some() {
            return None;
        }
        let (label, kind, _) = &self.entries[index];
        Some((
            label.clone(),
            0,
            Err(ScriptOutcome::Skipped("script fetch lost")),
            false,
            ScriptFetched { kind, fetch: None, arrived: None, without_detail: false },
        ))
    }

    fn arrived(&self, index: usize) -> bool {
        self.slots.borrow()[index].is_some()
    }

    /// Wait until script `index` arrives (`true`) or `tick` ends (`false`),
    /// driving every fetch meanwhile.
    async fn wait_for(&mut self, index: usize, tick: impl std::future::Future<Output = ()>) -> bool {
        let mut tick = std::pin::pin!(tick);
        std::future::poll_fn(|cx| {
            let done = self.poll_driver(cx);
            if done || self.arrived(index) {
                return std::task::Poll::Ready(true);
            }
            if std::future::Future::poll(tick.as_mut(), cx).is_ready() {
                return std::task::Poll::Ready(false);
            }
            std::task::Poll::Pending
        })
        .await
    }

    /// Await `fut`, driving the fetches alongside it, so the network does
    /// not stall while the load awaits something else.
    async fn alongside<F: std::future::Future>(&mut self, fut: F) -> F::Output {
        let mut fut = std::pin::pin!(fut);
        std::future::poll_fn(|cx| {
            self.poll_driver(cx);
            std::future::Future::poll(fut.as_mut(), cx)
        })
        .await
    }
}

/// What the Inspector's `script` record says about how a page script was
/// loaded (`inspector::ScriptEnd`).
#[derive(Debug, Clone, Copy)]
struct ScriptFetched {
    /// `parser`, `defer`, `async` or `module`.
    kind: &'static str,
    /// How long its fetch took; `None` for an inline script.
    fetch: Option<std::time::Duration>,
    /// When its body or failure arrived; `None` for an inline script.
    arrived: Option<std::time::Instant>,
    /// Its errors are reported to the page without detail
    /// (`script_error_detail`): every fetched script until its response
    /// says otherwise; never an inline one.
    without_detail: bool,
}

impl ScriptFetched {
    /// Record the end of the script `record` is about. `began`: when it
    /// started running, if it did.
    fn ended(
        &self,
        inspector: &Inspector,
        record: &ScriptRecord,
        began: Option<std::time::Instant>,
        event: Option<&'static str>,
    ) {
        if !inspector.is_active() {
            return;
        }
        let at = began.unwrap_or_else(std::time::Instant::now);
        inspector.script_ended(inspector::ScriptEnd {
            source: &record.source,
            kind: self.kind,
            outcome: &record.outcome,
            started: began.is_some(),
            bytes: record.bytes,
            queued: None,
            fetch: self.fetch,
            waited: self.arrived.map(|arrived| at.saturating_duration_since(arrived)),
            ran_ms: record.elapsed_ms,
            event,
        });
    }

    /// Record that the script labelled `source` will not run: its load was
    /// cancelled first.
    fn cancelled(&self, inspector: &Inspector, source: &str) {
        inspector.script_cancelled(source, self.kind, None);
    }
}

/// What happened to one piece of page script on the load path.
#[derive(Debug, Clone, PartialEq)]
pub enum ScriptOutcome {
    /// Ran to completion.
    Ran,
    /// Threw, with `String(error)` (`TypeError: x is not a function`).
    Threw(String),
    /// Not run, and why (`too large to run inside the script budget`).
    Skipped(&'static str),
    /// A classic `nomodule` script: not run, as module-capable browsers
    /// skip it by design.
    Nomodule,
    /// The external script could not be fetched.
    FetchFailed(FetchFailure),
    /// Not started: the page's script budget was spent.
    OverBudget,
    /// The engine itself failed here, not the page's script. Set only where
    /// the engine raises the failure: whatever page script throws is
    /// [`Threw`](Self::Threw), whatever its text says.
    EngineFailed(EngineFailure),
}

/// A failure of the engine's own (see [`ScriptOutcome::EngineFailed`]).
#[derive(Debug, Clone, PartialEq)]
pub enum EngineFailure {
    /// The JS engine panicked: its state is unknowable, and nothing more
    /// runs on the page.
    Panic,
    /// An import map the engine refused, and why.
    ImportMap(String),
}

impl std::fmt::Display for EngineFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EngineFailure::Panic => f.write_str("JS engine panic"),
            EngineFailure::ImportMap(why) => write!(f, "import map: {why}"),
        }
    }
}

/// Why an external script's fetch failed.
#[derive(Debug, Clone, PartialEq)]
pub enum FetchFailure {
    /// The server answered with this status, not 2xx (404, 410, 5xx).
    /// Chromium does not run the script either.
    Status(u16),
    /// No usable HTTP response: a network-level failure, a request the
    /// page's fetch policy refused, or a body that could not be read.
    Transport(String),
    /// A `crossorigin` script whose response the CORS check refused (the reason). Chrome 148 does not run
    /// it either, and its element hears `error` (SCRIPT-CROSSORIGIN-MODE).
    Cors(String),
}

impl std::fmt::Display for FetchFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FetchFailure::Status(status) => match http::StatusCode::from_u16(*status)
                .ok()
                .and_then(|s| s.canonical_reason())
            {
                Some(reason) => write!(f, "HTTP {status} {reason}"),
                None => write!(f, "HTTP {status}"),
            },
            FetchFailure::Transport(message) => f.write_str(message),
            FetchFailure::Cors(why) => write!(f, "CORS: {why}"),
        }
    }
}

/// One entry in a view's script log: a `<script>` element, or an exception
/// that escaped a lifecycle-event listener or timer callback.
#[derive(Debug, Clone)]
pub struct ScriptRecord {
    /// The script URL, `inline#<n>` (n = position among the page's
    /// scripts), or `event:<type>` / `timers` for async exceptions.
    pub source: String,
    /// Source length in bytes (0 when nothing was fetched or run).
    pub bytes: usize,
    /// Wall time spent running it.
    pub elapsed_ms: u64,
    pub outcome: ScriptOutcome,
}

/// Did the engine lose one of the load's scripts, where Chromium would have
/// run it: stopped or skipped at the script budget, thrown at top level, or
/// not fetched (no HTTP response), parsed or run? Errors that escaped a
/// lifecycle-event listener, a timer or a network callback (`event:*`,
/// `timers`, `network`), and an import map that failed (its module scripts
/// log their own outcome), are not a lost script. Nor is a script Chromium
/// loses too: a `nomodule` script, skipped by design, and one whose server
/// answered with an error status.
fn load_lost_a_script(log: &[ScriptRecord]) -> bool {
    log.iter().any(|record| {
        let callback = record.source.starts_with("event:")
            || matches!(record.source.as_str(), "timers" | "network" | "importmap");
        let lost_in_chromium_too = matches!(
            record.outcome,
            ScriptOutcome::Nomodule
                | ScriptOutcome::FetchFailed(FetchFailure::Status(_) | FetchFailure::Cors(_))
        );
        !callback && !lost_in_chromium_too && record.outcome != ScriptOutcome::Ran
    })
}

/// Which part of a click is moving the focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PointFocus {
    /// The press: the control under the point, else nothing is focused.
    Press,
    /// The release of a press that already moved the focus: a label's
    /// control, else the focus stays.
    Label,
    /// A click with no press before it: the control under the point or
    /// the one its label names, else nothing is focused.
    Click,
}

/// What the window shows for the element under the pointer (CH2.E4): the
/// used `cursor` keyword (`auto` resolved to `text` or `default`) and the
/// nearest `title`, the tooltip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoverFeedback {
    pub cursor: &'static str,
    pub title: Option<String>,
}

/// What a primary-button click did once the page's listeners had run.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClickOutcome {
    /// Tag of the element the click focused; `None` means focus was cleared.
    pub focused: Option<String>,
    /// The link to follow: the click hit an `<a href>` and no `click`
    /// listener called `preventDefault()`.
    pub navigate: Option<String>,
}

/// DIALOGS: what shows a page's alert, confirm or prompt
/// ([`Engine::set_dialog_handler`]). It runs on the page's thread, inside the
/// page's script, which waits for its answer: it must not call back into the
/// engine.
pub type EngineDialogHandler = Rc<dyn Fn(EngineViewId, &DialogRequest) -> DialogAnswer>;

/// Wake the window thread when an inserted script's fetch finishes.
///
/// `wake` only posts an event the loop already turns into a live pump. The
/// script runs on that turn, never inside `wake`. One slot for the process:
/// the app has one content loop. Tests leave it unset and call
/// [`Engine::pump_live`](Engine::pump_live) themselves.
pub fn set_live_wake(wake: Arc<dyn Fn() + Send + Sync>) {
    // A BroadcastChannel post wakes the loop the same way: the receiving
    // pages' timer turns deliver it.
    rustkit_bindings::set_broadcast_wake(wake.clone());
    script_net::set_live_wake(wake);
}

/// What one turn of the live loop did for a view (see [`Engine::pump_live`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LivePump {
    /// Timer callbacks that ran.
    pub timers_ran: u32,
    /// Script network requests and module fetches that were answered.
    pub requests: usize,
    /// Script network requests and script-added images that are out. While
    /// there are any, the loop has to keep turning: nothing else wakes it
    /// when one comes. An inserted script's fetch is not counted here. Its
    /// completion wakes the loop, and the next turn runs the script.
    pub in_flight: usize,
    /// The page was laid out again: a callback wrote to the DOM, or an image
    /// it added arrived.
    pub relaid_out: bool,
    /// The turn stopped between timer callbacks because a frame was due
    /// (~16 ms of wall time). Timers still due run on the next turn, and
    /// [`Self::next_timer_ms`] is 0 so that turn is not delayed.
    pub yielded_for_frame: bool,
    /// Milliseconds until the page's next timer is due. `None`: it has none,
    /// and the loop can sleep until the next input.
    pub next_timer_ms: Option<u64>,
    /// LINKS-SLOW: the same wait in whole microseconds, rounded up, when this turn's own timers
    /// set it (`None` otherwise): a timer set in a real turn is due at a fraction of a
    /// millisecond, and the content loop aims its wake at that instant.
    pub next_timer_exact_us: Option<u64>,
}

/// The bindings of view `id`'s document (the drain's `parent_of`, outside it).
fn parent_of_view(engine: &Engine, id: EngineViewId) -> Option<&DomBindings> {
    engine.views.get(&id).and_then(|v| v.doc.live_bindings())
}

/// How many frames deep a page may nest (JETSTREAM-IFRAME-SYNC phase 2a: a
/// frame's own frames are browsing contexts, so a chain must stop). JetStream
/// needs 2, Speedometer 1. A stated deviation from Chrome, which caps the
/// number of frames instead.
pub(crate) const MAX_FRAME_DEPTH: usize = 16;

/// What a frame's response becomes, by its MIME type (IFR-CT), as Chrome
/// for Testing 148 renders a same-origin frame's response: only HTML types
/// are parsed as markup; text and JSON become a text document, an image an
/// image document, and anything else is downloaded (no document).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FrameDocumentKind {
    Html,
    Text,
    Json,
    Image,
    Download,
}

impl FrameDocumentKind {
    /// From the response's MIME essence (`type/subtype`, lowercased).
    fn of(essence: Option<&str>) -> Self {
        let Some(essence) = essence else {
            // No type: sniffed as HTML, as a page with none is.
            return Self::Html;
        };
        let (top, sub) = essence.split_once('/').unwrap_or((essence, ""));
        match (top, sub) {
            ("text", "html") | ("application", "xhtml+xml") => Self::Html,
            ("application", "json") => Self::Json,
            (_, sub) if sub.ends_with("+json") => Self::Json,
            ("text", _) => Self::Text,
            ("application", "javascript" | "ecmascript" | "x-javascript") => Self::Text,
            // An SVG image is shown as an image here (Chrome renders it as
            // an SVG document; a stated deviation).
            ("image", _) => Self::Image,
            _ => Self::Download,
        }
    }

    /// The markup the frame's document is parsed from.
    fn markup(self, body: String, url: &Url) -> String {
        fn escape(text: &str) -> String {
            text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
        }
        match self {
            Self::Html | Self::Download => body,
            Self::Text => format!(
                "<html><head></head><body><pre style=\"word-wrap: break-word; white-space: pre-wrap;\">{}</pre></body></html>",
                escape(&body)
            ),
            Self::Json => format!(
                "<html><head></head><body><pre>{}</pre><div class=\"json-formatter-container\"></div></body></html>",
                escape(&body)
            ),
            Self::Image => {
                let name = url.path_segments().and_then(|mut s| s.next_back()).unwrap_or("").to_string();
                let src = escape(url.as_str()).replace('"', "&quot;");
                format!(
                    "<html><head><title>{}</title></head><body><img style=\"display: block;-webkit-user-select: none;\" src=\"{src}\"></body></html>",
                    escape(&name)
                )
            }
        }
    }
}

/// Fold a later turn of the frames into what the frames' turns so far
/// said: its next timer is the one that stands (the earlier answer's has
/// run or moved), the rest add up.
fn merge_live(into: &mut LivePump, later: LivePump) {
    into.timers_ran += later.timers_ran;
    into.requests += later.requests;
    into.in_flight = later.in_flight;
    into.relaid_out |= later.relaid_out;
    into.yielded_for_frame |= later.yielded_for_frame;
    into.next_timer_ms = later.next_timer_ms;
}

/// How far [`Engine::load_url_yielding`] got before it returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadYield {
    /// `window` `load` has fired and `PageLoaded` was sent.
    Complete,
    /// `DOMContentLoaded` has fired. `readyState` is `interactive`.
    /// Inserted scripts are still arriving; live turns finish the load.
    Yielded,
}

/// The one line that says a script was stopped by the execution deadline
/// (`EngineConfig::interrupt_scripts_at_budget`): which script, how long it
/// had run, and how long it ran on past the budget before the host call
/// that ended it. The window is frozen for all of `elapsed_ms`.
fn log_script_stopped(source: &str, elapsed_ms: u64, late: Option<std::time::Duration>) {
    // What it was stopped at (#1612): the live stop (30 s in the app), the
    // 50 ms grace (a load that already paid its stop, or a spent budget with
    // no stop), or the script budget (no live stop configured).
    let kind = SCRIPT_JS.with(|js| js.stop_kind.get());
    warn!(
        %source,
        elapsed_ms,
        late_ms = late.map(|late| late.as_millis() as u64).unwrap_or(0),
        "Script stopped at the {kind}"
    );
}

thread_local! {
    /// This thread's stamp for the watchdog (`rustkit_js::Watchdog`): which
    /// turn of script it is running and since when. One per thread because
    /// a thread runs one turn at a time, whichever engine or view it is for.
    static SCRIPT_STAMP: Arc<rustkit_js::ThreadStamp> = rustkit_js::Watchdog::shared().thread_stamp();
}

/// The viewport and DPR an image source is selected for (E54b); a free function so a caller
/// holding a view borrow can use it.
fn image_env_of(config: &EngineConfig, viewport: Option<(f32, f32)>) -> image_source::Env {
    let (w, h) = viewport.unwrap_or((800.0, 600.0));
    image_source::Env { viewport_w: w, viewport_h: h, dpr: config.device_pixel_ratio.max(0.1) }
}

/// Opens a turn of script on `bindings` for the watchdog, which stops it
/// past `budget` wherever it is, host call or not (threads plan M1).
fn begin_script_turn(bindings: &DomBindings, budget: std::time::Duration) {
    SCRIPT_STAMP.with(|stamp| bindings.begin_turn(stamp, budget));
}

/// Closes what [`begin_script_turn`] opened.
fn end_script_turn(bindings: &DomBindings) {
    SCRIPT_STAMP.with(|stamp| bindings.end_turn(stamp));
}

/// How many jobs one microtask drain may run before the executor refuses more (H19c).
///
/// The cap exists so a runaway promise recursion cannot hang the page. It is 100 000 always, and
/// the loop limit only WHILE A WATCHDOG TURN IS OPEN (`armed_microtask_job_cap`): the budget
/// interrupt, which Boa reads at every call microtask jobs included, is what bounds the time of an
/// endless chain (measured: ~8.6k jobs in a 400 ms budget), and it only runs inside an armed turn.
/// An evaluation outside one has no deadline, so it keeps the 100 000 cap (Prometheus R1 on
/// #1031). `Engine::execute_script` is no longer such an evaluation: it arms a live turn (JS1), so
/// a promise chain there is bounded by the live-turn time budget, and with the 1G default loop
/// limit by nothing else. What still runs unarmed is what goes straight to the bindings
/// (turn 0, bookkeeping).
fn microtask_job_cap(config: &EngineConfig) -> u64 {
    config.script_loop_iteration_limit.min(100_000)
}

/// The cap while a turn is armed: the loop limit when the engine arms turns at all
/// (`interrupt_scripts_at_budget`), else no raise (0).
fn armed_microtask_job_cap(config: &EngineConfig) -> u64 {
    if config.interrupt_scripts_at_budget {
        config.script_loop_iteration_limit
    } else {
        0
    }
}

/// Where a live script is stopped: `EngineConfig::live_script_stop_ms`, never
/// below the turn's allowance, or the allowance when it is not set.
fn live_stop_ms(config: &EngineConfig) -> u64 {
    config
        .live_script_stop_ms
        .map_or(config.live_turn_budget_ms, |stop| stop.max(config.live_turn_budget_ms))
}

/// Where one execution of a load's script is stopped (load budget fix B, owner 2026-12-02): the
/// live stop, never below the load budget. The load budget then only decides whether the next
/// execution starts (`script_js_exhausted`), as a live turn's allowance does; a script, callback or
/// microtask drain that has started runs to its end or to the stop. Develop stopped it at what was
/// left of the budget, so an async function resumed with a millisecond left was stopped past its
/// own `try`/`catch` and rejected for good ("async function was interrupted", #2358). `None`
/// without `live_script_stop_ms` (the engine's default): the stop is what is left, as before.
///
/// The worst a load can then take in script is its budget plus one live stop: once an execution
/// of the load is ended by force, the load's later executions get `STOP_GRACE` (`LOAD_STOPPED`).
/// In the app that is 15 s + 30 s, plus 50 ms for each lifecycle step after the stop.
fn load_stop(config: &EngineConfig) -> Option<std::time::Duration> {
    config
        .live_script_stop_ms
        .map(|stop| std::time::Duration::from_millis(stop.max(config.script_budget_ms)))
}

/// Starts the live stop ([`live_stop_ms`]) for the script about to run on
/// `bindings` (an input event's listeners), and returns when it started.
/// `None` when scripts are not interrupted (the board).
///
/// The budget is kept twice: by the deadline, which refuses host calls
/// past it, and by the watchdog thread, which sets the view's interrupt
/// word and so also stops script that never calls the host.
fn arm_live_turn(config: &EngineConfig, bindings: &DomBindings) -> Option<std::time::Instant> {
    if !config.interrupt_scripts_at_budget {
        return None;
    }
    let now = std::time::Instant::now();
    let budget = std::time::Duration::from_millis(live_stop_ms(config));
    bindings.set_execution_deadline(Some(now + budget));
    begin_script_turn(bindings, budget);
    Some(now)
}

/// Ends what [`arm_live_turn`] started: lifts the deadline, so the page's
/// later script runs, and returns the record of the script it stopped, if
/// it stopped one. The page's console gets a line too: the stopped script
/// cannot catch the stop, so without it nothing the page's author can read
/// says why a callback ended part-way.
fn end_live_turn(
    config: &EngineConfig,
    armed: Option<std::time::Instant>,
    bindings: &DomBindings,
    source: &str,
) -> Option<ScriptRecord> {
    let started = armed?;
    // Read before the turn ends: the interrupt word stops only its turn.
    let hit = bindings.take_deadline_hit();
    let late = bindings.take_deadline_overrun();
    bindings.set_execution_deadline(None);
    end_script_turn(bindings);
    if !hit {
        return None;
    }
    let elapsed_ms = started.elapsed().as_millis() as u64;
    Some(record_stopped_script(
        config, bindings, source, elapsed_ms, late,
    ))
}

/// The log line and the page's console note for a script the budget
/// stopped, and the record of it.
fn record_stopped_script(
    config: &EngineConfig,
    bindings: &DomBindings,
    source: &str,
    elapsed_ms: u64,
    late: Option<std::time::Duration>,
) -> ScriptRecord {
    log_script_stopped(source, elapsed_ms, late);
    // `console.warn` may be the page's own function by now, so it gets a
    // limit as well. The note is its own execution: the budget it reports
    // is the one the stopped script ran past.
    let limit_ms = if source.starts_with("event:") || source == "timers" || source == "network" {
        live_stop_ms(config)
    } else {
        config.script_budget_ms
    };
    let note = format!("Script stopped: it ran past {limit_ms} ms ({source})");
    bindings.set_execution_deadline(Some(std::time::Instant::now() + STOP_NOTE_BUDGET));
    begin_script_turn(bindings, STOP_NOTE_BUDGET);
    let _ = bindings.evaluate(&format!("console.warn({})", serde_json::Value::String(note)));
    end_script_turn(bindings);
    bindings.set_execution_deadline(None);
    ScriptRecord {
        source: source.to_string(),
        bytes: 0,
        elapsed_ms,
        outcome: ScriptOutcome::OverBudget,
    }
}

/// JavaScript execution charged against the script budget of one load, or
/// of one live turn. Network waits are not charged, and they are not run
/// with a turn armed: the watchdog is armed once per execution (a script,
/// a callback, a microtask drain) and disarmed before the next await.
struct ScriptJs {
    limit_us: std::cell::Cell<u64>,
    /// Where one execution is stopped, from its own start, when it is not
    /// the allowance left (`EngineConfig::live_script_stop_ms`); 0: the
    /// allowance left, as a load's budget is.
    stop_us: std::cell::Cell<u64>,
    spent_us: std::cell::Cell<u64>,
    interrupt: std::cell::Cell<bool>,
    /// Non-zero while an execution is on the stack. A nested one joins it.
    depth: std::cell::Cell<u32>,
    stopped: std::cell::Cell<bool>,
    /// How long the execution that was stopped had run.
    stopped_us: std::cell::Cell<u64>,
    /// How far that execution ran past its allowance.
    overrun: std::cell::RefCell<Option<std::time::Duration>>,
    /// Monotonic start of the open execution; 0 when none is open.
    exec_started_us: std::cell::Cell<u64>,
    /// CAPTURE-SCRIPT-BUDGET: nanoseconds one unit of JavaScript work is charged as; 0 charges
    /// wall-clock time (`EngineConfig::script_budget_unit_ns`).
    unit_ns: std::cell::Cell<u64>,
    /// With `unit_ns`: real time the executions have taken, and the backstop it may reach.
    wall_spent_us: std::cell::Cell<u64>,
    wall_limit_us: std::cell::Cell<u64>,
    /// With `unit_ns`: units charged per element a forced layout lays out
    /// (`EngineConfig::script_budget_layout_units_per_element`).
    layout_units: std::cell::Cell<u64>,
    /// The view whose load this install is (`install_load_script_js`); 0 for
    /// a live turn's. Keys `LOAD_STOPPED`.
    load_view: std::cell::Cell<u64>,
    /// What the open execution is stopped at, for its log line
    /// (`log_script_stopped`): "script budget", "live stop" or "stop grace".
    stop_kind: std::cell::Cell<&'static str>,
}

thread_local! {
    static SCRIPT_JS: ScriptJs = const { ScriptJs {
        limit_us: std::cell::Cell::new(0),
        stop_us: std::cell::Cell::new(0),
        spent_us: std::cell::Cell::new(0),
        interrupt: std::cell::Cell::new(false),
        depth: std::cell::Cell::new(0),
        stopped: std::cell::Cell::new(false),
        stopped_us: std::cell::Cell::new(0),
        overrun: std::cell::RefCell::new(None),
        exec_started_us: std::cell::Cell::new(0),
        unit_ns: std::cell::Cell::new(0),
        wall_spent_us: std::cell::Cell::new(0),
        wall_limit_us: std::cell::Cell::new(0),
        layout_units: std::cell::Cell::new(0),
        load_view: std::cell::Cell::new(0),
        stop_kind: std::cell::Cell::new("script budget"),
    }};
    /// The views on this thread whose current load has had an execution
    /// ended by force: the watchdog's stop, the host deadline, or the loop
    /// or recursion limit. Kept across the load's installs (the page-script
    /// phase, then a yielding load's tail) and cleared when the view's next
    /// load starts or the view goes: the live stop is paid once per load, and
    /// every later execution of it gets `STOP_GRACE`. By view, not by thread:
    /// engines can share the window thread, and one engine holds several
    /// views (#1612 R1).
    static LOAD_STOPPED: std::cell::RefCell<std::collections::HashSet<u64>> =
        std::cell::RefCell::new(std::collections::HashSet::new());
    /// Elements laid out by layouts script forced on this thread so far (wrapping; take the
    /// difference of two readings): what `ScriptJs::layout_units` charges.
    static FORCED_LAYOUT_ELEMENTS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The default of `EngineConfig::script_budget_layout_units_per_element`: 160, 80 us an element
/// at parity-capture's 0.5 us a unit. Chosen on squarespace's offline replay with a pinned clock
/// (Windows, 2026-11-29): at 160 its load stops where the wall-clock budget stopped it (256 timer
/// callbacks and 9 relayouts, as `develop`); at 0, 10 and 40 it runs on (406, 392, 358 callbacks).
pub const SCRIPT_LAYOUT_UNITS_PER_ELEMENT: u64 = 160;

/// Elements laid out by layouts script forced on the calling thread so far (wrapping; take the
/// difference of two readings), charged with the units of JavaScript (CAPTURE-SCRIPT-BUDGET).
pub fn forced_layout_elements() -> u64 {
    FORCED_LAYOUT_ELEMENTS.with(std::cell::Cell::get)
}

/// Charges JavaScript against `limit` until dropped. One load or one live
/// turn installs one; executions inside it share what is left. `stop`, when
/// given, is where each execution is stopped instead of at what is left of
/// `limit` (a live turn with `EngineConfig::live_script_stop_ms`): `limit`
/// then only decides whether another execution starts.
struct ScriptJsInstall;

fn install_script_js(limit: std::time::Duration, stop: Option<std::time::Duration>, interrupt: bool) -> ScriptJsInstall {
    SCRIPT_JS.with(|js| {
        js.limit_us
            .set(limit.as_micros().min(u64::MAX as u128) as u64);
        js.stop_us
            .set(stop.map_or(0, |stop| stop.as_micros().clamp(1, u64::MAX as u128) as u64));
        js.spent_us.set(0);
        js.interrupt.set(interrupt);
        js.depth.set(0);
        js.stopped.set(false);
        js.stopped_us.set(0);
        *js.overrun.borrow_mut() = None;
        js.unit_ns.set(0);
        js.wall_spent_us.set(0);
        js.wall_limit_us.set(0);
        js.layout_units.set(0);
        js.load_view.set(0);
    });
    script_net::clear_parked_deliveries();
    ScriptJsInstall
}

/// [`install_script_js`] for one of `view`'s load phases: the load budget,
/// each execution stopped at [`load_stop`]. `fresh` when the load starts here
/// (its page scripts), not when it goes on (a yielding load's tail): a fresh
/// load forgets that the view's previous one had an execution stopped.
fn install_load_script_js(
    config: &EngineConfig,
    budget: std::time::Duration,
    view: EngineViewId,
    fresh: bool,
) -> ScriptJsInstall {
    let install = install_script_js(budget, load_stop(config), config.interrupt_scripts_at_budget);
    SCRIPT_JS.with(|js| js.load_view.set(view.0));
    if fresh {
        forget_load_stop(view);
    }
    install
}

/// A lifecycle step of a yielded load tail (`event:load`, `timers`) ended in the error `message`: its
/// script-log record.
fn log_step_threw(log: &mut Vec<ScriptRecord>, inspector: &Inspector, source: &str, elapsed_ms: u64, message: String) {
    // Through `log_script`, as the blocking load's steps go: a limit or the job cap that ended the step
    // is the load's one stop.
    inspector_glue::log_script(
        log,
        inspector,
        ScriptRecord { source: source.into(), bytes: 0, elapsed_ms, outcome: ScriptOutcome::Threw(message) },
    );
}

/// `view`'s load has had no forced end (a fresh load, or the view is gone).
fn forget_load_stop(view: EngineViewId) {
    LOAD_STOPPED.with(|stopped| stopped.borrow_mut().remove(&view.0));
}

/// An execution of the open load install was ended by force: its view's load
/// has paid its one stop. Called for the watchdog's stop and, from
/// `inspector_glue::log_script`, for the loop or recursion limit and the
/// microtask job cap. No-op outside a load.
pub(crate) fn note_load_forced_end() {
    let view = SCRIPT_JS.with(|js| js.load_view.get());
    if view != 0 {
        LOAD_STOPPED.with(|stopped| stopped.borrow_mut().insert(view));
    }
}

/// Units of JavaScript work run on the calling thread so far (wrapping; take the difference of two
/// readings): the unit `EngineConfig::script_budget_unit_ns` charges (CAPTURE-SCRIPT-BUDGET).
pub fn js_work_units() -> u64 {
    rustkit_js::work_units()
}

/// P4 work counters: bytecode ops run on the calling thread so far (wrapping; take the difference
/// of two readings), with `RUSTKIT_WORK_COUNTERS=1` in the environment; `None` with it off.
pub fn js_bytecode_ops() -> Option<u64> {
    rustkit_js::bytecode_ops()
}

/// CAPTURE-SCRIPT-BUDGET: the load budget just installed is charged in units of JavaScript work, as
/// `config` asks (`EngineConfig::script_budget_unit_ns`); without it it stays wall-clock time. With
/// the watchdog on as well, the watchdog stops an execution at its real-time stop, and the units
/// decide whether the next one starts (REPLAY-INTERRUPT-DEFAULT).
fn charge_load_script_js_in_work(config: &EngineConfig) {
    let Some(unit_ns) = config.script_budget_unit_ns.filter(|ns| *ns > 0) else { return };
    SCRIPT_JS.with(|js| {
        js.unit_ns.set(unit_ns);
        js.wall_limit_us.set(config.script_budget_wall_backstop_ms.saturating_mul(1000).max(1));
        js.layout_units.set(config.script_budget_layout_units_per_element);
    });
}

impl Drop for ScriptJsInstall {
    fn drop(&mut self) {
        SCRIPT_JS.with(|js| {
            js.limit_us.set(0);
            js.stop_us.set(0);
            js.unit_ns.set(0);
            js.layout_units.set(0);
            js.load_view.set(0);
        });
    }
}

/// The installed budget is used up, so another execution must not start.
fn script_js_exhausted() -> bool {
    SCRIPT_JS.with(script_js_exhausted_in)
}

fn script_js_exhausted_in(js: &ScriptJs) -> bool {
    let limit = js.limit_us.get();
    limit > 0
        && (js.spent_us.get() >= limit
            || (js.unit_ns.get() > 0 && js.wall_spent_us.get() >= js.wall_limit_us.get()))
}

/// Whether an execution since install was stopped by the budget.
fn script_js_stopped() -> bool {
    SCRIPT_JS.with(|js| js.stopped.get())
}

/// How long the stopped execution had run, and how far past its allowance.
fn take_script_js_overrun() -> Option<std::time::Duration> {
    SCRIPT_JS.with(|js| js.overrun.borrow_mut().take())
}

/// Milliseconds the stopped execution had run.
fn script_js_stopped_ms() -> u64 {
    SCRIPT_JS.with(|js| js.stopped_us.get() / 1000)
}

/// A test's way to make a stylesheet link listener's turn panic: the
/// engine has no panic a page can cause on purpose, and #1661's hazard 1
/// (links left marked fired with no event) only shows after one.
#[cfg(test)]
#[path = "tests/link_event_tests_hook.rs"]
pub(crate) mod link_event_tests_hook;

/// A test's way to make a live turn's timers panic: a timer slice that panics before it runs anything,
/// so the timers it held are still due on the next turn (LIVE-TURN-PANIC-RETIRE).
#[cfg(test)]
#[path = "tests/timer_turn_tests_hook.rs"]
pub(crate) mod timer_turn_tests_hook;

/// Run `body` as one script execution. With no budget installed, `body`
/// just runs. The watchdog, when interruption is on, is armed for this
/// call and disarmed before it returns, including when `body` panics.
fn with_script_js<R>(bindings: &DomBindings, body: impl FnOnce() -> R) -> (R, bool) {
    let _turn = wgate::script_turn();
    let (active, nested) = SCRIPT_JS.with(|js| (js.limit_us.get() > 0, js.depth.get() > 0));
    if !active || nested {
        return (body(), false);
    }
    let interrupt = SCRIPT_JS.with(|js| js.interrupt.get());
    let allowance = SCRIPT_JS.with(|js| {
        std::time::Duration::from_micros(js.limit_us.get().saturating_sub(js.spent_us.get()))
    });
    SCRIPT_JS.with(|js| {
        js.depth.set(1);
        js.exec_started_us.set(rustkit_js::mono_us());
    });
    let started = std::time::Instant::now();
    // SYNC-XHR: a synchronous request's network wait inside this execution is not script time.
    let outside_before = rustkit_js::outside_script_us();
    let units_before = rustkit_js::work_units();
    let elements_before = forced_layout_elements();
    // A spent budget stops JavaScript; it never takes the watchdog away.
    // A lifecycle step (`DOMContentLoaded`, `load`, the load's timers) and
    // a module supplied late still run once the budget is gone, and a
    // listener that spins in one of them used to run with no deadline and
    // no turn, holding the window's thread for good (a CNN load; #720 R1).
    // It gets the stop grace: a deadline of now would have resumed a
    // pending async function under an immediate stop, which Boa reports as
    // "async function was interrupted". Deliveries that would land in a
    // turn this short are parked instead (`script_js_resume_would_be_stopped`).
    let (allowance, kind) = if allowance.is_zero() {
        (rustkit_js::control::STOP_GRACE, "stop grace")
    } else {
        (allowance, "script budget")
    };
    // With a stop of its own (a live turn, owner 2026-11-21) the execution
    // runs to that, whatever is left of the allowance: the allowance only
    // decides whether the next one starts (`script_js_exhausted`).
    // A load pays the live stop once (#1612 R1): after one of its
    // executions was stopped, the rest (its later lifecycle steps) get the
    // grace, or a page with N spinning listeners would hold its load N stops.
    let load_stopped = SCRIPT_JS.with(|js| js.load_view.get());
    let load_stopped = load_stopped != 0 && LOAD_STOPPED.with(|stopped| stopped.borrow().contains(&load_stopped));
    let (allowance, kind) = match (SCRIPT_JS.with(|js| js.stop_us.get()), load_stopped) {
        (0, _) => (allowance, kind),
        (_, true) => (rustkit_js::control::STOP_GRACE, "stop grace"),
        (stop, false) => (std::time::Duration::from_micros(stop), "live stop"),
    };
    SCRIPT_JS.with(|js| js.stop_kind.set(kind));
    if interrupt {
        bindings.set_execution_deadline(Some(std::time::Instant::now() + allowance));
        begin_script_turn(bindings, allowance);
    }
    let mut armed = ArmedExecution {
        bindings,
        interrupt,
        open: true,
    };
    let result = body();
    let stopped = armed.finish();
    let elapsed_us = (started.elapsed().as_micros() as u64)
        .saturating_sub(rustkit_js::outside_script_us().wrapping_sub(outside_before));
    if stopped {
        wgate::script_stopped();
        note_load_forced_end();
    }
    SCRIPT_JS.with(|js| {
        if stopped {
            js.stopped.set(true);
            js.spent_us.set(js.limit_us.get());
            js.stopped_us.set(elapsed_us);
        } else {
            // Read before this execution is charged (its real time included).
            let was_spent = script_js_exhausted_in(js);
            // In units of work when the load asks for it (CAPTURE-SCRIPT-BUDGET), with the real
            // time kept for the backstop; otherwise in real time.
            let unit_ns = js.unit_ns.get();
            let charged = if unit_ns > 0 {
                // The layouts the execution forced count with its JavaScript, by the elements
                // they laid out.
                let laid = forced_layout_elements().wrapping_sub(elements_before);
                let units = rustkit_js::work_units()
                    .wrapping_sub(units_before)
                    .saturating_add(laid.saturating_mul(js.layout_units.get()));
                js.wall_spent_us.set(js.wall_spent_us.get().saturating_add(elapsed_us));
                let charge = units.saturating_mul(unit_ns) / 1000;
                // FLIGHT-RECORDER: what this execution was charged, and the budget after it.
                let after = js.spent_us.get().saturating_add(charge).min(js.limit_us.get());
                rustkit_flight::fr_event!(WorkCharged, units, after);
                charge
            } else {
                elapsed_us
            };
            let spent = js.spent_us.get().saturating_add(charged);
            js.spent_us.set(spent.min(js.limit_us.get()));
            // FLIGHT-RECORDER: a budget counted in units of work stops no script mid-run; the
            // execution that spends it is where the load's scripts stop (the next are skipped).
            if js.unit_ns.get() > 0 && !was_spent && script_js_exhausted_in(js) {
                let limit = if js.spent_us.get() >= js.limit_us.get() {
                    "work units"
                } else {
                    "wall backstop"
                };
                let units = rustkit_js::work_units();
                rustkit_flight::fr_event!(BudgetStop, units, js.spent_us.get(), limit);
            }
        }
    });
    (result, stopped)
}

/// Closes the turn [`with_script_js`] opened, on the normal path and on a
/// panic (a panic must not leave the watchdog believing the turn is still
/// running).
struct ArmedExecution<'a> {
    bindings: &'a DomBindings,
    interrupt: bool,
    open: bool,
}

impl ArmedExecution<'_> {
    /// Ends the turn. Whether this execution was stopped.
    fn finish(&mut self) -> bool {
        self.open = false;
        if !self.interrupt {
            SCRIPT_JS.with(|js| {
                js.depth.set(0);
                js.exec_started_us.set(0);
            });
            return false;
        }
        let hit = self.bindings.take_deadline_hit();
        // Read before the deadline is lifted: clearing it forgets the overrun.
        let late = self.bindings.take_deadline_overrun();
        self.bindings.set_execution_deadline(None);
        end_script_turn(self.bindings);
        SCRIPT_JS.with(|js| {
            js.depth.set(0);
            js.exec_started_us.set(0);
            if hit {
                *js.overrun.borrow_mut() = late;
            }
        });
        hit
    }
}

impl Drop for ArmedExecution<'_> {
    fn drop(&mut self) {
        if !self.open {
            return;
        }
        if self.interrupt {
            self.bindings.set_execution_deadline(None);
            end_script_turn(self.bindings);
        }
        SCRIPT_JS.with(|js| {
            js.depth.set(0);
            js.exec_started_us.set(0);
        });
    }
}

/// `exec_us` is JavaScript time charged to the open load, including the
/// execution in progress. `budget_us` is that load's allowance. Both are
/// zero when no budget is installed.
pub(crate) fn script_budget_attribution() -> String {
    SCRIPT_JS.with(|js| {
        let spent = js.spent_us.get();
        let started = js.exec_started_us.get();
        let current = if started == 0 {
            0
        } else {
            rustkit_js::mono_us().saturating_sub(started)
        };
        format!(
            "exec_us={} budget_us={}",
            spent.saturating_add(current),
            js.limit_us.get()
        )
    })
}

/// The budget is installed and too little of it is left to resume an async
/// function. A turn that short is stopped by the watchdog before the
/// function's body runs, which rejects it with "async function was
/// interrupted". The answer waits for a later turn.
///
/// With a stop installed (a live turn, or a load with `live_script_stop_ms`)
/// the delivery would run to that stop, so the park is more careful than it
/// needs to be there. It is kept: a parked delivery only waits for the next
/// turn, and dropping the park would change live turns as well (#1612 R1).
fn script_js_resume_would_be_stopped() -> bool {
    SCRIPT_JS.with(|js| {
        let limit = js.limit_us.get();
        if limit == 0 || !js.interrupt.get() {
            return false;
        }
        let remaining = limit.saturating_sub(js.spent_us.get());
        remaining < rustkit_js::control::STOP_GRACE.as_micros() as u64
    })
}

#[cfg(test)]
fn test_leave_script_budget(remaining: std::time::Duration) {
    SCRIPT_JS.with(|js| {
        let limit = js.limit_us.get();
        let remain = remaining.as_micros().min(u128::from(limit)) as u64;
        js.spent_us.set(limit.saturating_sub(remain));
        js.stopped.set(false);
    });
}

/// Classify a `<script>` element. `None` for data blocks
/// (`application/ld+json`, `text/template`, ...), which are not scripts.
fn script_timing(node: &Node) -> Option<Result<ScriptTiming, ScriptOutcome>> {
    let script_type = node
        .get_attribute("type")
        .map(|t| t.trim().to_ascii_lowercase())
        .unwrap_or_default();
    // A trailing parameter (`text/javascript; charset=utf-8`) doesn't
    // change the essence.
    let essence = script_type.split(';').next().unwrap_or("").trim();
    match essence {
        "" | "text/javascript" | "application/javascript" | "application/x-javascript"
        | "text/ecmascript" | "application/ecmascript" | "text/jscript" => {}
        "module" => {}
        _ => return None,
    }
    let module = essence == "module";
    // `nomodule` scripts are skipped, as Chrome skips them. They are the
    // legacy half of a module/nomodule pair: in practice polyfill bundles
    // (Next.js ships ~110 KB of them) that a modern engine does not need,
    // and one of them never returns under Boa (yahoo, weather.com). The
    // attribute is meaningless on a module script.
    if !module && node.get_attribute("nomodule").is_some() {
        return Some(Err(ScriptOutcome::Nomodule));
    }
    let external = node.get_attribute("src").is_some();
    Some(Ok(if external && node.get_attribute("async").is_some() {
        ScriptTiming::Async
    } else if external && node.get_attribute("defer").is_some() {
        ScriptTiming::Defer
    } else if module {
        // A module script, inline or external, runs after the document is
        // parsed, in document order with the `defer` scripts.
        ScriptTiming::Defer
    } else {
        ScriptTiming::Classic
    }))
}

/// Whether a `<script>` element is `type=module`.
fn is_module_script(node: &Node) -> bool {
    node.get_attribute("type")
        .map(|t| t.split(';').next().unwrap_or("").trim().eq_ignore_ascii_case("module"))
        .unwrap_or(false)
}

impl EngineConfig {
    /// Create a configuration for parity testing (animations disabled).
    pub fn for_parity_testing() -> Self {
        Self {
            disable_animations: true,
            deterministic_page_clock: true,
            grid_frame_stamps: true,
            ..Default::default()
        }
    }
}

/// `RUSTKIT_CASCADE_TIMING=1` logs a "Cascade timing" line per layout build
/// (the cascade-speed trench's instrument). Read once; off by default.
fn cascade_timing_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("RUSTKIT_CASCADE_TIMING").is_some_and(|v| v != "0"))
}

/// css-text §4.1 "document white space": the characters that collapse under
/// `white-space: normal`. NOT `char::is_whitespace` — that also says yes to
/// U+00A0 NO-BREAK SPACE, a rendered, non-collapsible character.
fn is_document_white_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c')
}

/// The pieces of a `font` shorthand value, as longhand-ready strings.
#[derive(Debug, PartialEq)]
struct FontShorthand {
    /// Tokens before the size: style / variant / weight / stretch keywords.
    prefix: Vec<String>,
    /// The size, as a length string (`20px`, `1.5em`; keywords mapped to px).
    size: String,
    /// The `/line-height` part, if given.
    line_height: Option<String>,
    /// Everything after the size, verbatim: the family list.
    family: String,
}

/// Split a `font` shorthand into its longhands. `None` for the system-font
/// keywords (caption, menu, ...) and for values with no size or no family —
/// an invalid shorthand must not partially apply.
fn split_font_shorthand(value: &str) -> Option<FontShorthand> {
    let value = value.trim();
    if matches!(
        value.to_ascii_lowercase().as_str(),
        "caption" | "icon" | "menu" | "message-box" | "small-caption" | "status-bar"
    ) {
        return None;
    }
    let tokens: Vec<&str> = value.split_whitespace().collect();
    // The size is the first token that is a length, a size keyword, or a
    // `size/line-height` pair. Everything before is prefix, after is family.
    let size_keyword = |t: &str| -> Option<&'static str> {
        Some(match t {
            "xx-small" => "9px",
            "x-small" => "10px",
            "small" => "13px",
            "medium" => "16px",
            "large" => "18px",
            "x-large" => "24px",
            "xx-large" => "32px",
            "xxx-large" => "48px",
            _ => return None,
        })
    };
    // A bare number is a weight (`font: 300 30px serif`), never a size:
    // font-size takes no unitless value but `0`.
    let is_length = |t: &str| {
        t.starts_with(|c: char| c.is_ascii_digit() || c == '.')
            && (t == "0" || t.parse::<f32>().is_err())
            && parse_length(t).is_some()
    };
    let idx = tokens.iter().position(|t| {
        let (size, _) = t.split_once('/').unwrap_or((t, ""));
        let lower = size.to_ascii_lowercase();
        size_keyword(&lower).is_some() || is_length(size)
    })?;
    let (size_part, lh_part) = match tokens[idx].split_once('/') {
        Some((s, lh)) => (s, Some(lh)),
        None => (tokens[idx], None),
    };
    let lower = size_part.to_ascii_lowercase();
    let size = size_keyword(&lower)
        .map(str::to_string)
        .unwrap_or_else(|| size_part.to_string());
    // `20px / 1.5` with spaces around the slash also occurs in the wild.
    let mut rest = idx + 1;
    let mut line_height = lh_part.filter(|s| !s.is_empty()).map(str::to_string);
    if line_height.is_none() && lh_part == Some("") && rest < tokens.len() {
        line_height = Some(tokens[rest].to_string());
        rest += 1;
    } else if line_height.is_none() && tokens.get(rest) == Some(&"/") {
        line_height = tokens.get(rest + 1).map(|s| s.to_string());
        rest += 2;
    }
    let family = tokens.get(rest..)?.join(" ");
    if family.is_empty() {
        return None;
    }
    // Every token before the size is a style, variant, weight or stretch
    // keyword; anything else makes the shorthand invalid, so it is dropped
    // rather than resetting style, weight and line-height.
    // An angle is only an `oblique <angle>` argument, in any angle unit.
    let is_angle = |t: &str| {
        ["deg", "grad", "rad", "turn"]
            .iter()
            .find_map(|unit| t.strip_suffix(unit))
            .is_some_and(|n| n.parse::<f32>().is_ok())
    };
    let prefix_ok = tokens[..idx].iter().enumerate().all(|(i, t)| {
        let t = t.to_ascii_lowercase();
        let after_oblique = i > 0 && tokens[i - 1].eq_ignore_ascii_case("oblique");
        matches!(
            t.as_str(),
            "normal"
                | "italic"
                | "oblique"
                | "small-caps"
                | "bold"
                | "bolder"
                | "lighter"
                | "ultra-condensed"
                | "extra-condensed"
                | "condensed"
                | "semi-condensed"
                | "semi-expanded"
                | "expanded"
                | "extra-expanded"
                | "ultra-expanded"
        ) || t.parse::<f32>().is_ok_and(|w| (1.0..=1000.0).contains(&w))
            || (after_oblique && is_angle(&t))
    });
    if !prefix_ok {
        return None;
    }
    Some(FontShorthand {
        prefix: tokens[..idx].iter().map(|s| s.to_string()).collect(),
        size,
        line_height,
        family,
    })
}

/// Where a `@font-face` `src` resolves to, given the document it came from.
#[derive(Debug)]
enum FontSource {
    /// Decoded `data:` payload — nothing to fetch.
    Data(Vec<u8>),
    /// A local file. Only reachable from about:/file: documents.
    File(std::path::PathBuf),
    /// Needs the network.
    Remote(Url),
    /// Refused, with the reason for the log line.
    Blocked(&'static str),
}

/// Resolve a `@font-face` `src` against the document's base URL.
///
/// The one security rule: a remote (http/https) document never reads the
/// local filesystem, whatever its stylesheet says. Local documents (inline
/// content via `load_html`, whose base is about:blank; and file: documents)
/// may — that is how parity-capture and the WPT runner hand the engine a
/// font file the way wptserve would have served it.
fn resolve_font_source(base: Option<&Url>, src: &str) -> FontSource {
    let src = src.trim();
    if src.len() >= 5 && src[..5].eq_ignore_ascii_case("data:") {
        return match decode_data_url(src) {
            Some(bytes) => FontSource::Data(bytes),
            None => FontSource::Blocked("undecodable data: URI"),
        };
    }
    let document_is_local = base
        .map(|b| matches!(b.scheme(), "about" | "file"))
        .unwrap_or(true);
    // `C:\fonts\x.ttf` parses as a URL with scheme `c` on every platform,
    // which used to send a Windows absolute path down the "unsupported URL
    // scheme" arm. Real schemes are at least two characters.
    if let Some(url) = Url::parse(src).ok().filter(|u| u.scheme().len() > 1) {
        return match url.scheme() {
            "http" | "https" => FontSource::Remote(url),
            "file" if document_is_local => url
                .to_file_path()
                .map(FontSource::File)
                .unwrap_or(FontSource::Blocked("file: URL is not a local path")),
            "file" => FontSource::Blocked("a remote document may not load file: fonts"),
            _ => FontSource::Blocked("unsupported URL scheme"),
        };
    }
    match base {
        Some(b) if matches!(b.scheme(), "http" | "https") => b
            .join(src)
            .map(FontSource::Remote)
            .unwrap_or(FontSource::Blocked("unresolvable relative URL")),
        Some(b) if b.scheme() == "file" => b
            .join(src)
            .ok()
            .and_then(|u| u.to_file_path().ok())
            .map(FontSource::File)
            .unwrap_or(FontSource::Blocked("unresolvable relative file path")),
        _ => {
            let path = std::path::Path::new(src);
            if path.is_absolute() {
                FontSource::File(path.to_path_buf())
            } else {
                FontSource::Blocked("relative source with no document base (inline content)")
            }
        }
    }
}

/// `data:[<mediatype>][;base64],<payload>` → bytes. Fonts ship base64; the
/// percent-encoded form is decoded too so a valid URI never fails here.
/// Resolve every relative `url(...)` in an EXTERNAL stylesheet against the
/// stylesheet's own URL, returning CSS in which those references are absolute.
///
/// CSS Values 4 §4.2: a relative URL in a style sheet resolves against the
/// sheet's URL, not the document's. The engine resolves `@font-face` sources,
/// background images and the rest against the view's URL later, so a sheet on
/// a CDN (`github.githubassets.com/assets/x.css` → `url(MonaSans.woff2)`) was
/// fetched from the page's origin and 404ed. Absolutising at load time fixes
/// every consumer at once. Comments and quoted strings outside `url(` are
/// copied untouched; `data:`, already-absolute and fragment-only (`#id`)
/// references are left as written.
fn absolutize_css_urls(css: &str, sheet_url: &Url) -> String {
    let b = css.as_bytes();
    let mut out = String::with_capacity(css.len() + 64);
    let mut i = 0;
    let mut copied = 0;
    while i < b.len() {
        match b[i] {
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i = css[i + 2..].find("*/").map_or(b.len(), |e| i + 2 + e + 2);
            }
            q @ (b'"' | b'\'') => {
                let mut j = i + 1;
                while j < b.len() && b[j] != q {
                    j += if b[j] == b'\\' { 2 } else { 1 };
                }
                i = (j + 1).min(b.len());
            }
            b'u' | b'U'
                if b.len() >= i + 4
                    && b[i..i + 4].eq_ignore_ascii_case(b"url(")
                    && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'-' || b[i - 1] == b'_')) =>
            {
                let arg_start = i + 4;
                // A quoted argument ends at its closing quote: a `)` inside it is part of the URL
                // (`url("a_(1).png")`); the first `)` after the quote closes the function.
                let lead = css[arg_start..].len() - css[arg_start..].trim_start().len();
                let (raw_end, close) = match b.get(arg_start + lead) {
                    Some(&q @ (b'"' | b'\'')) => {
                        let mut j = arg_start + lead + 1;
                        while j < b.len() && b[j] != q {
                            j += if b[j] == b'\\' { 2 } else { 1 };
                        }
                        let after = (j + 1).min(b.len());
                        let Some(close) = css[after..].find(')').map(|e| after + e) else {
                            break;
                        };
                        (after, close)
                    }
                    _ => {
                        let Some(close) = css[arg_start..].find(')').map(|e| arg_start + e) else {
                            break;
                        };
                        (close, close)
                    }
                };
                let raw = css[arg_start..raw_end].trim();
                let (quote, inner) = match raw.as_bytes().first() {
                    Some(&q @ (b'"' | b'\'')) if raw.len() >= 2 && raw.as_bytes()[raw.len() - 1] == q => {
                        (Some((q as char).to_string()), &raw[1..raw.len() - 1])
                    }
                    _ => (None, raw),
                };
                if let Some(abs) = absolutize_one(inner, sheet_url) {
                    out.push_str(&css[copied..arg_start]);
                    let q = quote.unwrap_or_else(|| "\"".to_string());
                    out.push_str(&q);
                    out.push_str(&abs.replace('\\', "\\\\").replace(&q, &format!("\\{q}")));
                    out.push_str(&q);
                    copied = close;
                }
                i = close + 1;
            }
            _ => i += 1,
        }
    }
    out.push_str(&css[copied.min(css.len())..]);
    out
}

fn absolutize_one(reference: &str, base: &Url) -> Option<String> {
    let r = reference.trim();
    if r.is_empty() || r.starts_with('#') {
        return None;
    }
    // Already absolute (any scheme, incl. data:) — leave exactly as written.
    if Url::parse(r).is_ok() {
        return None;
    }
    base.join(r).ok().map(|u| u.to_string())
}

fn decode_data_url(src: &str) -> Option<Vec<u8>> {
    let rest = src.get(5..)?;
    // Fetch serializes a data: URL without its fragment, so
    // `data:font/ttf;base64,AAEC#x` is the three bytes `AAEC`, not a
    // base64 error. Same rule as `rustkit_net::decode_data_url` (#712).
    let rest = rest.split_once('#').map_or(rest, |(before, _)| before);
    let (meta, payload) = rest.split_once(',')?;
    if meta.to_ascii_lowercase().contains(";base64") {
        use base64::Engine as _;
        let compact: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
        base64::engine::general_purpose::STANDARD.decode(compact).ok()
    } else {
        Some(percent_decode(payload))
    }
}

fn percent_decode(s: &str) -> Vec<u8> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

/// Where an element sits among its siblings, for the tree-structural
/// pseudo-classes (Selectors 4 §14): `index`/`count` among all element
/// siblings, `type_index`/`type_count` among siblings sharing its tag, and
/// whether it has any element or text child (`:empty`). Counts DOM elements,
/// not layout boxes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SiblingContext {
    pub index: usize,
    pub count: usize,
    pub type_index: usize,
    pub type_count: usize,
    pub has_children: bool,
}

impl SiblingContext {
    /// An element with no siblings and no children (roots, ad-hoc builds).
    pub const SOLE: SiblingContext = SiblingContext {
        index: 0,
        count: 1,
        type_index: 0,
        type_count: 1,
        has_children: false,
    };

    pub fn with_children(mut self, has_children: bool) -> Self {
        self.has_children = has_children;
        self
    }
}

/// The main browser engine.
pub struct Engine {
    config: EngineConfig,
    /// The most timer callbacks a view's live turn runs: one per task while
    /// a frame tree's page runs the tree's timers, none for its frames
    /// (`pump_live`), else the usual cap.
    live_timer_cap: u32,
    /// The window thread's half: view host, compositor, renderer. The
    /// page side (everything below) hands it frames; see `presenter.rs`.
    presenter: Option<Presenter>,
    /// Commits a page engine publishes. A window engine stores them on its presenter.
    page_commits: HashMap<EngineViewId, FrameCommit>,
    /// MEDIA-AVF step 3: the main-thread `MediaHost` that owns the players
    /// (`docs/design/MEDIA_AVF.md` §3.2). `None` (the default until step 6): media
    /// elements load their metadata and nothing more.
    media_backend: Option<Arc<dyn rustkit_media::host::MediaBackend>>,
    /// DIALOGS: what shows the pages' alerts, confirms and prompts
    /// ([`Engine::set_dialog_handler`]); every page's bindings ask it.
    dialogs: Rc<std::cell::RefCell<Option<EngineDialogHandler>>>,
    /// One navigation sequence, shared with the window handle.
    nav_seq: Arc<AtomicU64>,
    /// `Some` replaces Boa's host re-entry cap for runtimes this engine creates.
    /// `None` leaves the default (1024) alone.
    host_reentry_override: Option<usize>,
    /// The clipboard every view's edit commands use (CH2.E1).
    clipboard: SharedClipboard,
    /// Views whose script may read the clipboard (HiWave's own chrome).
    /// Web content may not: the clipboard is shared by every view.
    clipboard_readers: std::collections::HashSet<EngineViewId>,
    loader: Arc<ResourceLoader>,
    views: HashMap<EngineViewId, ViewState>,
    event_tx: mpsc::UnboundedSender<EngineEvent>,
    event_rx: Option<mpsc::UnboundedReceiver<EngineEvent>>,
    /// The style and layout build's own state (`layout_ctx`): trace,
    /// building view and focus, SVG cache.
    lctx: Rc<layout_ctx::LayoutCtx>,
}

/// One element's author SVG paint declarations, as `style` text: `normal`
/// goes before the element's own `style` attribute (which beats it),
/// `important` after it, less any property the own `style` declares
/// `!important` (which beats an author `!important`). `inherit` names the
/// properties whose winning author value is `inherit` (or `unset`, for an
/// inherited one): the declaration is left out and the same-named
/// presentation attribute dropped, so rustkit-svg's parse-time inheritance
/// gives the parent's value.
///
/// A2.2: `transitions` holds the author `transition*` declarations that
/// match the element, as (property, value) in the cascade's order, for the
/// svg paint lane (`LayoutCtx::svg_paint_transitions`); never written into
/// the markup. `animated` is the lane's running values (`fill:rgb(...);`),
/// written after everything else, since a transition beats every origin.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct SvgPaintStyle {
    normal: String,
    important: String,
    inherit: Vec<String>,
    transitions: Vec<(String, String)>,
    animated: String,
    /// SVG-ATTR-VAR: the element's presentation attributes that hold
    /// `var()`, as (name, value after substitution); `None` when the value
    /// is invalid at computed-value time, which is `unset`: the attribute
    /// is left out, so an inherited property takes the parent's value and
    /// another its initial one. Written in place of the attribute.
    attrs: Vec<(String, Option<String>)>,
}

impl SvgPaintStyle {
    /// Whether this changes the element's markup: a style that only names
    /// transitions serializes as no entry, so its cache key stays.
    fn paints(&self) -> bool {
        !self.normal.is_empty()
            || !self.important.is_empty()
            || !self.inherit.is_empty()
            || !self.animated.is_empty()
            || !self.attrs.is_empty()
    }

    /// SVG-ATTR-VAR: presentation attribute `name` as the element has it
    /// after `var()` substitution: `Some(None)` when it is left out,
    /// `None` when this style does not rewrite it.
    pub(crate) fn attr(&self, name: &str) -> Option<Option<&str>> {
        self.attrs
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_deref())
    }
}

/// SVG-ATTR-VAR: whether `value`, presentation attribute `name` after
/// `var()` substitution, reads as that property's value. A substituted
/// value that does not (`fill` from `--x: 12px`) is invalid at
/// computed-value time: `unset`, so the attribute is left out (Chrome 148:
/// the parent's fill), where rustkit-svg would paint an unreadable `fill`
/// black. Checked for the paints and colours; other values pass.
fn svg_attr_value_reads(name: &str, value: &str) -> bool {
    if value.is_empty() {
        return false;
    }
    match name {
        "fill" | "stroke" => svg_computed::parse_paint(value, svg_computed::BLACK).is_some(),
        "stop-color" | "flood-color" | "lighting-color" | "color" => {
            value.eq_ignore_ascii_case("currentcolor") || parse_color(value).is_some()
        }
        _ => true,
    }
}

/// SVG-ATTR-VAR: the presentation attributes (SVG 2 §6.6) whose `var()`
/// the svg paint pass substitutes: the CSS properties rustkit-svg reads
/// from attributes. `transform` (its attribute grammar is SVG's own) and
/// the geometry properties are left out.
const SVG_PRESENTATION_ATTRIBUTES: &[&str] = &[
    "clip-path",
    "clip-rule",
    "color",
    "display",
    "fill",
    "fill-opacity",
    "fill-rule",
    "filter",
    "flood-color",
    "flood-opacity",
    "font-family",
    "font-size",
    "font-style",
    "font-weight",
    "letter-spacing",
    "lighting-color",
    "marker-end",
    "marker-mid",
    "marker-start",
    "mask",
    "opacity",
    "paint-order",
    "stop-color",
    "stop-opacity",
    "stroke",
    "stroke-dasharray",
    "stroke-dashoffset",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-opacity",
    "stroke-width",
    "text-anchor",
    "text-decoration",
    "visibility",
    "word-spacing",
];

/// The `transition*` properties the svg paint side cascade collects (A2.2).
const SVG_TRANSITION_PROPERTIES: &[&str] = &[
    "transition",
    "transition-property",
    "transition-duration",
    "transition-timing-function",
    "transition-delay",
];

/// Of `SVG_PAINT_PROPERTIES`, the ones that are not inherited (`unset` is
/// `initial` for them).
const SVG_PAINT_NOT_INHERITED: &[&str] = &["stop-color", "stop-opacity"];

/// Lowercased names of the declarations `style` text marks `!important`.
fn style_important_properties(style: &str) -> std::collections::HashSet<String> {
    style
        .split(';')
        .filter_map(|decl| {
            let (property, value) = decl.split_once(':')?;
            split_important(value).1.then(|| property.trim().to_ascii_lowercase())
        })
        .collect()
}

/// The properties rustkit-svg paints with that an author sheet may set
/// (SVG 2 §13 / §14: presentation attributes that are also CSS properties).
const SVG_PAINT_PROPERTIES: &[&str] = &[
    "fill",
    "fill-opacity",
    "fill-rule",
    "stroke",
    "stroke-width",
    "stroke-opacity",
    "stroke-linecap",
    "stroke-linejoin",
    "stop-color",
    "stop-opacity",
];

/// Split a trailing `!important` (ASCII case-insensitive, whitespace allowed
/// between `!` and `important`) off a declaration value. Stylesheet rules get
/// this from the parser; inline `style=` values arrive raw.
fn split_important(value: &str) -> (&str, bool) {
    let trimmed = value.trim_end();
    let bytes = trimmed.as_bytes();
    const KW: &[u8] = b"important";
    if bytes.len() >= KW.len() && bytes[bytes.len() - KW.len()..].eq_ignore_ascii_case(KW) {
        let before = trimmed[..trimmed.len() - KW.len()].trim_end();
        if let Some(rest) = before.strip_suffix('!') {
            return (rest.trim_end(), true);
        }
    }
    (trimmed, false)
}

/// One author declaration that MATCHED an element, win or lose.
///
/// Losers are kept deliberately. "Parsed but dead" is the bug class this
/// exists to catch, and you cannot see that a declaration was overridden by
/// looking at the value that survived — only by seeing what it beat.
#[derive(Debug, Clone)]
pub struct DeclarationRecord {
    /// Property name exactly as authored, so `background` stays `background`
    /// rather than being reported as the longhands it happens to set.
    pub property: String,
    /// Declared value, after CSS-variable substitution.
    pub value: String,
    /// The selector of the rule that carried it — the citable rule.
    pub selector: String,
    /// `(ids, classes, tags)`, as the cascade itself computed it.
    pub specificity: (usize, usize, usize),
    /// `author` or `author-inline`. The UA sheet cannot appear here; it is a
    /// hardcoded Rust `match`, not parsed rules, so it has no selector to cite.
    pub origin: &'static str,
    /// Whether the declaration carried `!important`.
    ///
    /// Honoured since n64: important declarations apply in a second pass
    /// after every normal one (inline included), so they carry a higher
    /// `order`. An `!important` declaration that lost to a normal one is
    /// therefore a real engine bug, and the flag is how the tool shows it.
    pub important: bool,
    /// Position in application order. The highest `order` for a given
    /// property is the winner, because it wrote the field last.
    pub order: usize,
}

/// The subset of selector syntax `export_style_json` accepts as a QUERY.
///
/// Deliberately not the engine's full selector matcher. Matching a descendant
/// or sibling selector needs the tree context the cascade had, which the
/// trace does not keep; accepting `div p` and quietly matching every `p`
/// would answer the wrong question in a way the caller could not see.
/// Refusing what it cannot do is the point.
#[derive(Debug, Default)]
struct SimpleSelector {
    tag: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
}

impl SimpleSelector {
    fn parse(input: &str) -> Option<Self> {
        let input = input.trim();
        if input.is_empty() || input.contains([' ', '>', '+', '~', ',', '[', ':', '*']) {
            return None;
        }
        let mut query = SimpleSelector::default();
        // Leading run before any '.'/'#' is the tag name, if present.
        let first_marker = input.find(['.', '#']).unwrap_or(input.len());
        if first_marker > 0 {
            query.tag = Some(input[..first_marker].to_lowercase());
        }
        let mut rest = &input[first_marker..];
        while !rest.is_empty() {
            let kind = rest.as_bytes()[0];
            let end = rest[1..].find(['.', '#']).map(|i| i + 1).unwrap_or(rest.len());
            let name = &rest[1..end];
            if name.is_empty() {
                return None;
            }
            match kind {
                b'.' => query.classes.push(name.to_string()),
                b'#' => query.id = Some(name.to_string()),
                _ => return None,
            }
            rest = &rest[end..];
        }
        if query.tag.is_none() && query.id.is_none() && query.classes.is_empty() {
            return None;
        }
        Some(query)
    }

    fn matches(&self, record: &StyleRecord) -> bool {
        if let Some(tag) = &self.tag {
            if &record.tag != tag {
                return false;
            }
        }
        if let Some(id) = &self.id {
            if record.id.as_deref() != Some(id.as_str()) {
                return false;
            }
        }
        self.classes.iter().all(|c| record.classes.contains(c))
    }
}

/// The cascade as it ran for one element.
#[derive(Debug, Clone)]
pub struct StyleRecord {
    pub tag: String,
    pub id: Option<String>,
    pub classes: Vec<String>,
    pub declarations: Vec<DeclarationRecord>,
    /// Computed values, read back off the `ComputedStyle` this cascade
    /// produced — so the reported value is the one layout actually used.
    pub computed: Vec<(String, String)>,
}

/// The viewport a `resize` event is dispatched against.
///
/// `pending` is the size queued by [`Engine::set_view_bounds`]. `stored` is
/// the viewport the engine last applied. `frame` is the host view's frame
/// when that frame already moved (a sidebar inset while the engine was
/// borrowed). The event follows the frame, otherwise the stored viewport.
/// A queued size the view has left is not what the page hears.
fn resize_dispatch_bounds(_pending: Bounds, stored: Bounds, frame: Option<(u32, u32)>) -> Bounds {
    match frame {
        Some((width, height)) if width > 0 && height > 0 => Bounds {
            x: stored.x,
            y: stored.y,
            width,
            height,
        },
        _ => stored,
    }
}

impl Drop for Engine {
    /// The last visit's hold summary (LAT1): the entries since the last
    /// line, which no navigation or hundredth entry ended. The summary is
    /// the dropping thread's (`wgate` keeps one per thread, and only the
    /// content thread's entries are summarised): an engine dropped off the
    /// thread that ran its entries leaves that thread's partial line
    /// unlogged, and two engines on one thread share one summary, which
    /// the first drop flushes.
    fn drop(&mut self) {
        wgate::end_visits();
    }
}


/// A navigation the page's script asked for ([`Engine::take_script_navigation_detail`]).
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptNavigation {
    /// Where to, absolute.
    pub url: String,
    /// It replaces the current history entry.
    pub replace: bool,
    /// What asked: `link`, `form`, `assign`, `replace`, `reload`, `refresh` or `open`
    /// (`window.open` aimed at this page).
    pub kind: &'static str,
    /// The page's innermost frames when it asked (at most three, innermost first), as
    /// `name@place:line:column` with the place cut to its origin and path.
    pub frames: Vec<String>,
}

impl ScriptNavigation {
    /// For a log line: `kind=assign frames=f@https://site.test/app.js:3:5 < g@...`.
    pub fn initiator(&self) -> String {
        if self.frames.is_empty() {
            format!("kind={}", self.kind)
        } else {
            format!("kind={} frames={}", self.kind, self.frames.join(" < "))
        }
    }
}

/// A tab the page asked the embedder to open ([`Engine::take_open_requests`],
/// WINDOW-OPEN): `window.open`, or a link or form aimed at another target.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenRequest {
    /// Where the tab goes, absolute (`about:blank` for `window.open('')`).
    pub url: String,
    /// The page asked for the new tab to have it as `window.opener`.
    pub opener: bool,
    /// For the log: `kind=open|link|form frames=...`, as [`ScriptNavigation::initiator`].
    pub initiator: String,
    /// A form POST aimed at the new tab: the tab's load must send this body, as
    /// Chrome 148 does, never a GET without it. The engine has already armed it on the
    /// view that asked (the app's single content view loads the new tab next); an
    /// embedder that loads the tab in another view arms it there first
    /// ([`Engine::arm_open_post`]).
    pub post: Option<OpenPost>,
}

/// The POST a form sends to the tab it opens ([`OpenRequest::post`]).
#[derive(Debug, Clone, PartialEq)]
pub struct OpenPost {
    pub body: Vec<u8>,
    pub content_type: String,
    /// The page that submitted the form: the Referer and the Origin.
    pub from: Url,
    /// That page's referrer policy, which the POST follows (POST-FORM-REFERRER).
    pub policy: ReferrerPolicy,
}

/// The `Origin` of a POST from the page at `from` to `to` under `policy` (Fetch "append a request `Origin`
/// header"): `null` for an opaque origin, for `no-referrer`, for `same-origin` to another origin, and for the
/// downgrade-aware policies on https to non-https; else `from`'s origin. A blob: page has its real origin,
/// though it sends no Referer (Chrome 148, chrome-148-post-referrer.json `blob-post-same`).
fn post_origin(policy: ReferrerPolicy, from: &Url, to: &Url) -> String {
    let origin = from.origin();
    let url::Origin::Tuple(scheme, ..) = &origin else {
        return "null".to_string();
    };
    let downgrade = scheme == "https" && to.scheme() != "https";
    let null = match policy {
        ReferrerPolicy::NoReferrer => true,
        ReferrerPolicy::NoReferrerWhenDowngrade
        | ReferrerPolicy::StrictOrigin
        | ReferrerPolicy::StrictOriginWhenCrossOrigin => downgrade,
        ReferrerPolicy::SameOrigin => origin != to.origin(),
        ReferrerPolicy::Origin | ReferrerPolicy::OriginWhenCrossOrigin | ReferrerPolicy::UnsafeUrl => false,
    };
    if null {
        "null".to_string()
    } else {
        origin.ascii_serialization()
    }
}

/// A link's own referrer policy from its `rel` and `referrerpolicy` (None: the page's holds).
fn link_referrer_policy(rel: Option<&str>, referrerpolicy: Option<&str>) -> Option<ReferrerPolicy> {
    if rel.is_some_and(|rel| rel.split_ascii_whitespace().any(|t| t.eq_ignore_ascii_case("noreferrer"))) {
        return Some(ReferrerPolicy::NoReferrer);
    }
    referrerpolicy.and_then(|p| p.trim().parse().ok())
}

/// Whether a tab opened for `target` by a link or form with `rel` gets an opener: none for
/// `_blank` unless `rel=opener`, one for a named target, and none with `noopener` or
/// `noreferrer` (Chrome 148, `window_open_cases.json`).
fn opener_for(target: &str, rel: &str) -> bool {
    let rel = rel.to_ascii_lowercase();
    let has = |word: &str| rel.split_ascii_whitespace().any(|r| r == word);
    !has("noopener")
        && !has("noreferrer")
        && (!target.trim().eq_ignore_ascii_case("_blank") || has("opener"))
}

/// A target that is not this page: anything but none, `_self`, `_top` and `_parent`
/// (a top-level document is its own top and parent).
fn opens_elsewhere(target: &str) -> bool {
    let t = target.trim().to_ascii_lowercase();
    !(t.is_empty() || t == "_self" || t == "_top" || t == "_parent")
}

impl Engine {
    /// Create a new browser engine.
    pub fn new(config: EngineConfig) -> Result<Self, EngineError> {
        Self::with_interceptor(config, None)
    }

    /// Create a new browser engine with an optional request interceptor.
    pub fn with_interceptor(
        config: EngineConfig,
        interceptor: Option<rustkit_net::RequestInterceptor>,
    ) -> Result<Self, EngineError> {
        let presenter = Presenter::new(config.background_color)?;
        Self::assemble(
            config,
            interceptor,
            Some(presenter),
            Arc::new(AtomicU64::new(0)),
        )
    }

    /// A page engine: DOM, script, layout and the network, and no presenter.
    ///
    /// Built on the content thread. `nav_seq` is the navigation identity the
    /// window allocates from. Commits are published for the window to present.
    pub fn new_page(
        config: EngineConfig,
        interceptor: Option<rustkit_net::RequestInterceptor>,
        nav_seq: Arc<AtomicU64>,
    ) -> Result<Self, EngineError> {
        Self::assemble(config, interceptor, None, nav_seq)
    }

    fn assemble(
        config: EngineConfig,
        interceptor: Option<rustkit_net::RequestInterceptor>,
        presenter: Option<Presenter>,
        nav_seq: Arc<AtomicU64>,
    ) -> Result<Self, EngineError> {
        info!("Initializing RustKit Engine");

        // Initialize ResourceLoader
        let loader_config = LoaderConfig {
            user_agent: config.user_agent.clone(),
            cookies_enabled: config.cookies_enabled,
            replay_proxy: config.replay_proxy.clone(),
            cookie_jar: config.cookie_jar.clone(),
            ..Default::default()
        };
        let loader = Arc::new(
            ResourceLoader::with_interceptor(loader_config, interceptor)
                .map_err(EngineError::NetworkError)?,
        );

        // Event channel
        let (event_tx, event_rx) = mpsc::unbounded_channel();

        console_log::install_console_diag();
        let system_clipboard = config.system_clipboard;
        let nested_contexts = config.nested_contexts;
        Ok(Self {
            live_timer_cap: MAX_LIVE_TIMER_CALLBACKS,
            config,
            presenter,
            page_commits: HashMap::new(),
            media_backend: None,
            dialogs: Rc::default(),
            nav_seq,
            host_reentry_override: None,
            clipboard: if system_clipboard {
                text_input::system_clipboard()
            } else {
                MemoryClipboard::shared()
            },
            clipboard_readers: Default::default(),
            loader,
            views: HashMap::new(),
            event_tx,
            event_rx: Some(event_rx),
            lctx: Rc::new({
                let lctx = layout_ctx::LayoutCtx::default();
                lctx.nested_contexts.set(nested_contexts);
                lctx
            }),
        })
    }

    /// Arm or disarm cascade provenance recording.
    ///
    /// Off by default. When on, the cascade records every author declaration
    /// that matched each element — including the ones that lost — so
    /// `export_style_json` can name the winning rule rather than only the
    /// value that survived.
    ///
    /// This is a side table rather than a field on `ComputedStyle` on
    /// purpose: `ComputedStyle` is cloned per box (and per pseudo-element,
    /// and per text child), so hanging a provenance map off it would put the
    /// cost on every page instead of on the pages someone is debugging. The
    /// recording happens inside the ONE real cascade, not a re-implementation
    /// of it — a second cascade written for the exporter could disagree with
    /// the first, and then the tool would be inventing an answer.
    ///
    /// The trace is cleared and refilled on each layout build.
    pub fn set_style_recording(&mut self, on: bool) {
        *self.lctx.style_trace.borrow_mut() = if on { Some(Vec::new()) } else { None };
    }

    /// Take the event receiver.
    pub fn take_event_receiver(&mut self) -> Option<mpsc::UnboundedReceiver<EngineEvent>> {
        self.event_rx.take()
    }

    /// Create a new view.
    #[cfg(target_os = "windows")]
    pub fn create_view(
        &mut self,
        parent: WindowHandle,
        bounds: Bounds,
    ) -> Result<EngineViewId, EngineError> {
        let id = EngineViewId::new();

        debug!(?id, ?bounds, "Creating view");

        // Create viewhost view (using trait method)
        let viewhost_id = self
            .presenter
            .as_mut()
            .unwrap()
            .create_host_view(parent, bounds)?;

        // Create compositor surface
        self.presenter
            .as_mut()
            .unwrap()
            .attach_surface(viewhost_id, bounds)?;

        // Create navigation state machine
        let (nav_tx, nav_rx) = mpsc::unbounded_channel();
        let navigation = NavigationStateMachine::new(nav_tx);

        // Create view state
        let view_state = ViewState {
            frames: HashMap::new(),
            frames_nav: 0,
            doc: DocState {
                base_url_cache: std::cell::RefCell::new(None),
                lay: Rc::default(),
                url: None,
                title: None,
                http_status: None,
                document: None,
                layout: None,
                held_fixed: None,
                display_list: None,
                bindings: None,
                canvases: None,
                canvas_paints: HashMap::new(),
                hovered_node: None,
                pending_dirty: None,
                pending_identity: Vec::new(),
                retained_styles: None,
                title_stale: false,
                last_dirty: None,
                pointer_restyle: false,
                restyle_only: false,
                animation_list_behind: false,
                laid_with: None,
                doc_selection: None,
                scroll_offset: (0.0, 0.0),
                max_scroll_offset: (0.0, 0.0),
                external_stylesheets: Rc::default(),
                initial_layout_deferred: false,
                script_log: Vec::new(),
                script_retired: false,
                header_referrer_policy: None,
                images_attempted: std::collections::HashSet::new(),
                stopped_images: std::collections::HashSet::new(),
                images_planned_for: 0,
                script_policy: None,
                live_requests: Vec::new(),
                live_modules: Vec::new(),
                live_modules_started: 0,
                live_images: Vec::new(),
                media: media::MediaElements::default(),
                live_media: Vec::new(),
                live_sheets: Vec::new(),
                sheet_links: Vec::new(),
                external_sheet_owners: Rc::default(),
                fetched_sheets: std::collections::HashMap::new(),
                sheet_urls_seen: std::collections::HashSet::new(),
                sheet_link_events: std::collections::HashMap::new(),
                style_preloads: Vec::new(),
                sheets_checked_for: None,
                live_inserted: script_net::InsertedScripts::new(),
                load_tail: None,
                armed_post: std::cell::RefCell::new(None),
                nav_initiator: std::cell::RefCell::new(None),
                open_posts: std::cell::RefCell::new(Vec::new()),
                navs_begun: 0,
                relayout_pending: PendingCauses::default(),
                relayout_stats: RelayoutStats::default(),
            },
            id,
            control: rustkit_js::Watchdog::shared().view_control(),
            app_owned: false,
            viewhost_id,
            devtools_highlight: None,
            input_pending: Vec::new(),
            inputs_unpresented: 0,
            visit_host: Arc::from("-"),
            frame_generation: 0,
            presented: None,
            frames_presented: 0,
            frames_unchanged: 0,
            navigation,
            nav_id: 0,
            nav_signal: Arc::new(tokio::sync::Notify::new()),
            decode_epoch: 0,
            nav_event_rx: nav_rx,
            compat_mouse_suppressed: false,
            wheel_gesture: None,
            scrollbar_drag: None,
            scrollbar_hover: None,
            scrollbar_pressed: None,
            focus_by_pointer: false,
            space_armed: None,
            keys_held: Vec::new(),
            pointer_at: None,
            hover_hit_at: None,
            primary_button_down: false,
            press_target: None,
            image_click: std::cell::Cell::new(None),
            drag: drag_drop::DragState::default(),
            press_settled_focus: false,
            press_clicks: 1,
            event_clicks: 1,
            hover_reported: None,
            select_drag: None,
            view_focused: false,
            view_blurred: false,
            headless_bounds: None,
            pending_resize: None,
            announced_viewport: None,
            inspector: Inspector::new(&self.config.inspector),
            storage_tab: web_storage::Tab::new(),
            app_storage_tab: None,
        };

        self.views.insert(id, view_state);

        // Render initial background
        self.presenter
            .as_mut()
            .unwrap()
            .clear_to_background(viewhost_id)?;

        info!(?id, "View created");
        Ok(id)
    }

    /// Create a new view (macOS stub - will be implemented in Phase 3).
    ///
    /// Gated on macOS specifically, not `not(windows)`: the body calls
    /// `ViewHostTrait::get_raw_window_handle` and
    /// `Compositor::create_surface_for_raw_handle`, both of which are
    /// themselves `cfg(target_os = "macos")`. The wider gate promised a
    /// non-Windows build it could not deliver, so the crate failed to compile
    /// anywhere else — including the headless path, which needs no window at
    /// all. No behaviour changes on macOS or Windows: both gates agree there.
    #[cfg(target_os = "macos")]
    pub fn create_view(
        &mut self,
        parent: WindowHandle,
        bounds: Bounds,
    ) -> Result<EngineViewId, EngineError> {
        // TODO: Implement macOS view creation in Phase 3
        // For now, use trait method which will call the stub implementation
        let viewhost_id = self
            .presenter
            .as_mut()
            .unwrap()
            .create_host_view(parent, bounds)?;

        // Create view state (without compositor surface for now)
        let (nav_tx, nav_rx) = mpsc::unbounded_channel();
        let navigation = NavigationStateMachine::new(nav_tx);

        let view_state = ViewState {
            frames: HashMap::new(),
            frames_nav: 0,
            doc: DocState {
                base_url_cache: std::cell::RefCell::new(None),
                lay: Rc::default(),
                url: None,
                title: None,
                http_status: None,
                document: None,
                layout: None,
                held_fixed: None,
                display_list: None,
                bindings: None,
                canvases: None,
                canvas_paints: HashMap::new(),
                hovered_node: None,
                pending_dirty: None,
                pending_identity: Vec::new(),
                retained_styles: None,
                title_stale: false,
                last_dirty: None,
                pointer_restyle: false,
                restyle_only: false,
                animation_list_behind: false,
                laid_with: None,
                doc_selection: None,
                scroll_offset: (0.0, 0.0),
                max_scroll_offset: (0.0, 0.0),
                external_stylesheets: Rc::default(),
                initial_layout_deferred: false,
                script_log: Vec::new(),
                script_retired: false,
                header_referrer_policy: None,
                images_attempted: std::collections::HashSet::new(),
                stopped_images: std::collections::HashSet::new(),
                images_planned_for: 0,
                script_policy: None,
                live_requests: Vec::new(),
                live_modules: Vec::new(),
                live_modules_started: 0,
                live_images: Vec::new(),
                media: media::MediaElements::default(),
                live_media: Vec::new(),
                live_sheets: Vec::new(),
                sheet_links: Vec::new(),
                external_sheet_owners: Rc::default(),
                fetched_sheets: std::collections::HashMap::new(),
                sheet_urls_seen: std::collections::HashSet::new(),
                sheet_link_events: std::collections::HashMap::new(),
                style_preloads: Vec::new(),
                sheets_checked_for: None,
                live_inserted: script_net::InsertedScripts::new(),
                load_tail: None,
                armed_post: std::cell::RefCell::new(None),
                nav_initiator: std::cell::RefCell::new(None),
                open_posts: std::cell::RefCell::new(Vec::new()),
                navs_begun: 0,
                relayout_pending: PendingCauses::default(),
                relayout_stats: RelayoutStats::default(),
            },
            id: EngineViewId::new(),
            control: rustkit_js::Watchdog::shared().view_control(),
            app_owned: false,
            viewhost_id,
            devtools_highlight: None,
            input_pending: Vec::new(),
            inputs_unpresented: 0,
            visit_host: Arc::from("-"),
            frame_generation: 0,
            presented: None,
            frames_presented: 0,
            frames_unchanged: 0,
            navigation,
            nav_id: 0,
            nav_signal: Arc::new(tokio::sync::Notify::new()),
            decode_epoch: 0,
            nav_event_rx: nav_rx,
            compat_mouse_suppressed: false,
            wheel_gesture: None,
            scrollbar_drag: None,
            scrollbar_hover: None,
            scrollbar_pressed: None,
            focus_by_pointer: false,
            space_armed: None,
            keys_held: Vec::new(),
            pointer_at: None,
            hover_hit_at: None,
            primary_button_down: false,
            press_target: None,
            image_click: std::cell::Cell::new(None),
            drag: drag_drop::DragState::default(),
            press_settled_focus: false,
            press_clicks: 1,
            event_clicks: 1,
            hover_reported: None,
            select_drag: None,
            view_focused: false,
            view_blurred: false,
            headless_bounds: None,
            pending_resize: None,
            announced_viewport: None,
            inspector: Inspector::new(&self.config.inspector),
            storage_tab: web_storage::Tab::new(),
            app_storage_tab: None,
        };

        let id = view_state.id;
        self.views.insert(id, view_state);

        // Create compositor surface
        self.presenter
            .as_mut()
            .unwrap()
            .attach_surface(viewhost_id, bounds)?;

        // Render initial background
        self.presenter
            .as_mut()
            .unwrap()
            .clear_to_background(viewhost_id)?;

        info!(?id, "View created (macOS)");
        Ok(id)
    }

    /// A view with no NSView and no GPU surface. The content thread builds
    /// display lists here; the window thread's presenter draws the commits.
    pub fn create_page_view(&mut self, bounds: Bounds) -> Result<EngineViewId, EngineError> {
        self.insert_offscreen_view(bounds)
    }

    /// Create a headless view for offscreen rendering (testing/CI mode).
    ///
    /// This creates a view without requiring a window, perfect for unit tests
    /// and CI environments. Available to unit tests and with the "headless" feature.
    #[cfg(any(test, feature = "headless"))]
    pub fn create_headless_view(&mut self, bounds: Bounds) -> Result<EngineViewId, EngineError> {
        let id = self.insert_offscreen_view(bounds)?;
        let viewhost_id = self.views[&id].viewhost_id;
        self.presenter
            .as_mut()
            .unwrap()
            .create_headless_texture(viewhost_id, bounds)?;
        self.presenter
            .as_mut()
            .unwrap()
            .clear_to_background(viewhost_id)?;
        info!(?id, "Headless view created");
        Ok(id)
    }

    /// The page state of an offscreen view. No texture and no host view.
    fn insert_offscreen_view(&mut self, bounds: Bounds) -> Result<EngineViewId, EngineError> {
        let id = EngineViewId::new();
        let viewhost_id = ViewId::new();

        debug!(?id, ?bounds, "Creating offscreen view");

        // Create navigation state machine
        let (nav_tx, nav_rx) = mpsc::unbounded_channel();
        let navigation = NavigationStateMachine::new(nav_tx);

        let view_state = ViewState {
            frames: HashMap::new(),
            frames_nav: 0,
            doc: DocState {
                base_url_cache: std::cell::RefCell::new(None),
                lay: Rc::default(),
                url: None,
                title: None,
                http_status: None,
                document: None,
                layout: None,
                held_fixed: None,
                display_list: None,
                bindings: None,
                canvases: None,
                canvas_paints: HashMap::new(),
                hovered_node: None,
                pending_dirty: None,
                pending_identity: Vec::new(),
                retained_styles: None,
                title_stale: false,
                last_dirty: None,
                pointer_restyle: false,
                restyle_only: false,
                animation_list_behind: false,
                laid_with: None,
                doc_selection: None,
                scroll_offset: (0.0, 0.0),
                max_scroll_offset: (0.0, 0.0),
                external_stylesheets: Rc::default(),
                initial_layout_deferred: false,
                script_log: Vec::new(),
                script_retired: false,
                header_referrer_policy: None,
                images_attempted: std::collections::HashSet::new(),
                stopped_images: std::collections::HashSet::new(),
                images_planned_for: 0,
                script_policy: None,
                live_requests: Vec::new(),
                live_modules: Vec::new(),
                live_modules_started: 0,
                live_images: Vec::new(),
                media: media::MediaElements::default(),
                live_media: Vec::new(),
                live_sheets: Vec::new(),
                sheet_links: Vec::new(),
                external_sheet_owners: Rc::default(),
                fetched_sheets: std::collections::HashMap::new(),
                sheet_urls_seen: std::collections::HashSet::new(),
                sheet_link_events: std::collections::HashMap::new(),
                style_preloads: Vec::new(),
                sheets_checked_for: None,
                live_inserted: script_net::InsertedScripts::new(),
                load_tail: None,
                armed_post: std::cell::RefCell::new(None),
                nav_initiator: std::cell::RefCell::new(None),
                open_posts: std::cell::RefCell::new(Vec::new()),
                navs_begun: 0,
                relayout_pending: PendingCauses::default(),
                relayout_stats: RelayoutStats::default(),
            },
            id,
            control: rustkit_js::Watchdog::shared().view_control(),
            app_owned: false,
            viewhost_id,
            devtools_highlight: None,
            input_pending: Vec::new(),
            inputs_unpresented: 0,
            visit_host: Arc::from("-"),
            frame_generation: 0,
            presented: None,
            frames_presented: 0,
            frames_unchanged: 0,
            navigation,
            nav_id: 0,
            nav_signal: Arc::new(tokio::sync::Notify::new()),
            decode_epoch: 0,
            nav_event_rx: nav_rx,
            compat_mouse_suppressed: false,
            wheel_gesture: None,
            scrollbar_drag: None,
            scrollbar_hover: None,
            scrollbar_pressed: None,
            focus_by_pointer: false,
            space_armed: None,
            keys_held: Vec::new(),
            pointer_at: None,
            hover_hit_at: None,
            primary_button_down: false,
            press_target: None,
            image_click: std::cell::Cell::new(None),
            drag: drag_drop::DragState::default(),
            press_settled_focus: false,
            press_clicks: 1,
            event_clicks: 1,
            hover_reported: None,
            select_drag: None,
            view_focused: false,
            view_blurred: false,
            headless_bounds: Some(bounds),
            pending_resize: None,
            announced_viewport: None,
            inspector: Inspector::new(&self.config.inspector),
            storage_tab: web_storage::Tab::new(),
            app_storage_tab: None,
        };

        self.views.insert(id, view_state);
        Ok(id)
    }

    /// Destroy a view.
    pub fn destroy_view(&mut self, id: EngineViewId) -> Result<(), EngineError> {
        let view = self
            .views
            .remove(&id)
            .ok_or(EngineError::ViewNotFound(id))?;
        self.lctx.image_manager.forget_view(id.0);
        self.page_commits.remove(&id);
        forget_load_stop(id);
        // The svg frames this view's transitions parsed (`svg_transient_keys`) leave the
        // shared cache with it: no later pass of this view would evict them.
        let mut svgs = self.lctx.svg_cache.borrow_mut();
        view.lay.svg_transient_keys.take().iter().for_each(|key| drop(svgs.remove(key)));
        drop(svgs);

        if let Some(presenter) = self.presenter.as_mut() {
            presenter.destroy_view(id, view.viewhost_id);
        }

        info!(?id, "View destroyed");
        Ok(())
    }

    /// Resize a view: its surface, its layout and the page's `resize` event,
    /// all now. The app's live loop uses [`Engine::set_view_bounds`] and
    /// lays out once per turn instead.
    pub fn resize_view(&mut self, id: EngineViewId, bounds: Bounds) -> Result<(), EngineError> {
        self.close_select_popup_on_resize(id, bounds);
        self.apply_view_bounds(id, bounds)?;
        if let Some(view) = self.views.get_mut(&id) {
            view.pending_resize = None;
        }
        self.layout_after_resize(id, bounds).map(|_| ())
    }

    /// Give a view its new bounds now (the NSView frame and the GPU surface
    /// follow the window at once) and its layout at the next
    /// [`Engine::flush_pending_resize`], which the live turn runs.
    ///
    /// A live window resize is dozens of `Resized` events a second, and
    /// until 2026-10-06 each one laid the page out in full and fired
    /// `resize` at `window` before the next was read, so the content lagged
    /// the drag by as many layouts as events had queued (hand-test item
    /// H9). The events of one loop turn now cost one layout, at the last
    /// size, and the page hears one `resize`, as in a browser (at most one
    /// per frame).
    /// Platform view pointer for `id` (an `NSView` on macOS). 0 when the
    /// view has none. Reading it does not borrow the page.
    pub fn host_view_raw(&self, id: EngineViewId) -> isize {
        let Some(presenter) = self.presenter.as_ref() else {
            return 0;
        };
        self.views
            .get(&id)
            .map(|view| presenter.raw_view(view.viewhost_id))
            .unwrap_or(0)
    }

    pub fn set_view_bounds(&mut self, id: EngineViewId, bounds: Bounds) -> Result<(), EngineError> {
        self.close_select_popup_on_resize(id, bounds);
        self.apply_view_bounds(id, bounds)?;
        if let Some(view) = self.views.get_mut(&id) {
            view.pending_resize = Some(bounds);
        }
        Ok(())
    }

    /// Lay out a view whose bounds changed since its last layout, and tell
    /// the page. Returns whether the page was told.
    ///
    /// The event is the viewport the view has now, not a size queued earlier
    /// and since left. A repeat of the size the page already reads is not
    /// a `resize`.
    pub fn flush_pending_resize(&mut self, id: EngineViewId) -> Result<bool, EngineError> {
        let _hold = wgate::hold("resize");
        let view = self.views.get_mut(&id).ok_or(EngineError::ViewNotFound(id))?;
        let Some(pending) = view.pending_resize.take() else {
            return Ok(false);
        };
        self.layout_after_resize(id, pending)
    }

    /// The surface half of a resize: the viewhost's bounds and the GPU
    /// surface (or the headless texture) take the new size.
    fn apply_view_bounds(&mut self, id: EngineViewId, bounds: Bounds) -> Result<(), EngineError> {
        let view = self.views.get(&id).ok_or(EngineError::ViewNotFound(id))?;
        let viewhost_id = view.viewhost_id;
        let is_headless = view.headless_bounds.is_some();

        debug!(?id, ?bounds, is_headless, "Resizing view");

        if let Some(presenter) = self.presenter.as_mut() {
            presenter.apply_bounds(viewhost_id, is_headless, bounds)?;
        }

        if is_headless {
            // Update headless_bounds in view state
            let view = self
                .views
                .get_mut(&id)
                .ok_or(EngineError::ViewNotFound(id))?;
            view.headless_bounds = Some(bounds);
        }
        Ok(())
    }

    /// The layout half of a resize: lay the document out at the new size,
    /// let the page's scripts see it and hear `resize` at `window`, as a
    /// browser window resize does. Listener exceptions go to the script log
    /// like the lifecycle events' do.
    ///
    /// Returns whether the page heard `resize`. `false` when `requested`
    /// is a size the view has already left, or the size the page already
    /// reads: neither is dispatched.
    fn layout_after_resize(
        &mut self,
        id: EngineViewId,
        requested: Bounds,
    ) -> Result<bool, EngineError> {
        let stored = self.stored_viewport_bounds(id).unwrap_or(requested);
        let bounds = resize_dispatch_bounds(requested, stored, self.live_frame_size(id));
        if bounds.width != stored.width || bounds.height != stored.height {
            // The host frame already moved (a sidebar inset while this
            // engine was borrowed). The surface follows that frame; the
            // queued size does not.
            self.apply_view_bounds(id, bounds)?;
        }
        if self.views.get(&id).and_then(|view| view.announced_viewport)
            == Some((bounds.width, bounds.height))
        {
            return Ok(false);
        }
        // Re-layout if we have content
        if self
            .views
            .get(&id)
            .ok_or(EngineError::ViewNotFound(id))?
            .document
            .is_some()
        {
            self.relayout_for(id, RelayoutCause::Resize)?;
        }

        if let Some(view) = self.views.get_mut(&id) {
            // As `fire_mouse`: a document being left hears no `resize`;
            // `innerWidth`/`innerHeight` are kept current all the same.
            let leaving = view.control.stops_all();
            if let Some(bindings) = view.doc.bindings.as_ref().filter(|_| !view.doc.script_retired) {
                let sized = bindings.set_dimensions(bounds.width as f64, bounds.height as f64);
                if leaving {
                    debug!(?id, "Resize event not dispatched: the document is being left");
                } else {
                    let _turn = rustkit_js::DiagTurn::enter("live");
                    let armed = arm_live_turn(&self.config, bindings);
                    let fired = sized.and_then(|()| {
                        bindings.fire_lifecycle_event(
                            rustkit_bindings::LifecycleTarget::Window,
                            "resize",
                        )
                    });
                    // Then the media query lists whose answer flipped hear
                    // `change` (after `resize`, as in the rendering update).
                    let fired = fired.and_then(|()| bindings.fire_media_query_changes().map(|_| ()));
                    let stopped = end_live_turn(&self.config, armed, bindings, "event:resize");
                    // A stopped listener's error is the stop itself, which has
                    // its own record.
                    let fired = if stopped.is_some() { Ok(()) } else { fired };
                    view.doc.script_log.extend(stopped);
                    if let Err(e) = fired {
                        let record = ScriptRecord {
                            source: "event:resize".into(),
                            bytes: 0,
                            elapsed_ms: 0,
                            outcome: ScriptOutcome::Threw(e.to_string()),
                        };
                        inspector_glue::log_script(&mut view.doc.script_log, &view.inspector, record);
                    }
                    inspector_glue::drain_reports(bindings, &view.inspector, &mut view.doc.script_log, "event:resize", 0);
                }
            }
        }

        // Emit event
        let _ = self.event_tx.send(EngineEvent::ViewResized {
            view_id: id,
            width: bounds.width,
            height: bounds.height,
        });
        if let Some(view) = self.views.get_mut(&id) {
            view.announced_viewport = Some((bounds.width, bounds.height));
        }

        Ok(true)
    }

    /// The viewport `set_view_bounds` last stored. A headless view keeps
    /// its own; a windowed view reads the host.
    fn stored_viewport_bounds(&self, id: EngineViewId) -> Option<Bounds> {
        let view = self.views.get(&id)?;
        if let Some(bounds) = view.headless_bounds {
            return Some(bounds);
        }
        self.presenter
            .as_ref()
            .and_then(|presenter| presenter.host_bounds(view.viewhost_id).ok())
    }

    /// The host view's frame as the window has it now. `None` for a
    /// headless view and on platforms without that frame.
    fn live_frame_size(&self, id: EngineViewId) -> Option<(u32, u32)> {
        #[cfg(target_os = "macos")]
        {
            return rustkit_viewhost::raw_view_content_size(self.host_view_raw(id));
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = id;
            None
        }
    }

    /// Scroll a view by the given delta (the user's wheel, keys or scrollbar).
    ///
    /// Returns true if the offset changed. A changed offset is presented
    /// here, before the page is told, so the caller has nothing to draw.
    pub fn scroll_view(
        &mut self,
        id: EngineViewId,
        delta_x: f32,
        delta_y: f32,
    ) -> Result<bool, EngineError> {
        self.scroll_view_with_commit(id, delta_x, delta_y, None, |_| {})
    }

    /// On a content thread, render queues the frame on the engine's own
    /// channel. Let the endpoint forward it before any scroll script runs.
    fn scroll_view_with_commit(
        &mut self,
        id: EngineViewId,
        delta_x: f32,
        delta_y: f32,
        step: Option<WheelStep>,
        publish: impl FnOnce(&mut Self),
    ) -> Result<bool, EngineError> {
        let _hold = wgate::hold("scroll");
        // The frame log: a scroll with no wheel before it (keys, the scrollbar).
        let _input_scope = frame_log::note_scroll(delta_x, delta_y);
        let view = self
            .views
            .get_mut(&id)
            .ok_or(EngineError::ViewNotFound(id))?;

        let old_offset = view.scroll_offset;

        // Apply scroll delta (negative delta_y means scroll down in most UIs)
        let new_x = (view.scroll_offset.0 + delta_x)
            .max(0.0)
            .min(view.max_scroll_offset.0);
        let new_y = (view.scroll_offset.1 - delta_y) // Invert Y for natural scrolling
            .max(0.0)
            .min(view.max_scroll_offset.1);

        view.scroll_offset = match step.and_then(|s| s.position) {
            Some((x, y)) => (x.min(view.max_scroll_offset.0), y.min(view.max_scroll_offset.1)),
            None => (new_x, new_y),
        };

        if view.scroll_offset == old_offset {
            return Ok(false);
        }
        let (offset, max) = (view.scroll_offset, view.max_scroll_offset);
        debug!(?id, ?old_offset, new_offset = ?offset, "View scrolled");

        // The frame moves first, from the display list as it stands: scroll
        // is a render-time translate, so nothing has to be laid out for it.
        // The page hears the scroll after that, and the relayout its
        // listeners cause follows with a frame of its own. Until 2026-10-14
        // the order was the reverse, and a wheel event waited for the
        // page's scroll handlers and their relayout (about 500 ms each on
        // eBay search) before anything moved. A failed draw is not the
        // scroll's failure: the frame on record is stale, so the next wake
        // draws it (`render_changed_views`).
        if let Err(e) = self.render_step(id, step) {
            debug!(?id, ?e, "Render at the new scroll offset failed; the next wake draws it");
        } else if self.presenter.is_none() {
            publish(self);
        }
        if let Some(doc) = self.views.get_mut(&id).map(|v| &mut v.doc) {
            if let Some(bindings) = doc.bindings.as_ref().filter(|_| !doc.script_retired) {
                let _loan = forced_reuse::LayoutLoan::new(&mut doc.layout, &doc.lay);
                bindings.set_scroll_state(offset, max);
                // The page hears the scroll, and its observers report.
                bindings.notify_scrolled();
            }
        }
        self.flush_script_dom_writes(id, Some(RelayoutCause::Scroll))?;

        Ok(true)
    }

    /// Scroll by a wheel over a VIEWPORT point: the innermost scroller under
    /// the point that can move that way takes all of it, and the window takes
    /// it when none can. A run of wheels (steps under `WHEEL_GESTURE_HOLD`
    /// apart) stays on what the first one moved while that can still take
    /// the wheel, so a box coming under the pointer does not catch a page's
    /// flick. The moment the held target cannot move for a step, on any
    /// axis, the step is routed as if there were no hold and what it moves
    /// becomes the held target: a box at its end hands on at once, as
    /// Chromium does.
    ///
    /// The hold is for the steps of a gesture only (WHL2): a trackpad's
    /// scroll, which the platform marks with a phase. A wheel on its own (a
    /// mouse's notch) goes to what is under the pointer however soon after
    /// the last one, as in Chrome, and so does the first step of a gesture
    /// after such a wheel. `scroll_at` is a step of a gesture; `wheel_at`
    /// takes which it is.
    ///
    /// Returns true if an offset changed. The frame is presented here, as in
    /// `scroll_view`.
    pub fn scroll_at(
        &mut self,
        id: EngineViewId,
        x: f32,
        y: f32,
        delta_x: f32,
        delta_y: f32,
    ) -> Result<bool, EngineError> {
        self.wheel_at(id, x, y, delta_x, delta_y, true)
    }

    /// A wheel over a viewport point (`scroll_at` has the rules); `gesture`
    /// says whether it is a step of a gesture or a wheel on its own.
    pub fn wheel_at(
        &mut self,
        id: EngineViewId,
        x: f32,
        y: f32,
        delta_x: f32,
        delta_y: f32,
        gesture: bool,
    ) -> Result<bool, EngineError> {
        self.wheel_phase_at(id, x, y, delta_x, delta_y, gesture, false)
    }

    /// [`Engine::wheel_at`] for a wheel the platform says begins a gesture
    /// (`began`): the first wheel of a new scroll sequence, however soon
    /// it follows the last one.
    #[allow(clippy::too_many_arguments)]
    pub fn wheel_phase_at(
        &mut self,
        id: EngineViewId,
        x: f32,
        y: f32,
        delta_x: f32,
        delta_y: f32,
        gesture: bool,
        began: bool,
    ) -> Result<bool, EngineError> {
        self.wheel_with_commit(id, x, y, delta_x, delta_y, gesture, began, None, |_| {})
    }

    #[allow(clippy::too_many_arguments)]
    fn wheel_with_commit(
        &mut self,
        id: EngineViewId,
        x: f32,
        y: f32,
        delta_x: f32,
        delta_y: f32,
        gesture: bool,
        began: bool,
        step: Option<WheelStep>,
        publish: impl FnOnce(&mut Self),
    ) -> Result<bool, EngineError> {
        // The frame log: the input the next frame answers.
        let _input_scope = frame_log::note_wheel(delta_x, delta_y, gesture, began);
        // A gesture that begins starts a new scroll sequence: whatever the
        // last one held (its scroller, its first wheel's fate) is let go,
        // however soon this follows it (R1 on #1121).
        if began {
            if let Some(view) = self.views.get_mut(&id) {
                view.wheel_gesture = None;
            }
        }
        // The page hears the wheel when it has a listener for one
        // (`DomBindings::wants_wheel`); a page with none runs no script
        // here. A listener that is not passive hears it first and may
        // cancel it, and then nothing scrolls. Passive ones hear it after
        // the scroll, at whatever is then under the pointer (WHL1; Chrome
        // for Testing 148). An open `<select>` drop-down keeps the wheel.
        let (listening, blocking) = if self.select_popup_open(id) {
            (false, false)
        } else {
            self.views
                .get(&id)
                .and_then(|v| v.live_bindings())
                .map_or((false, false), |bindings| (bindings.wants_wheel(), bindings.wheel_blocking()))
        };
        // The window already showed this step. Use the absolute position
        // even if the page was blocked longer than the gesture hold time.
        if let Some(request) = step.filter(WheelStep::moved) {
            let current = self.page_commits.get(&id).is_some_and(|frame| request.current(frame));
            let changed = if current && !self.select_popup_open(id) {
                let changed = self.scroll_view_with_commit(id, delta_x, delta_y, step, publish)?;
                if let Some(view) = self.views.get_mut(&id) {
                    view.wheel_gesture = Some(WheelGesture {
                        target: WheelTarget::Window, last: std::time::Instant::now(), rest: (0.0, 0.0), gesture,
                    });
                }
                changed
            } else {
                // A script scroll superseded positions still in the queue.
                false
            };
            if listening {
                self.fire_wheel(id, x, y, delta_x, delta_y, false);
            }
            return Ok(changed);
        }
        if !listening {
            return self.scroll_by_wheel(id, x, y, delta_x, delta_y, gesture, step, publish);
        }
        // WHL3: only the first wheel of a scroll sequence can be cancelled
        // (Chrome): a later step of a gesture whose first step was not
        // cancelled (it scrolled, so the gesture is held) goes after the
        // scroll. A wheel on its own (a mouse's) is always a first.
        let continues = gesture
            && self.views.get(&id).and_then(|v| v.wheel_gesture).is_some_and(|g| {
                g.gesture && g.last.elapsed() < WHEEL_GESTURE_HOLD
            });
        // With no listener that can cancel, the path is not walked.
        let cancelable = blocking
            && !continues
            && self.wheel_target(id, x, y).is_some_and(|target| {
                self.run_listeners(id, target, "wheel", false, |bindings| bindings.wheel_blocks(target))
            });
        if cancelable && !self.fire_wheel(id, x, y, delta_x, delta_y, true) {
            return Ok(false);
        }
        let changed = self.scroll_by_wheel(id, x, y, delta_x, delta_y, gesture, step, publish)?;
        if !cancelable {
            self.fire_wheel(id, x, y, delta_x, delta_y, false);
        }
        Ok(changed)
    }

    /// `scroll_at` without the page's `wheel` event.
    #[allow(clippy::too_many_arguments)]
    fn scroll_by_wheel(
        &mut self,
        id: EngineViewId,
        x: f32,
        y: f32,
        delta_x: f32,
        delta_y: f32,
        gesture: bool,
        step: Option<WheelStep>,
        publish: impl FnOnce(&mut Self),
    ) -> Result<bool, EngineError> {
        // An open `<select>` drop-down takes the wheel.
        if let Some(moved) = self.select_popup_wheel(id, x, y, delta_y) {
            return Ok(moved);
        }
        let view = self.views.get(&id).ok_or(EngineError::ViewNotFound(id))?;
        let recent = view.wheel_gesture.filter(|g| g.last.elapsed() < WHEEL_GESTURE_HOLD);
        // Only a step of a gesture stays on what the step before it moved.
        let held = recent.filter(|g| gesture && g.gesture);
        let held_target = held
            .map(|g| g.target)
            .filter(|&target| Self::wheel_moves(view, target, delta_x, delta_y));
        let target = held_target.unwrap_or_else(|| Self::wheel_target_at(view, x, y, delta_x, delta_y));
        let rest = recent.filter(|g| g.target == target).map_or((0.0, 0.0), |g| g.rest);
        let (changed, rest) = match target {
            WheelTarget::Window => (self.scroll_view_with_commit(id, delta_x, delta_y, step, publish)?, (0.0, 0.0)),
            WheelTarget::Element(node) => self.wheel_element(id, node, delta_x, delta_y, rest)?,
        };
        if let Some(view) = self.views.get_mut(&id) {
            view.wheel_gesture = Some(WheelGesture { target, last: std::time::Instant::now(), rest, gesture });
        }
        Ok(changed)
    }

    /// The element under a viewport point (raw NodeId), for a `wheel`.
    fn wheel_target(&self, id: EngineViewId, x: f32, y: f32) -> Option<usize> {
        let view = self.views.get(&id)?;
        let raw = Self::hit_at(view, x, y)?.node_id?;
        let doc = view.document.as_ref()?;
        let mut node = doc.get_node(rustkit_dom::NodeId::new(raw))?;
        while !node.is_element() {
            node = node.parent()?;
        }
        Some(node.id.raw())
    }

    /// Dispatch `wheel` at the element under a viewport point, with the
    /// engine's scroll deltas as DOM ones (down and right are positive).
    /// Returns false when a listener cancelled it.
    fn fire_wheel(&mut self, id: EngineViewId, x: f32, y: f32, delta_x: f32, delta_y: f32, cancelable: bool) -> bool {
        let Some(target) = self.wheel_target(id, x, y) else {
            return true;
        };
        let (offset_x, offset_y) = self
            .views
            .get(&id)
            .and_then(|view| Self::hit_at(view, x, y))
            .map_or((0.0, 0.0), |hit| (hit.local_x as f64, hit.local_y as f64));
        let data = rustkit_bindings::MouseEventBindingData {
            client_x: x as f64,
            client_y: y as f64,
            screen_x: x as f64,
            screen_y: y as f64,
            offset_x,
            offset_y,
            ..Default::default()
        };
        let not_cancelled = self.run_listeners(id, target, "wheel", true, |bindings| {
            bindings.fire_wheel_event(target, &data, delta_x as f64, -(delta_y as f64), cancelable)
        });
        if let Err(e) = self.flush_script_dom_writes(id, Some(RelayoutCause::Input)) {
            debug!(?id, error = %e, "relayout after wheel event failed");
        }
        not_cancelled
    }

    /// What a new wheel over a point moves: the innermost scroller under the
    /// point that can take it, else the window.
    fn wheel_target_at(view: &ViewState, x: f32, y: f32, delta_x: f32, delta_y: f32) -> WheelTarget {
        let Some(hit) = Self::hit_at(view, x, y) else {
            return WheelTarget::Window;
        };
        hit.scrollers
            .iter()
            .map(|&node| WheelTarget::Element(node))
            .find(|&target| Self::wheel_moves(view, target, delta_x, delta_y))
            .unwrap_or(WheelTarget::Window)
    }

    /// Whether a wheel of this delta moves the target on at least one axis.
    /// A box that is gone from the layout moves on none.
    fn wheel_moves(view: &ViewState, target: WheelTarget, delta_x: f32, delta_y: f32) -> bool {
        let (across, down, (max_x, max_y), (at_x, at_y)) = match target {
            WheelTarget::Window => (true, true, view.max_scroll_offset, view.scroll_offset),
            WheelTarget::Element(node) => {
                let Some(b) = view.layout.as_deref().and_then(|layout| box_of_node(layout, node)) else {
                    return false;
                };
                let (across, down) = b.wheel_axes();
                (across, down, b.element_scroll_max(), b.element_scroll.get())
            }
        };
        // Same signs as `scroll_view` and `wheel_element`.
        let moves_x = across && ((delta_x > 0.0 && at_x < max_x) || (delta_x < 0.0 && at_x > 0.0));
        let moves_y = down && ((delta_y < 0.0 && at_y < max_y) || (delta_y > 0.0 && at_y > 0.0));
        moves_x || moves_y
    }

    /// Move a scroller by a wheel, in whole pixels, and paint it. `rest` is
    /// what the last step left over; returns what this one does.
    fn wheel_element(
        &mut self,
        id: EngineViewId,
        node: usize,
        delta_x: f32,
        delta_y: f32,
        rest: (f32, f32),
    ) -> Result<(bool, (f32, f32)), EngineError> {
        let _hold = wgate::hold("scroll");
        let view = self.views.get(&id).ok_or(EngineError::ViewNotFound(id))?;
        let Some(b) = view.layout.as_deref().and_then(|layout| box_of_node(layout, node)) else {
            return Ok((false, (0.0, 0.0)));
        };
        let (across, down) = b.wheel_axes();
        let (max_x, max_y) = b.element_scroll_max();
        let old = b.element_scroll.get();
        // Same signs as `scroll_view`.
        let exact = (
            if across { (old.0 + rest.0 + delta_x).clamp(0.0, max_x) } else { old.0 },
            if down { (old.1 + rest.1 - delta_y).clamp(0.0, max_y) } else { old.1 },
        );
        let new = (exact.0.round(), exact.1.round());
        let rest = (exact.0 - new.0, exact.1 - new.1);
        if new == old {
            return Ok((false, rest));
        }
        self.store_element_scroll(id, node, new)?;
        Ok((true, rest))
    }

    /// Store a scroller's new offset (already clamped and whole) and paint
    /// it; then the page hears it. As `scroll_view`: the frame first.
    fn store_element_scroll(&mut self, id: EngineViewId, node: usize, new: (f32, f32)) -> Result<(), EngineError> {
        {
            let view = self.views.get(&id).ok_or(EngineError::ViewNotFound(id))?;
            let mut scrolls = view.lay.element_scrolls.borrow_mut();
            scrolls.offsets.insert(node, new);
            scrolls.generation += 1;
        }
        self.relist_after_element_scroll(id, ListBuild::ElementScroll);
        if let Err(e) = self.render(id) {
            debug!(?id, ?e, "Render at the new element scroll failed; the next wake draws it");
        }
        if let Some(bindings) = self.views.get(&id).and_then(|v| v.live_bindings()) {
            bindings.notify_element_scrolled(node);
        }
        self.flush_script_dom_writes(id, Some(RelayoutCause::Scroll))?;
        Ok(())
    }

    /// CH2.E7: where the window or a scroller is scrolled to now.
    fn scroll_of(view: &ViewState, target: WheelTarget) -> Option<(f32, f32)> {
        match target {
            WheelTarget::Window => Some(view.scroll_offset),
            WheelTarget::Element(node) => {
                Some(box_of_node(view.layout.as_deref()?, node)?.element_scroll.get())
            }
        }
    }

    /// CH2.E7: scroll the window or a scroller to `to` (clamped, whole
    /// pixels), as a scrollbar does. True when it moved.
    fn scroll_target_to(&mut self, id: EngineViewId, target: WheelTarget, to: (f32, f32)) -> Result<bool, EngineError> {
        let view = self.views.get(&id).ok_or(EngineError::ViewNotFound(id))?;
        match target {
            WheelTarget::Window => {
                let at = view.scroll_offset;
                // `scroll_view` takes y the other way round.
                self.scroll_view(id, to.0 - at.0, at.1 - to.1)
            }
            WheelTarget::Element(node) => {
                let Some(b) = view.layout.as_deref().and_then(|layout| box_of_node(layout, node)) else {
                    return Ok(false);
                };
                let (max_x, max_y) = b.element_scroll_max();
                let new = (to.0.clamp(0.0, max_x).round(), to.1.clamp(0.0, max_y).round());
                if new == b.element_scroll.get() {
                    return Ok(false);
                }
                self.store_element_scroll(id, node, new)?;
                Ok(true)
            }
        }
    }

    /// CH2.E7: the styled scrollbar part under a VIEWPORT point, and what
    /// it scrolls: the viewport's bar first, then the scrollers under the
    /// point, innermost first. Each scroller's bars are in its own layout
    /// coordinates, which the scrollers around it have moved.
    fn scrollbar_spot_at(view: &ViewState, x: f32, y: f32) -> Option<(WheelTarget, ScrollbarSpot)> {
        let layout = view.layout.as_deref()?;
        let laid = view.laid_with.as_ref().map_or((0, 0), |w| w.size);
        for bar in root_scrollbar_bars(layout, laid, view.scroll_offset, view.max_scroll_offset) {
            if let Some(spot) = spot_on_bar(bar, x, y) {
                return Some((WheelTarget::Window, spot));
            }
        }
        let hit = Self::hit_at(view, x, y)?;
        let page = Self::layout_point(view, Some(&hit), x, y);
        for (i, &node) in hit.scrollers.iter().enumerate() {
            let Some(b) = box_of_node(layout, node) else {
                continue;
            };
            let around = hit.scrollers[i + 1..]
                .iter()
                .filter_map(|&n| box_of_node(layout, n))
                .fold((0.0, 0.0), |at, s| {
                    let o = s.element_scroll.get();
                    (at.0 + o.0, at.1 + o.1)
                });
            let local = (page.0 + around.0, page.1 + around.1);
            for bar in b.scrollbar_bars() {
                if let Some(spot) = spot_on_bar(bar, local.0, local.1) {
                    return Some((WheelTarget::Element(node), spot));
                }
            }
        }
        None
    }

    /// CH2.E7: a primary press on a styled scrollbar. On the thumb it
    /// starts a drag; on the track it pages toward the point, 7/8 of what
    /// is visible (Chrome; the press does not repeat while held here).
    fn press_scrollbar(&mut self, id: EngineViewId, x: f32, y: f32) {
        let Some(view) = self.views.get_mut(&id) else {
            return;
        };
        view.scrollbar_pressed = None;
        let Some((target, spot)) = Self::scrollbar_spot_at(view, x, y) else {
            return;
        };
        let Some(at) = Self::scroll_of(view, target) else {
            return;
        };
        view.scrollbar_pressed = match target {
            WheelTarget::Element(node) => Some(node),
            WheelTarget::Window => view.document.as_ref().and_then(|d| d.document_element()).map(|e| e.id.raw()),
        };
        match spot {
            ScrollbarSpot::Thumb(bar) => {
                let vertical = bar.orientation == rustkit_layout::ScrollbarOrientation::Vertical;
                if let Some(view) = self.views.get_mut(&id) {
                    view.scrollbar_drag = Some(ScrollbarDrag {
                        target,
                        vertical,
                        start_pointer: if vertical { y } else { x },
                        start_scroll: at,
                        scroll_per_px: bar.scroll_per_px,
                    });
                }
            }
            ScrollbarSpot::Track(bar, direction) => {
                let step = rustkit_layout::scroll::page_step(bar.visible) * direction;
                let to = match bar.orientation {
                    rustkit_layout::ScrollbarOrientation::Vertical => (at.0, at.1 + step),
                    rustkit_layout::ScrollbarOrientation::Horizontal => (at.0 + step, at.1),
                };
                if let Err(e) = self.scroll_target_to(id, target, to) {
                    debug!(?id, ?e, "Scrollbar track press failed");
                }
            }
        }
    }

    /// CH2.E7: the pointer moved: a drag in progress follows it, and the
    /// thumb under it takes its `:hover` part.
    fn scrollbar_pointer_moved(&mut self, id: EngineViewId, x: f32, y: f32) {
        let Some(view) = self.views.get(&id) else {
            return;
        };
        if let (Some(drag), true) = (view.scrollbar_drag, view.primary_button_down) {
            let travel = (if drag.vertical { y } else { x }) - drag.start_pointer;
            let by = travel * drag.scroll_per_px;
            let to = if drag.vertical {
                (drag.start_scroll.0, drag.start_scroll.1 + by)
            } else {
                (drag.start_scroll.0 + by, drag.start_scroll.1)
            };
            if let Err(e) = self.scroll_target_to(id, drag.target, to) {
                debug!(?id, ?e, "Scrollbar drag failed");
            }
        }
        let Some(view) = self.views.get(&id) else {
            return;
        };
        let over = match Self::scrollbar_spot_at(view, x, y) {
            Some((target, ScrollbarSpot::Thumb(_))) => Some(target),
            _ => None,
        };
        let over = view.scrollbar_drag.map(|d| d.target).or(over);
        if over == view.scrollbar_hover {
            return;
        }
        let cell_of = |target: WheelTarget| -> Option<&Cell<bool>> {
            let layout = view.layout.as_deref()?;
            match target {
                WheelTarget::Window => Some(&layout.scrollbar_thumb_hovered),
                WheelTarget::Element(node) => Some(&box_of_node(layout, node)?.scrollbar_thumb_hovered),
            }
        };
        if let Some(cell) = view.scrollbar_hover.and_then(cell_of) {
            cell.set(false);
        }
        if let Some(cell) = over.and_then(cell_of) {
            cell.set(true);
        }
        if let Some(view) = self.views.get_mut(&id) {
            view.scrollbar_hover = over;
        }
        self.relist_after_element_scroll(id, ListBuild::Scrollbar);
        if let Err(e) = self.render(id) {
            debug!(?id, ?e, "Render of the thumb's hover failed; the next wake draws it");
        }
    }

    /// Hit-test a click in VIEWPORT coordinates and return the link URL it
    /// resolves to, if any.
    ///
    /// The click point is translated into document coordinates by the
    /// current scroll offset (layout lives in document space; scroll is a
    /// render-time translate; see [`Self::hit_at`] for the fixed boxes it
    /// does not move), then the nearest `<a href>` ancestor's raw
    /// href is resolved against the view's URL. Returns `None` for clicks
    /// that hit no link — including `javascript:` links, which are dropped
    /// at layout time.
    pub fn link_at_point(
        &self,
        id: EngineViewId,
        viewport_x: f32,
        viewport_y: f32,
    ) -> Option<String> {
        let view = self.views.get(&id)?;
        let hit = Self::hit_at(view, viewport_x, viewport_y)?;
        let href = hit.link_href?;
        // Against the document base URL: a `<base href>` counts (NAV-FORMS).
        match view.base_url().as_ref() {
            Some(base) => base.join(&href).ok().map(|u| u.to_string()),
            // No base (e.g. loaded HTML with no URL): only absolute hrefs
            // can navigate.
            None => Url::parse(&href).ok().map(|u| u.to_string()),
        }
    }

    /// Hit-test a click in VIEWPORT coordinates and focus the element under
    /// it if that element is focusable (a form control today).
    ///
    /// Returns the tag name of the newly focused element, or `None` when the
    /// click landed on nothing focusable — in which case focus is CLEARED,
    /// matching the behavior of clicking a page's background. The page's
    /// focus moves with it (`document.activeElement`, `change`, `blur`,
    /// `focus`).
    pub fn focus_at_point(
        &mut self,
        id: EngineViewId,
        viewport_x: f32,
        viewport_y: f32,
    ) -> Option<String> {
        let _hold = wgate::hold("focus");
        self.focus_point(id, viewport_x, viewport_y, PointFocus::Click)
    }

    /// Move the focus for a press, a release or a whole click at VIEWPORT
    /// coordinates (see [`PointFocus`]). Returns the tag of the focused
    /// control afterwards.
    fn focus_point(
        &mut self,
        id: EngineViewId,
        viewport_x: f32,
        viewport_y: f32,
        why: PointFocus,
    ) -> Option<String> {
        let hit_node = Self::hit_at(self.views.get(&id)?, viewport_x, viewport_y).and_then(|h| h.node_id);

        // Resolve focusability against the DOM, not the layout box: a
        // FormControl box type would miss `contenteditable` and tabindex
        // later, and the tag name is what callers want reported.
        let (control, labeled, pointed) = hit_node
            .and_then(|raw| {
                let view = self.views.get(&id)?;
                let doc = view.document.as_ref()?;
                let node = doc.get_node(rustkit_dom::NodeId::new(raw))?;
                // A contenteditable host takes the focus like a control.
                let control = Self::form_control(&node).or_else(|| Self::editing_host_of(&node));
                // A click on a label is a click for the control it labels.
                let labeled = match control {
                    Some(_) => None,
                    None => Self::labeled_control(doc, &node).as_ref().and_then(Self::form_control),
                };
                // CH2.E22: the page's focus also goes to a focusable
                // element that takes no keys (a button, a link), as the
                // oracle's Chrome focuses a clicked button.
                Some((control, labeled, Self::pointer_focus_target(&node)))
            })
            .unwrap_or((None, None, None));
        let focusable = match why {
            PointFocus::Press => control,
            PointFocus::Click => control.or(labeled),
            // Only a label has anything left to do at the release.
            PointFocus::Label => match labeled {
                Some(labeled) => Some(labeled),
                None => return self.focused_tag(id),
            },
        };

        self.set_focus(id, focusable.clone());
        let target = match focusable.as_ref() {
            Some((raw, _)) => Some(*raw),
            None if matches!(why, PointFocus::Label) => None,
            None => pointed,
        };
        // The pointer moved the focus: script's next focus shows the ring
        // only on a control that takes typed text (CH2.E22).
        if target.is_some() {
            if let Some(view) = self.views.get_mut(&id) {
                view.focus_by_pointer = true;
            }
        }
        // The page's focus follows, and has the last word: it refuses a
        // disabled control, and a `focus` or `blur` listener may move the
        // focus again.
        let told = self.views.get(&id).and_then(|v| v.live_bindings()).map(|bindings| {
            if let Err(e) = bindings.set_focus(target) {
                debug!(?id, error = %e, "focus listener threw");
            }
        });
        if told.is_some() {
            if let Err(e) = self.flush_script_dom_writes(id, Some(RelayoutCause::HoverOrFocus)) {
                debug!(?id, error = %e, "relayout after focus events failed");
            }
        } else {
            self.note_page_focus(id, target);
        }
        self.focused_tag(id)
    }

    /// `node` as a control that takes the engine's focus: its raw NodeId
    /// and tag.
    fn form_control(node: &Rc<Node>) -> Option<(usize, String)> {
        match &node.node_type {
            NodeType::Element { tag_name, .. } => {
                let tag = tag_name.to_lowercase();
                matches!(tag.as_str(), "input" | "textarea" | "select").then_some((node.id.raw(), tag))
            }
            _ => None,
        }
    }

    /// The control labeled by the `<label>` that `node` is in (HTML
    /// §4.10.4): the element its `for` names, else the label's first
    /// field in tree order. `None` outside a label, and for a click on a
    /// link or a button inside one (that click is theirs).
    fn labeled_control(doc: &Document, node: &Rc<Node>) -> Option<Rc<Node>> {
        let mut cur = node.clone();
        let label = loop {
            if let NodeType::Element { tag_name, .. } = &cur.node_type {
                match tag_name.to_lowercase().as_str() {
                    "label" => break cur,
                    "a" | "button" => return None,
                    _ => {}
                }
            }
            cur = cur.parent()?;
        };
        if let Some(target) = label.get_attribute("for") {
            return doc.get_element_by_id(target);
        }
        fn first_field(node: &Rc<Node>) -> Option<Rc<Node>> {
            node.children().into_iter().find_map(|child| {
                let hidden = child.get_attribute("type").is_some_and(|t| t.eq_ignore_ascii_case("hidden"));
                match Engine::form_control(&child) {
                    Some(_) if !hidden => Some(child),
                    _ => first_field(&child),
                }
            })
        }
        first_field(&label)
    }

    /// The tag of the focused form control, if one is focused.
    fn focused_tag(&self, id: EngineViewId) -> Option<String> {
        let view = self.views.get(&id)?;
        let node = view.document.as_ref()?.get_node(view.lay.focused_node.get()?)?;
        match &node.node_type {
            NodeType::Element { tag_name, .. } => Some(tag_name.to_lowercase()),
            _ => None,
        }
    }

    /// Follow the page's focus when it moved (script's `focus()`/`blur()`,
    /// or the page's answer to a click): a form control it focused takes
    /// the keys; anything else leaves the engine with nothing focused.
    /// Returns true when the engine's focus changed.
    fn follow_script_focus(&mut self, id: EngineViewId) -> bool {
        let Some(moved) = self
            .views
            .get(&id)
            .and_then(|v| v.live_bindings())
            .and_then(|b| b.take_focus_move())
        else {
            return false;
        };
        let control = moved.and_then(|raw| {
            let doc = self.views.get(&id)?.document.as_ref()?;
            let node = doc.get_node(rustkit_dom::NodeId::new(raw))?;
            match &node.node_type {
                NodeType::Element { tag_name, .. } => {
                    let tag = tag_name.to_lowercase();
                    if matches!(tag.as_str(), "input" | "textarea" | "select") {
                        Some((raw, tag))
                    } else {
                        Self::editing_host_of(&node).filter(|(host, _)| *host == raw)
                    }
                }
                _ => None,
            }
        });
        let before = self.views.get(&id).and_then(|v| v.lay.focused_node.get());
        self.set_focus(id, control);
        // The cascade follows the page's focus, a button's too (CH2.E22).
        let restyles = self.note_page_focus(id, moved);
        restyles || before != self.views.get(&id).and_then(|v| v.lay.focused_node.get())
    }

    /// Make a form control (raw NodeId and tag) the focused node, or
    /// nothing.
    fn set_focus(&mut self, id: EngineViewId, focusable: Option<(usize, String)>) {
        // Seed edit state from the element's authored value the FIRST time it
        // is focused. Re-focusing must not reset what the user has typed, so
        // the seed is guarded by the entry being absent.
        if let Some((raw, ref tag)) = focusable {
            let already_seeded = self
                .views
                .get(&id)
                .map(|v| v.lay.edit_states.borrow().contains_key(&raw))
                .unwrap_or(false);
            if matches!(tag.as_str(), "input" | "textarea") && !already_seeded {
                let seed = self
                    .views
                    .get(&id)
                    .and_then(|v| v.document.as_ref())
                    .and_then(|d| d.get_node(rustkit_dom::NodeId::new(raw)))
                    .map(|node| match &node.node_type {
                        NodeType::Element { attributes, .. } => {
                            if tag == "textarea" {
                                node.text_content()
                            } else {
                                attributes.get("value").cloned().unwrap_or_default()
                            }
                        }
                        _ => String::new(),
                    })
                    .unwrap_or_default();
                let state = rustkit_dom::forms::TextEditState::with_value(seed);
                state.move_to_end(false);
                // Paste and copy rules (input type, maxlength, readonly).
                if let Some(node) = self
                    .views
                    .get(&id)
                    .and_then(|v| v.document.as_ref())
                    .and_then(|d| d.get_node(rustkit_dom::NodeId::new(raw)))
                {
                    state.sync_attributes(&node);
                }
                if let Some(v) = self.views.get_mut(&id) {
                    v.lay.edit_states.borrow_mut().insert(raw, state);
                }
            }
        }

        let Some(view) = self.views.get_mut(&id) else {
            return;
        };
        match focusable {
            Some((raw, tag)) => {
                view.lay.focused_node.set(Some(rustkit_dom::NodeId::new(raw)));
                debug!(?id, %tag, "Focused element");
            }
            None => view.lay.focused_node.set(None),
        }
    }

    /// Deliver a primary-button press at VIEWPORT coordinates to the page:
    /// `pointerdown` then `mousedown` at the element under the point (no
    /// `mousedown` when a listener cancelled the `pointerdown`, or the
    /// point is on a disabled form control), then the
    /// press's default action: the focus moves to the control under the
    /// point, or away from the focused one (UI Events §3.4.5.1). A
    /// listener that cancels either event keeps the focus where it is.
    /// Returns false when a listener cancelled the `mousedown`.
    pub fn mouse_down_at_point(&mut self, id: EngineViewId, viewport_x: f32, viewport_y: f32) -> bool {
        self.mouse_down_with(id, viewport_x, viewport_y, 1, false)
    }

    /// [`Self::mouse_down_at_point`] for the `clicks`-th press of a
    /// multi-click (2 selects a word, 3 a paragraph) and with Shift held
    /// (the selection extends to the point). The press's default action
    /// moves the selection after the focus (`selection.rs`).
    pub fn mouse_down_with(
        &mut self,
        id: EngineViewId,
        viewport_x: f32,
        viewport_y: f32,
        clicks: u32,
        shift: bool,
    ) -> bool {
        let _hold = wgate::hold("press");
        // An open `<select>` drop-down takes the press.
        if let Some(took) = self.select_popup_press(id, viewport_x, viewport_y) {
            return took;
        }
        if let Some(view) = self.views.get_mut(&id) {
            view.press_clicks = clicks;
            view.event_clicks = clicks;
        }
        self.press_scrollbar(id, viewport_x, viewport_y);
        let on_scrollbar = self.views.get(&id).and_then(|v| v.scrollbar_pressed);
        let target = on_scrollbar.or_else(|| self.element_at_point(id, viewport_x, viewport_y));
        if let Some(view) = self.views.get_mut(&id) {
            view.primary_button_down = true;
            view.press_target = target;
        }
        // `:active` from here to the release, wherever the pointer goes.
        let pressed = target.map_or_else(Vec::new, |target| self.element_chain(id, target));
        if let Some(view) = self.views.get_mut(&id) {
            let changed = Self::in_one_chain(&view.lay.active_chain.borrow(), &pressed);
            view.pointer_restyle |= Self::chain_change_restyles(view, |reads| &reads.active, &changed);
            *view.lay.active_chain.borrow_mut() = pressed;
        }
        let suppressed = !self.dispatch_mouse_at_point(id, "pointerdown", viewport_x, viewport_y);
        if let Some(view) = self.views.get_mut(&id) {
            view.compat_mouse_suppressed = suppressed;
        }
        // A disabled form control hears the pointer events and no mouse
        // event (the oracle's Chrome; tools/parity_oracle/disabled_press_log.mjs).
        let not_cancelled = suppressed
            || self.disabled_control_at_point(id, viewport_x, viewport_y)
            || self.dispatch_mouse_at_point(id, "mousedown", viewport_x, viewport_y);
        // A press on a scrollbar moves no focus.
        if !suppressed && not_cancelled && on_scrollbar.is_none() {
            let before = self.press_focus_marks(id);
            self.focus_point(id, viewport_x, viewport_y, PointFocus::Press);
            let after = self.press_focus_marks(id);
            // A press that focused a text control whose focus handler set
            // its selection (`select()`) keeps that selection, as the
            // oracle's Chrome does (CH2.E12); otherwise the press places
            // the caret.
            let focus_handler_selected = after.0 != before.0 && after.1 != before.1 && after.0.is_some();
            if focus_handler_selected {
                if let Some(view) = self.views.get_mut(&id) {
                    view.select_drag = None;
                }
                self.relayout_after_press_focus(id);
            } else {
                self.press_selects(id, viewport_x, viewport_y, clicks, shift);
            }
            // A press on a drop-down `<select>` opens it, as Chrome's
            // does (a cancelled `mousedown` keeps it shut).
            self.open_select_popup_at_press(id, viewport_x, viewport_y);
        }
        // A press the page let through on a draggable element may become
        // a drag (drag_drop.rs).
        self.note_drag_candidate(id, target, !suppressed && not_cancelled, viewport_x, viewport_y);
        if let Some(view) = self.views.get_mut(&id) {
            view.press_settled_focus = true;
        }
        self.settle_pointer_restyle(id);
        not_cancelled
    }

    /// Deliver a pointer move to VIEWPORT coordinates. When the element
    /// under the pointer changed, the page first hears that: `pointerout`
    /// and `pointerleave` where it was, `pointerover` and `pointerenter`
    /// where it is, then the same four as mouse events; the leave and
    /// enter events go to each element left (innermost first) or entered
    /// (outermost first) and do not bubble. Then `pointermove` and
    /// `mousemove` at the element under the pointer. Whatever the
    /// listeners wrote to the DOM is laid out before this returns.
    pub fn mouse_move_at_point(&mut self, id: EngineViewId, viewport_x: f32, viewport_y: f32) {
        let _hold = wgate::hold("move");
        // A drag's moves are drag events only (drag_drop.rs).
        if self.drag_move(id, viewport_x, viewport_y) {
            return;
        }
        // An open `<select>` drop-down takes the pointer.
        if self.select_popup_move(id, viewport_x, viewport_y) {
            return;
        }
        self.scrollbar_pointer_moved(id, viewport_x, viewport_y);
        self.pointer_moved(id, viewport_x, viewport_y, true, false);
        // With the button held, the selection the press started follows.
        self.drag_selects(id, viewport_x, viewport_y);
    }

    /// The pointer left the view: the page hears the out and leave events
    /// of everything it was over, with no `relatedTarget`, at the point it
    /// was last seen.
    pub fn mouse_leave(&mut self, id: EngineViewId) {
        let _hold = wgate::hold("leave");
        self.drag_left_view(id);
        let last = self.views.get(&id).and_then(|view| view.pointer_at);
        if let Some((x, y)) = last {
            self.pointer_moved(id, x, y, false, false);
        }
        if let Some(view) = self.views.get_mut(&id) {
            view.pointer_at = None;
        }
    }

    /// A secondary-button press at VIEWPORT coordinates (CH2.E4), as
    /// Chromium on macOS delivers it: `pointerdown`, `mousedown` (no
    /// `mousedown` when the `pointerdown` was cancelled), then
    /// `contextmenu`, all with `button` 2 and `buttons` 2. The press moves
    /// the focus as a primary one does. When no listener cancelled the
    /// `contextmenu` its default action runs (macOS: the word under the
    /// point is selected, unless a selection is already there) and this
    /// returns true: the browser shows its context menu. The primary
    /// button's state (drag, `:active`, selection drag) is not touched.
    pub fn context_menu_at_point(&mut self, id: EngineViewId, viewport_x: f32, viewport_y: f32) -> bool {
        let _hold = wgate::hold("press");
        if !self.views.contains_key(&id) {
            return false;
        }
        if let Some(view) = self.views.get_mut(&id) {
            view.event_clicks = 1;
        }
        let pointer_ok = self.dispatch_mouse_button(id, "pointerdown", viewport_x, viewport_y, 2, 2);
        let mouse_ok = pointer_ok
            && (self.disabled_control_at_point(id, viewport_x, viewport_y)
                || self.dispatch_mouse_button(id, "mousedown", viewport_x, viewport_y, 2, 2));
        if pointer_ok && mouse_ok {
            self.focus_point(id, viewport_x, viewport_y, PointFocus::Press);
        }
        let shown = self.dispatch_mouse_button(id, "contextmenu", viewport_x, viewport_y, 2, 2);
        if shown && !self.has_ranged_selection(id) {
            self.press_selects(id, viewport_x, viewport_y, 2, false);
            if let Some(view) = self.views.get_mut(&id) {
                view.select_drag = None;
            }
        }
        self.settle_pointer_restyle(id);
        shown
    }

    /// The release of a secondary-button press the browser's menu did not
    /// take (the page cancelled `contextmenu`): `pointerup`, `mouseup`,
    /// `auxclick`, `button` 2 (Chromium 143).
    pub fn context_menu_release(&mut self, id: EngineViewId, viewport_x: f32, viewport_y: f32) {
        let _hold = wgate::hold("click");
        if let Some(view) = self.views.get_mut(&id) {
            view.event_clicks = 1;
        }
        let pointer_ok = self.dispatch_mouse_button(id, "pointerup", viewport_x, viewport_y, 2, 0);
        if !self.disabled_control_at_point(id, viewport_x, viewport_y) {
            if pointer_ok {
                self.dispatch_mouse_button(id, "mouseup", viewport_x, viewport_y, 2, 0);
            }
            self.dispatch_mouse_button(id, "auxclick", viewport_x, viewport_y, 2, 0);
        }
        self.settle_pointer_restyle(id);
    }

    /// Whether the document selection, or the focused field's, spans text.
    fn has_ranged_selection(&self, id: EngineViewId) -> bool {
        let Some(view) = self.views.get(&id) else {
            return false;
        };
        let doc = view.doc_selection.as_ref().is_some_and(|sel| sel.anchor != sel.focus);
        let field = self.focused_text_control(id).is_some_and(|raw| {
            view.lay.edit_states.borrow().get(&raw).is_some_and(|state| {
                let sel = state.selection().normalize();
                sel.start != sel.end
            })
        });
        doc || field
    }

    /// What the window shows for the pointer (CH2.E4): the used cursor of
    /// the box under it and the nearest `title`. `None` when the pointer is
    /// not over the view.
    pub fn hover_feedback(&self, id: EngineViewId) -> Option<HoverFeedback> {
        let view = self.views.get(&id)?;
        let (x, y) = view.pointer_at?;
        let hit = Self::hit_at(view, x, y)?;
        let cursor = match hit.cursor {
            rustkit_css::Cursor::Auto => match &hit.box_type {
                BoxType::Text(_) => "text",
                BoxType::FormControl(
                    rustkit_layout::FormControlType::TextInput { .. }
                    | rustkit_layout::FormControlType::TextArea { .. },
                ) => "text",
                _ => "default",
            },
            other => other.as_str(),
        };
        // HTML §3.2.6.1: the nearest element with a `title`; an empty one
        // stops the search and shows nothing.
        let mut title = None;
        let mut node = hit.node_id.and_then(|raw| view.document.as_ref()?.get_node(rustkit_dom::NodeId::new(raw)));
        while let Some(n) = node {
            if let NodeType::Element { attributes, .. } = &n.node_type {
                if let Some(t) = attributes.get("title") {
                    title = (!t.is_empty()).then(|| t.clone());
                    break;
                }
            }
            node = n.parent();
        }
        Some(HoverFeedback { cursor, title })
    }

    /// [`Self::hover_feedback`] when it differs from what the window was
    /// last told (and record it as told). `Some(None)`: the pointer left.
    pub fn take_hover_change(&mut self, id: EngineViewId) -> Option<Option<HoverFeedback>> {
        let now = self.hover_feedback(id);
        let view = self.views.get_mut(&id)?;
        if view.hover_reported == now {
            return None;
        }
        view.hover_reported = now.clone();
        Some(now)
    }

    /// The pointer is at VIEWPORT coordinates, inside the view or (`inside`
    /// false) just gone from it. `still`: it did not move, the boxes under
    /// it did (`Self::update_hover_after_layout`): the boundary events of
    /// a move when the element under it changed, and no move events.
    fn pointer_moved(&mut self, id: EngineViewId, viewport_x: f32, viewport_y: f32, inside: bool, still: bool) {
        let Some(view) = self.views.get_mut(&id) else {
            return;
        };
        let movement = view
            .pointer_at
            .map_or((0.0, 0.0), |(x, y)| (viewport_x - x, viewport_y - y));
        view.pointer_at = Some((viewport_x, viewport_y));
        view.hover_hit_at = Some((view.frame_generation, view.scroll_offset));
        let buttons = u16::from(view.primary_button_down);
        // The compatibility `mousemove` of a press whose `pointerdown` was
        // cancelled is not fired; the boundary events always are (Pointer
        // Events §11.3).
        let mousemove = !(view.primary_button_down && view.compat_mouse_suppressed);
        // An element and the elements above it, innermost first.
        let chain = |raw: Option<usize>| -> Vec<usize> {
            let mut chain = Vec::new();
            let mut node = raw.and_then(|raw| view.document.as_ref()?.get_node(rustkit_dom::NodeId::new(raw)));
            while let Some(n) = node {
                if n.is_element() {
                    chain.push(n.id.raw());
                }
                node = n.parent();
            }
            chain
        };
        let hit = if inside { Self::hit_at(view, viewport_x, viewport_y) } else { None };
        // The pointer in the coordinates of the boxes under it.
        let (doc_x, doc_y) = Self::layout_point(view, hit.as_ref(), viewport_x, viewport_y);
        let now = chain(hit.and_then(|hit| hit.node_id));
        let before = chain(view.hovered_node);
        let (over, out) = (now.first().copied(), before.first().copied());
        if still && over == out {
            return;
        }
        view.hovered_node = over;
        // `:hover` follows the pointer: when a sheet names it, the page is
        // restyled once the listeners below have run.
        if over != out {
            let changed = Self::in_one_chain(&before, &now);
            view.pointer_restyle |= Self::chain_change_restyles(view, |reads| &reads.hover, &changed);
            *view.lay.hover_chain.borrow_mut() = now.clone();
        }
        // During a drag the page hears drag events, not these
        // (drag_drop.rs); `:hover` above still follows the pointer.
        if view.drag.dragging() {
            self.settle_pointer_restyle(id);
            return;
        }

        // (target, type, relatedTarget)
        let mut events: Vec<(usize, &str, Option<usize>)> = Vec::new();
        if over != out {
            let left: Vec<usize> = before.iter().copied().filter(|n| !now.contains(n)).collect();
            let entered: Vec<usize> = now.iter().rev().copied().filter(|n| !before.contains(n)).collect();
            for [out_type, leave_type, over_type, enter_type] in [
                ["pointerout", "pointerleave", "pointerover", "pointerenter"],
                ["mouseout", "mouseleave", "mouseover", "mouseenter"],
            ] {
                events.extend(out.map(|n| (n, out_type, over)));
                events.extend(left.iter().map(|n| (*n, leave_type, over)));
                events.extend(over.map(|n| (n, over_type, out)));
                events.extend(entered.iter().map(|n| (*n, enter_type, out)));
            }
        }
        if let Some(over) = over.filter(|_| !still) {
            events.push((over, "pointermove", None));
            if mousemove {
                events.push((over, "mousemove", None));
            }
        }
        if events.is_empty() {
            return;
        }
        for (target, event_type, related_target) in events {
            // `offsetX/Y` are from the target's own box, as it is now: an
            // earlier listener may have moved it.
            let origin = self
                .views
                .get(&id)
                .and_then(|v| Self::box_origin(v.layout.as_ref()?, target))
                .unwrap_or((0.0, 0.0));
            let moved = event_type.ends_with("move");
            let data = rustkit_bindings::MouseEventBindingData {
                client_x: viewport_x as f64,
                client_y: viewport_y as f64,
                screen_x: viewport_x as f64,
                screen_y: viewport_y as f64,
                offset_x: (doc_x - origin.0) as f64,
                offset_y: (doc_y - origin.1) as f64,
                button: if event_type.starts_with("pointer") { -1 } else { 0 },
                buttons,
                movement_x: if moved { movement.0 as f64 } else { 0.0 },
                movement_y: if moved { movement.1 as f64 } else { 0.0 },
                related_target,
                ..Default::default()
            };
            self.fire_mouse(id, target, event_type, &data);
        }
        if let Err(e) = self.flush_script_dom_writes(id, Some(RelayoutCause::HoverOrFocus)) {
            debug!(?id, error = %e, "relayout after a mouse move failed");
        }
        self.settle_pointer_restyle(id);
    }

    /// The elements in exactly one of two chains: the ones a pointer change
    /// took `:hover` or `:active` from, or gave it to.
    fn in_one_chain(before: &[usize], now: &[usize]) -> Vec<usize> {
        let left = before.iter().filter(|n| !now.contains(n));
        let entered = now.iter().filter(|n| !before.contains(n));
        left.chain(entered).copied().collect()
    }

    /// Whether some rule of the view's sheets can match differently now
    /// that `changed` (raw NodeIds) gained or lost the pseudo-class `reads`
    /// picks. A restyle is a whole cascade and layout, so a move between
    /// two elements no `:hover` compound can match must not cost one.
    fn chain_change_restyles(
        view: &ViewState,
        reads: fn(&SelectorReads) -> &PointerReads,
        changed: &[usize],
    ) -> bool {
        let index = view.lay.rule_reads.borrow();
        let Some(reads) = index.as_ref().map(|index| reads(&index.reads)) else {
            return false;
        };
        if reads.anywhere {
            return !changed.is_empty();
        }
        changed.iter().any(|raw| !Self::pointer_changes(view, reads, *raw).is_empty())
    }

    /// The elements a rule can restyle from `raw` (raw NodeId) gaining or
    /// losing the pseudo-class `reads` is of, each with how many of its
    /// later siblings the rule reaches: the element itself
    /// ([`Self::change_reach`]) and, for a `:has()` whose argument reads it
    /// on a compound the element matches, every ancestor its subject
    /// compound matches (with the element itself, for a subject between it
    /// and the argument's subject: `:has(.a:hover .b)`).
    fn pointer_changes(view: &ViewState, reads: &PointerReads, raw: usize) -> Vec<(usize, usize)> {
        let mut changes: Vec<(usize, usize)> =
            Self::change_reach(view, reads, raw).map(|reach| (raw, reach)).into_iter().collect();
        if reads.has.is_empty() {
            return changes;
        }
        let Some(node) = view.document.as_ref().and_then(|d| d.get_node(rustkit_dom::NodeId::new(raw))) else {
            return changes;
        };
        let carried = |node: &Rc<Node>, compound: &AncestorCompound| {
            let NodeType::Element { tag_name, attributes, .. } = &node.node_type else {
                return false;
            };
            let classes = element_classes(attributes);
            compound.matches_carried(tag_name, &classes, attributes.get("id"), Some(attributes))
        };
        for has in &reads.has {
            if !has.inner.iter().any(|inner| carried(&node, inner)) {
                continue;
            }
            changes.push((raw, 0));
            let mut up = node.parent();
            while let Some(ancestor) = up {
                if carried(&ancestor, &has.subject) {
                    changes.push((ancestor.id.raw(), has.reach));
                }
                up = ancestor.parent();
            }
        }
        changes
    }

    /// How far a rule can restyle from the element `raw` (raw NodeId)
    /// gaining or losing the pseudo-class `reads` is of: `None` when no
    /// compound with it matches the element by tag, classes and id, else
    /// the most later siblings a matching rule reaches (0: the element and
    /// what is under it only).
    fn change_reach(view: &ViewState, reads: &PointerReads, raw: usize) -> Option<usize> {
        if reads.compounds.is_empty() {
            return None;
        }
        let document = view.document.as_ref()?;
        let Some(node) = document.get_node(rustkit_dom::NodeId::new(raw)) else {
            return Some(0);
        };
        let NodeType::Element { tag_name, attributes, .. } = &node.node_type else {
            return None;
        };
        let classes: Vec<String> = attributes
            .get("class")
            .map(|c| c.split_whitespace().map(|s| s.to_string()).collect())
            .unwrap_or_default();
        reads
            .compounds
            .iter()
            // With its attribute selectors (`[data-x]:hover`, LAT3): an
            // element without the attribute is not one the rule can match.
            .filter(|filed| filed.compound.matches_carried(tag_name, &classes, attributes.get("id"), Some(attributes)))
            .map(|filed| filed.reach)
            .max()
    }

    /// Restyle the view when the hovered or the pressed chain changed, a
    /// sheet reads it, and nothing has built the view since (a listener's
    /// write lays the page out with the new chains already).
    fn settle_pointer_restyle(&mut self, id: EngineViewId) {
        if self.views.get(&id).is_some_and(|view| view.pointer_restyle) {
            if let Err(e) = self.relayout(id) {
                debug!(?id, error = %e, "restyle after a pointer change failed");
            }
        }
    }

    /// Chromium's hover update after layout (CH2.E15): once a frame, when
    /// the boxes or the scroll moved since the pointer was last hit-tested
    /// and the pointer is still over the view, hit-test it again; when the
    /// element under it changed, `:hover` follows (a pointer restyle, the
    /// short path when it changes only paint) and the page hears the
    /// boundary events of a move, with no `pointermove`/`mousemove`
    /// (Chromium 143, `tools/parity_oracle/hover_after_layout_log.mjs`).
    /// Nothing else is done when the same element is under it.
    fn update_hover_after_layout(&mut self, id: EngineViewId) {
        let Some(view) = self.views.get(&id) else {
            return;
        };
        let Some((x, y)) = view.pointer_at else {
            return;
        };
        let frame = (view.frame_generation, view.scroll_offset);
        // A drag's pointer is the drag's (drag_drop.rs); an open drop-down
        // takes the pointer.
        if view.hover_hit_at == Some(frame) || view.drag.dragging() || view.layout.is_none() {
            return;
        }
        if self.select_popup_open(id) {
            return;
        }
        let _hold = wgate::hold("hover_after_layout");
        self.pointer_moved(id, x, y, true, true);
    }

    /// A node of the view's document, by raw NodeId.
    fn node(&self, id: EngineViewId, raw: usize) -> Option<Rc<Node>> {
        self.views.get(&id)?.document.as_ref()?.get_node(rustkit_dom::NodeId::new(raw))
    }

    /// The box under VIEWPORT coordinates in the page as the window shows
    /// it: scrolled, with its `position: fixed` boxes where they are drawn
    /// (`Renderer::set_scroll_offset`). Every pointer path asks here, so what is
    /// clicked is what is seen.
    fn hit_at(view: &ViewState, viewport_x: f32, viewport_y: f32) -> Option<rustkit_layout::HitTestResult> {
        let layout = view.layout.as_ref()?;
        layout.stamp_sticky_shifts(view.scroll_offset);
        let page_point = (viewport_x + view.scroll_offset.0, viewport_y + view.scroll_offset.1);
        // Every pointer move asks here, and finding the fixed boxes visits
        // the whole tree: it is done once, when the layout is stored.
        let hit = match view.held_fixed.as_deref() {
            Some([]) => layout.hit_test(page_point.0, page_point.1),
            Some(held) => layout.hit_test_scrolled_with(viewport_x, viewport_y, view.scroll_offset, held),
            None => layout.hit_test_scrolled(viewport_x, viewport_y, view.scroll_offset),
        };
        // A point of the window always has a target. Where no box is one
        // (`body { pointer-events: none }` under an open menu, whose
        // document listener waits for the press outside it), the root
        // element is, as in Chromium, even when it is `none` itself.
        // The layout's own root box has no node, so a hit that ends on it
        // (every box with a node stepped aside) is the same case.
        let root_element = || Some(view.document.as_ref()?.document_element()?.id.raw());
        match hit {
            Some(hit) if hit.node_id.is_some() => Some(hit),
            Some(mut hit) => {
                hit.node_id = root_element();
                Some(hit)
            }
            None => {
                let in_window = viewport_x >= 0.0
                    && viewport_y >= 0.0
                    && viewport_x < layout.dimensions.border_box().width;
                in_window.then(|| layout.hit_as_root_element(root_element()?, page_point.0, page_point.1))?
            }
        }
    }

    /// VIEWPORT coordinates in the coordinates of the boxes hit there:
    /// the document's, or the window's own inside a fixed box.
    fn layout_point(
        view: &ViewState,
        hit: Option<&rustkit_layout::HitTestResult>,
        viewport_x: f32,
        viewport_y: f32,
    ) -> (f32, f32) {
        if hit.is_some_and(|hit| hit.viewport_fixed) {
            (viewport_x, viewport_y)
        } else {
            (viewport_x + view.scroll_offset.0, viewport_y + view.scroll_offset.1)
        }
    }

    /// The element under VIEWPORT coordinates (a text run's element), as a
    /// raw NodeId.
    fn element_at_point(&self, id: EngineViewId, viewport_x: f32, viewport_y: f32) -> Option<usize> {
        let view = self.views.get(&id)?;
        let hit = Self::hit_at(view, viewport_x, viewport_y)?;
        let mut node = self.node(id, hit.node_id?)?;
        while !node.is_element() {
            node = node.parent()?;
        }
        Some(node.id.raw())
    }

    /// The `<input type=image>` at a VIEWPORT point, and the point from its padding
    /// edge in whole CSS pixels (Chrome 148: a click at (15, 10) on a button at the
    /// origin with a 3px border sends 12 and 7).
    fn image_click_at(&self, id: EngineViewId, viewport_x: f32, viewport_y: f32) -> Option<(usize, i32, i32)> {
        let raw = self.element_at_point(id, viewport_x, viewport_y)?;
        let node = self.node(id, raw)?;
        let is_image = node.tag_name().is_some_and(|t| t.eq_ignore_ascii_case("input"))
            && node.get_attribute("type").is_some_and(|t| t.trim().eq_ignore_ascii_case("image"));
        if !is_image {
            return None;
        }
        // Where the window shows the box: every element scroller above it and the
        // page scroll moved, unless position:fixed holds it to the window (Chrome 148,
        // nav_forms2_cases.json). The offset is from the padding box.
        let view = self.views.get(&id)?;
        let (b, border) = select_popup_engine::viewport_rect_of(view.layout.as_deref()?, raw, view.scroll_offset)?;
        let (outer, pad) = (b.dimensions.border_box(), b.dimensions.padding_box());
        let x = viewport_x - (border.x + pad.x - outer.x);
        let y = viewport_y - (border.y + pad.y - outer.y);
        Some((raw, x.floor().max(0.0) as i32, y.floor().max(0.0) as i32))
    }

    /// An element (raw NodeId) and the elements above it, innermost first.
    fn element_chain(&self, id: EngineViewId, raw: usize) -> Vec<usize> {
        let mut chain = Vec::new();
        let mut node = self.node(id, raw);
        while let Some(n) = node {
            if n.is_element() {
                chain.push(n.id.raw());
            }
            node = n.parent();
        }
        chain
    }

    /// Fire `click` at an element (raw NodeId) for a release at VIEWPORT
    /// coordinates, and lay out what its listeners wrote. Returns false
    /// when a listener cancelled it.
    fn click_element(&mut self, id: EngineViewId, target: usize, viewport_x: f32, viewport_y: f32) -> bool {
        let Some(view) = self.views.get(&id) else {
            return true;
        };
        let origin = view
            .layout
            .as_ref()
            .and_then(|l| Self::box_origin(l, target))
            .unwrap_or((0.0, 0.0));
        let hit = Self::hit_at(view, viewport_x, viewport_y);
        let (doc_x, doc_y) = Self::layout_point(view, hit.as_ref(), viewport_x, viewport_y);
        let data = rustkit_bindings::MouseEventBindingData {
            client_x: viewport_x as f64,
            client_y: viewport_y as f64,
            screen_x: viewport_x as f64,
            screen_y: viewport_y as f64,
            offset_x: (doc_x - origin.0) as f64,
            offset_y: (doc_y - origin.1) as f64,
            ..Default::default()
        };
        let not_cancelled = self.fire_mouse(id, target, "click", &data);
        if let Err(e) = self.flush_script_dom_writes(id, Some(RelayoutCause::Input)) {
            debug!(?id, error = %e, "relayout after a click failed");
        }
        not_cancelled
    }

    /// The padding-box origin of the first box `node` generated, in
    /// document coordinates.
    fn box_origin(b: &LayoutBox, node: usize) -> Option<(f32, f32)> {
        if b.node_id == Some(node) {
            let padding_box = b.dimensions.padding_box();
            return Some((padding_box.x, padding_box.y));
        }
        b.children.iter().find_map(|c| Self::box_origin(c, node))
    }

    /// DIALOGS: show the pages' alerts, confirms and prompts (their frames'
    /// too) with `handler`, from now on, in every view. `None` (the default,
    /// and what a headless capture keeps): none is shown, and each is
    /// answered as cancelled (confirm false, prompt null).
    pub fn set_dialog_handler(&mut self, handler: Option<EngineDialogHandler>) {
        *self.dialogs.borrow_mut() = handler;
    }

    /// The handler view `id`'s bindings ask: the engine's, at the time of
    /// the dialog, cloned out of its slot first (a handler that set another
    /// one would not be holding the slot).
    fn dialog_forwarder(&self, id: EngineViewId) -> rustkit_bindings::DialogHandler {
        let slot = self.dialogs.clone();
        Rc::new(move |request: &DialogRequest| {
            let handler = slot.borrow().clone();
            match handler {
                Some(handler) => handler(id, request),
                None => {
                    debug!(kind = ?request.kind, "Dialog not shown: no dialog handler");
                    DialogAnswer::Dismiss
                }
            }
        })
    }

    /// Deliver a primary-button release at VIEWPORT coordinates: `pointerup`,
    /// `mouseup`, then `click` at the element under the point, then the click's
    /// default actions (focus, link navigation) unless a listener called
    /// `preventDefault()` on the `click`. When the press landed on another
    /// element, the `click` goes to the nearest element both are in (UI
    /// Events §3.5) and no link is followed.
    /// Whatever the listeners wrote to the DOM is laid out before this
    /// returns.
    pub fn click_at_point(&mut self, id: EngineViewId, viewport_x: f32, viewport_y: f32) -> ClickOutcome {
        let _hold = wgate::hold("click");
        // The release of a drag ends it: `drop` and `dragend`, and no
        // `pointerup`, `mouseup` or `click` (drag_drop.rs).
        if let Some(outcome) = self.drag_release(id, viewport_x, viewport_y) {
            return outcome;
        }
        // An open `<select>` drop-down takes the release (and so does the
        // release of a press that closed one).
        if self.select_popup_release(id, viewport_x, viewport_y).is_some() {
            return ClickOutcome { focused: self.focused_tag(id), navigate: None };
        }
        let mut clicks = 1;
        if let Some(view) = self.views.get_mut(&id) {
            view.scrollbar_drag = None;
            view.primary_button_down = false;
            view.select_drag = None;
            clicks = std::mem::replace(&mut view.press_clicks, 1);
            view.event_clicks = clicks;
            let changed = std::mem::take(&mut *view.lay.active_chain.borrow_mut());
            view.pointer_restyle |= Self::chain_change_restyles(view, |reads| &reads.active, &changed);
        }
        self.dispatch_mouse_at_point(id, "pointerup", viewport_x, viewport_y);
        // CH2.E7: the release of a press on a scrollbar is a `mouseup` at
        // the scroller and nothing more: no `click`, no focus (Chrome).
        if self.views.get(&id).is_some_and(|v| v.scrollbar_pressed.is_some()) {
            let suppressed = self
                .views
                .get_mut(&id)
                .is_some_and(|view| std::mem::take(&mut view.compat_mouse_suppressed));
            if !suppressed {
                self.dispatch_mouse_at_point(id, "mouseup", viewport_x, viewport_y);
            }
            if let Some(view) = self.views.get_mut(&id) {
                view.scrollbar_pressed = None;
                view.press_target = None;
                view.press_settled_focus = false;
            }
            self.settle_pointer_restyle(id);
            return ClickOutcome { focused: self.focused_tag(id), navigate: None };
        }
        let suppressed = self
            .views
            .get_mut(&id)
            .is_some_and(|view| std::mem::take(&mut view.compat_mouse_suppressed));
        if !suppressed && !self.disabled_control_at_point(id, viewport_x, viewport_y) {
            self.dispatch_mouse_at_point(id, "mouseup", viewport_x, viewport_y);
        }
        // The focus moved at the press. What is left for the release is a
        // label: its click focuses the control it labels. A release with
        // no press before it (a caller that only clicks) does both here,
        // before `click` fires, so a `click` listener that focuses a field
        // has the last word.
        let pressed = self
            .views
            .get_mut(&id)
            .is_some_and(|view| std::mem::take(&mut view.press_settled_focus));
        let focus = if pressed { PointFocus::Label } else { PointFocus::Click };
        // A press elsewhere: the element the click goes to instead (`None`
        // inside when the two share no element).
        let pressed_on = self.views.get_mut(&id).and_then(|view| view.press_target.take());
        let released_on = self.element_at_point(id, viewport_x, viewport_y);
        let elsewhere = match (pressed_on, released_on) {
            (Some(pressed_on), Some(released_on)) if pressed_on != released_on => {
                let above = self.element_chain(id, released_on);
                Some(self.element_chain(id, pressed_on).into_iter().find(|n| above.contains(n)))
            }
            _ => None,
        };
        if elsewhere.is_none() {
            self.focus_point(id, viewport_x, viewport_y, focus);
        }
        // A submit made outside a click (a timer, a callback) has nobody to
        // navigate for it yet; this click must not pick it up.
        self.take_submit_request(id);
        // An image button this click submits sends where it was hit.
        let image_click = if elsewhere.is_none() { self.image_click_at(id, viewport_x, viewport_y) } else { None };
        if let Some(view) = self.views.get(&id) {
            view.image_click.set(image_click);
        }
        // A disabled form control takes no click from the user: no event,
        // and no default action for anything around it (HTML §4.10.18.5).
        let not_cancelled = match elsewhere {
            None => {
                !self.disabled_control_at_point(id, viewport_x, viewport_y)
                    && self.dispatch_mouse_at_point(id, "click", viewport_x, viewport_y)
            }
            Some(None) => false,
            Some(Some(target)) => {
                !self.node(id, target).is_some_and(Self::in_disabled_control)
                    && self.click_element(id, target, viewport_x, viewport_y)
            }
        };
        // The second click of a double-click: `dblclick` after `click`.
        if clicks == 2 && elsewhere.is_none() && !self.disabled_control_at_point(id, viewport_x, viewport_y) {
            self.dispatch_mouse_at_point(id, "dblclick", viewport_x, viewport_y);
        }
        // The click submitted a form (a submit button's activation, or a
        // listener's `requestSubmit()`) and no `submit` listener cancelled.
        let submitted = self.take_submit_request(id).and_then(|(form, submitter)| {
            let form = self
                .views
                .get(&id)?
                .document
                .as_ref()?
                .get_node(rustkit_dom::NodeId::new(form))?;
            self.form_submission(id, &form, submitter)
                .and_then(|sub| self.submission_here(id, sub))
        });
        if let Some(view) = self.views.get(&id) {
            view.image_click.set(None);
        }
        let focused = self.focused_tag(id);
        // The listeners may have moved or replaced what is under the point;
        // the default action reads the layout they left behind.
        let from_form = submitted.is_some();
        let navigate = if submitted.is_some() {
            submitted
        } else if not_cancelled && elsewhere.is_none() {
            // A press that ended on another element follows no link, not
            // even one both elements are in: Chrome starts a drag of the
            // link there and sends no click at all (oracle probe,
            // 2026-10-04).
            self.follow_link_at_point(id, viewport_x, viewport_y)
        } else {
            None
        };
        // The click's own default action comes after its listeners, so it
        // is the later navigation and the one that happens: a URL a
        // listener assigned on the way is not left for the next turn.
        if navigate.is_some() {
            if let Some(bindings) = self.views.get(&id).and_then(|v| v.live_bindings()) {
                bindings.take_navigation_requests();
                // The dropped request's link policy goes with it.
                bindings.take_navigation_referrer_policy();
            }
        }
        // The embedder loads what the click asked for: it carries this page as its initiator, with the
        // click's user activation and the link's own referrer policy over the page's (a form has none
        // that counts: Chrome 148 ignores its `rel=noreferrer`) (NAV-INITIATOR-METADATA).
        if let Some(url) = &navigate {
            let own = if from_form { None } else { self.link_referrer_policy_at_point(id, viewport_x, viewport_y) };
            self.hold_nav_initiator(id, url, own);
        }
        self.settle_pointer_restyle(id);
        ClickOutcome { focused, navigate }
    }

    /// Whether the point is on a disabled form control (HTML §4.10.18.5):
    /// the nearest control at or above the element hit has `disabled`, or
    /// sits in a `<fieldset disabled>` outside that fieldset's first
    /// `<legend>`.
    fn disabled_control_at_point(&self, id: EngineViewId, viewport_x: f32, viewport_y: f32) -> bool {
        let node = (|| {
            let view = self.views.get(&id)?;
            let hit = Self::hit_at(view, viewport_x, viewport_y)?;
            view.document.as_ref()?.get_node(rustkit_dom::NodeId::new(hit.node_id?))
        })();
        node.is_some_and(Self::in_disabled_control)
    }

    /// Whether `node` is, or is inside, a disabled form control.
    fn in_disabled_control(node: Rc<Node>) -> bool {
        let control = (|| {
            let mut node = node;
            loop {
                if let Some(tag) = node.tag_name() {
                    let tag = tag.to_ascii_lowercase();
                    if matches!(tag.as_str(), "button" | "input" | "select" | "textarea" | "option" | "optgroup") {
                        return Some(node);
                    }
                }
                node = node.parent()?;
            }
        })();
        let Some(control) = control else {
            return false;
        };
        if control.get_attribute("disabled").is_some() {
            return true;
        }
        let is = |node: &Rc<Node>, tag: &str| node.tag_name().is_some_and(|t| t.eq_ignore_ascii_case(tag));
        let mut child = control;
        while let Some(parent) = child.parent() {
            if is(&parent, "fieldset") && parent.get_attribute("disabled").is_some() {
                let first_legend = parent.children().into_iter().find(|c| is(c, "legend"));
                if first_legend.is_none_or(|legend| legend.id != child.id) {
                    return true;
                }
            }
            child = parent;
        }
        false
    }

    /// The default action of a click on a link: the URL to load, or `None`
    /// when there is nothing to load because the link was handled here. A
    /// URL that differs from the document's only in its fragment scrolls
    /// this document, and a `javascript:` URL runs its script.
    fn follow_link_at_point(&mut self, id: EngineViewId, viewport_x: f32, viewport_y: f32) -> Option<String> {
        if let Some(url) = self.link_at_point(id, viewport_x, viewport_y) {
            // A link aimed at another target opens a tab (WINDOW-OPEN): it spends the
            // click's user activation and is queued for `take_open_requests`. A `_blank`
            // link gives no opener unless `rel=opener`; a named target does, unless
            // `rel` says noopener or noreferrer (Chrome 148). It used to load here.
            if let Some((target, rel)) = self.link_target_at_point(id, viewport_x, viewport_y) {
                if opens_elsewhere(&target) {
                    let opener = opener_for(&target, &rel);
                    if let Some(bindings) = self.views.get(&id).and_then(|v| v.live_bindings()) {
                        if bindings.consume_user_activation() {
                            bindings.request_open(&url, opener, "link");
                        } else {
                            bindings.note_blocked_popup(&url);
                        }
                    }
                    return None;
                }
            }
            return match self.fragment_of_this_document(id, &url) {
                Some(target) => {
                    self.navigate_to_fragment(id, target);
                    None
                }
                None => Some(url),
            };
        }
        if let Some(script) = self.javascript_href_at_point(id, viewport_x, viewport_y) {
            if let Err(e) = self.execute_script(id, &script) {
                debug!(?id, ?e, "javascript: link threw");
            }
        }
        None
    }

    /// The `target` and `rel` of the link (`<a href>` or `<area href>`) at a VIEWPORT
    /// point, empty when it has none; `None` when the point is on no link element.
    fn link_target_at_point(&self, id: EngineViewId, viewport_x: f32, viewport_y: f32) -> Option<(String, String)> {
        let raw = self.element_at_point(id, viewport_x, viewport_y)?;
        self.element_chain(id, raw).into_iter().find_map(|n| {
            let node = self.node(id, n)?;
            let tag = node.tag_name()?;
            if !(tag.eq_ignore_ascii_case("a") || tag.eq_ignore_ascii_case("area")) || node.get_attribute("href").is_none() {
                return None;
            }
            let attr = |name: &str| node.get_attribute(name).map(str::to_string).unwrap_or_default();
            Some((attr("target"), attr("rel")))
        })
    }

    /// The referrer policy of the link at a VIEWPORT point, when it has its own: `rel=noreferrer` is
    /// no-referrer, else a valid `referrerpolicy` (Chrome 148, chrome-148.json `/link-noref`, `/link-nrp`,
    /// `/link-origin`).
    fn link_referrer_policy_at_point(&self, id: EngineViewId, viewport_x: f32, viewport_y: f32) -> Option<ReferrerPolicy> {
        let raw = self.element_at_point(id, viewport_x, viewport_y)?;
        self.element_chain(id, raw).into_iter().find_map(|n| {
            let node = self.node(id, n)?;
            let tag = node.tag_name()?;
            if !(tag.eq_ignore_ascii_case("a") || tag.eq_ignore_ascii_case("area")) || node.get_attribute("href").is_none() {
                return None;
            }
            Some(link_referrer_policy(node.get_attribute("rel"), node.get_attribute("referrerpolicy")))
        })?
    }

    /// `url` parsed, when it has a fragment and is otherwise the view's URL.
    fn fragment_of_this_document(&self, id: EngineViewId, url: &str) -> Option<Url> {
        let mut document = self.views.get(&id)?.url.clone()?;
        let target = Url::parse(url).ok()?;
        target.fragment()?;
        let mut bare = target.clone();
        bare.set_fragment(None);
        document.set_fragment(None);
        (bare == document).then_some(target)
    }

    /// Navigate to a fragment of the current document (HTML §7.4.2.3.3,
    /// §7.4.6.4): make `target` the URL and tell script, which scrolls to
    /// what it names (web_scroll.js) and fires `hashchange`.
    fn navigate_to_fragment(&mut self, id: EngineViewId, target: Url) {
        let Some(view) = self.views.get_mut(&id) else {
            return;
        };
        debug!(?id, %target, "Navigating to a fragment");
        // The URL is an argument, not script source.
        let href = target.as_str().to_string();
        view.url = Some(target);
        if let Err(e) = self.execute_host_turn(id, "return __rk.fragmentNavigation(__a[0]);", &[&href]) {
            debug!(?id, ?e, "hashchange listener threw");
        }
    }

    /// A page loaded with a fragment opens at what it names, unless the page
    /// or the user has already moved the window.
    fn scroll_to_loaded_fragment(&mut self, id: EngineViewId) {
        let due = self.views.get(&id).is_some_and(|view| {
            view.scroll_offset == (0.0, 0.0) && view.url.as_ref().is_some_and(|url| url.fragment().is_some())
        });
        if due {
            if let Err(e) = self.execute_host_turn(id, "return __rk.scrollToLocationFragment();", &[]) {
                debug!(?id, ?e, "scroll to the loaded fragment threw");
            }
        }
    }

    /// The top border edge of the first box `node` generated, in document
    /// coordinates.
    #[cfg(test)]
    fn box_top(b: &LayoutBox, node: usize) -> Option<f32> {
        if b.node_id == Some(node) {
            return Some(b.dimensions.border_box().y);
        }
        b.children.iter().find_map(|c| Self::box_top(c, node))
    }

    /// The script of the `javascript:` link under the point, if any. Such
    /// a link has no `link_href` in the layout, so the DOM is asked.
    fn javascript_href_at_point(&self, id: EngineViewId, viewport_x: f32, viewport_y: f32) -> Option<String> {
        let view = self.views.get(&id)?;
        let hit = Self::hit_at(view, viewport_x, viewport_y)?;
        let mut node = view.document.as_ref()?.get_node(rustkit_dom::NodeId::new(hit.node_id?))?;
        loop {
            if let NodeType::Element { tag_name, attributes, .. } = &node.node_type {
                if tag_name.eq_ignore_ascii_case("a") {
                    let href = attributes.get("href")?.trim();
                    let scheme = href.get(.."javascript:".len())?;
                    return scheme
                        .eq_ignore_ascii_case("javascript:")
                        .then(|| String::from_utf8_lossy(&percent_decode(&href[scheme.len()..])).into_owned());
                }
            }
            node = node.parent()?;
        }
    }

    /// Where the page's own script asked this view to go since the last
    /// call: `location.href = url` (and `assign`, `replace`,
    /// `window.location = url`), `link.click()`, `form.submit()`, or a
    /// submit made outside the user's click (a timer's `button.click()` or
    /// `requestSubmit()`). The engine does not navigate; the embedder that
    /// owns the view loads the URL. The live app asks every turn. A capture
    /// never asks, so a page that redirects itself is captured as it was.
    ///
    /// When script asked more than once, the last request of each kind is
    /// kept, and a URL wins over a form.
    pub fn take_script_navigation(&mut self, id: EngineViewId) -> Option<String> {
        self.take_script_navigation_with_replace(id).map(|(url, _)| url)
    }

    /// [`Self::take_script_navigation`], with whether the navigation
    /// replaces the current history entry instead of adding one:
    /// `location.replace()`, `location.reload()`, the document's own URL
    /// again and `<meta http-equiv=refresh>` do, as in Chrome, so Back does
    /// not return to the page that reloaded or refreshed itself.
    pub fn take_script_navigation_with_replace(&mut self, id: EngineViewId) -> Option<(String, bool)> {
        let taken = self.take_script_navigation_inner(id);
        // A link's own referrer policy, taken with its request (an invalid one leaves the page's). It is
        // always taken, so none is left for a later one, and it counts only for a navigation request: a
        // form's submission keeps the page's policy.
        let own = self
            .views
            .get(&id)
            .and_then(|v| v.live_bindings())
            .and_then(|b| b.take_navigation_referrer_policy())
            .and_then(|p| p.parse::<ReferrerPolicy>().ok());
        let (url, replace, requested) = taken?;
        self.hold_nav_initiator(id, &url, own.filter(|_| requested));
        Some((url, replace))
    }

    /// The navigation script asked for, with whether it replaces the entry and whether it was a navigation
    /// request (else a form's submission).
    fn take_script_navigation_inner(&mut self, id: EngineViewId) -> Option<(String, bool, bool)> {
        let bindings = self.views.get(&id)?.live_bindings()?;
        let requested = bindings.take_navigation_requests_with_replace().pop();
        let submit = bindings.take_submit_requests().pop();
        if let Some((url, replace)) = requested {
            return Some((url, replace, true));
        }
        let (form, submitter) = submit?;
        let form = self
            .views
            .get(&id)?
            .document
            .as_ref()?
            .get_node(rustkit_dom::NodeId::new(form))?;
        self.form_submission(id, &form, submitter)
            .and_then(|sub| self.submission_here(id, sub))
            .map(|url| (url, false, false))
    }

    /// Hold who started the navigation to `url` for its load (NAV-INITIATOR-METADATA): this page, its
    /// referrer policy, and whether it has transient user activation now. The embedder loads the URL it
    /// was handed next; any other load (typed, history) has no initiator and reads as the user's.
    /// `own`: the link's referrer policy, over the page's.
    fn hold_nav_initiator(&mut self, id: EngineViewId, url: &str, own: Option<ReferrerPolicy>) {
        let referrer = self.subresource_referrer(id);
        let Some(view) = self.views.get(&id) else { return };
        let (Ok(url), Some(from)) = (Url::parse(url), referrer.url.clone()) else { return };
        let user = view.bindings.as_ref().is_some_and(|b| b.has_transient_activation());
        *view.nav_initiator.borrow_mut() = Some(NavInitiator {
            url,
            from,
            policy: own.unwrap_or(referrer.policy),
            user,
            armed_at: std::time::Instant::now(),
            after_nav: view.navs_begun,
        });
    }

    /// The tabs the page asked to open since the last call, oldest first (WINDOW-OPEN):
    /// `window.open`, and links and forms aimed at another target. Popups refused for
    /// want of a user activation are logged here (`Blocked popup`) and not returned.
    pub fn take_open_requests(&mut self, id: EngineViewId) -> Vec<OpenRequest> {
        let Some(bindings) = self.views.get(&id).and_then(|v| v.live_bindings()) else {
            return Vec::new();
        };
        let (requests, blocked) = bindings.take_open_requests();
        let mut posts = self.views.get(&id).map(|v| std::mem::take(&mut *v.open_posts.borrow_mut())).unwrap_or_default();
        for url in blocked {
            info!(?id, url = %console_log::brief_place(&url), "Blocked popup: no user activation");
        }
        requests
            .into_iter()
            .map(|r| {
                let frames: Vec<String> = r
                    .frames
                    .iter()
                    .take(3)
                    .map(|f| {
                        format!(
                            "{}@{}:{}:{}",
                            f.function.as_deref().unwrap_or("<anonymous>"),
                            console_log::brief_place(&f.at.path),
                            f.at.line,
                            f.at.column
                        )
                    })
                    .collect();
                let initiator = if frames.is_empty() {
                    format!("kind={}", r.kind)
                } else {
                    format!("kind={} frames={}", r.kind, frames.join(" < "))
                };
                let post = (r.kind == "form")
                    .then(|| posts.iter().position(|(url, _)| *url == r.url))
                    .flatten()
                    .map(|at| posts.remove(at).1);
                OpenRequest { url: r.url, opener: r.opener, initiator, post }
            })
            .collect()
    }

    /// A submission's URL when it navigates this page. One aimed at another target is
    /// a new tab instead (WINDOW-OPEN): it spends the page's user activation and is
    /// queued for [`Self::take_open_requests`], or is refused without one, as Chrome 148
    /// does. Its opener follows the form's `rel` as a link's does: none for `_blank`
    /// unless `rel=opener`, one for a named target unless `noopener` or `noreferrer`.
    fn submission_here(&self, id: EngineViewId, sub: rustkit_dom::forms::FormSubmission) -> Option<String> {
        let policy = self.subresource_referrer(id).policy;
        if !opens_elsewhere(&sub.target) {
            return Some(self.arm_submission(id, sub));
        }
        let Some(view) = self.views.get(&id) else {
            return None;
        };
        let Some(bindings) = view.live_bindings() else {
            return None;
        };
        if !bindings.consume_user_activation() {
            bindings.note_blocked_popup(&sub.url);
            return None;
        }
        // A POST goes to the new tab with its body (Chrome 148), armed on this view: the
        // app's single content view loads the new tab's URL next. One that cannot be
        // sent is refused, never turned into a GET without its body.
        let url = sub.url.clone();
        let opener = opener_for(&sub.target, &sub.rel);
        if sub.is_post() {
            let post = match (sub.body.clone(), sub.content_type.clone(), view.url.clone()) {
                (Some(body), Some(content_type), Some(from)) if Url::parse(&url).is_ok() => {
                    OpenPost { body, content_type, from, policy }
                }
                _ => {
                    info!(?id, url = %console_log::brief_place(&url), "Form POST to a new tab refused: no body or page address to send it with");
                    return None;
                }
            };
            view.open_posts.borrow_mut().push((url.clone(), post));
        }
        self.arm_submission(id, sub);
        bindings.request_open(&url, opener, "form");
        None
    }

    /// Arm `post` for the next load of `url` in view `id` (WINDOW-OPEN): for an embedder
    /// that loads a form's new tab ([`OpenRequest::post`]) in a view other than the one
    /// that asked. That load sends the body, its Content-Type, Origin and Referer.
    pub fn arm_open_post(&self, id: EngineViewId, url: &str, post: OpenPost) -> bool {
        let (Some(view), Ok(url)) = (self.views.get(&id), Url::parse(url)) else {
            return false;
        };
        *view.armed_post.borrow_mut() = Some(ArmedPost {
            url,
            body: post.body,
            content_type: post.content_type,
            from: post.from,
            policy: post.policy,
            armed_at: std::time::Instant::now(),
            after_nav: view.navs_begun,
        });
        true
    }

    /// Forget the POST armed for the next load of `url` in view `id` ([`Self::arm_open_post`],
    /// or a form's submission to a new tab): that tab loads in another view (WINDOW-OPEN with a
    /// view per tab). Whether one was armed for `url`.
    pub fn disarm_open_post(&self, id: EngineViewId, url: &str) -> bool {
        let (Some(view), Ok(url)) = (self.views.get(&id), Url::parse(url)) else {
            return false;
        };
        let mut armed = view.armed_post.borrow_mut();
        if armed.as_ref().is_some_and(|post| post.url == url) {
            *armed = None;
            return true;
        }
        false
    }

    /// [`Self::take_script_navigation_with_replace`], with what asked for it: the kind
    /// and the page's innermost frames (NAV-FORMS), for the embedder's log.
    pub fn take_script_navigation_detail(&mut self, id: EngineViewId) -> Option<ScriptNavigation> {
        let (url, replace) = self.take_script_navigation_with_replace(id)?;
        let (navigation, submission) = self
            .views
            .get(&id)
            .and_then(|v| v.live_bindings())
            .map(|b| b.take_navigation_initiators())
            .unwrap_or_default();
        // A URL wins over a form (`take_script_navigation_with_replace`): with a
        // navigation taken, the URL is its.
        let (kind, frames) = match navigation {
            Some((kind, frames)) => (
                match kind.as_str() {
                    "link" => "link",
                    "replace" => "replace",
                    "reload" => "reload",
                    "refresh" => "refresh",
                    "open" => "open",
                    _ => "assign",
                },
                frames,
            ),
            None => ("form", submission.unwrap_or_default()),
        };
        let frames = frames
            .iter()
            .take(3)
            .map(|f| {
                format!(
                    "{}@{}:{}:{}",
                    f.function.as_deref().unwrap_or("<anonymous>"),
                    console_log::brief_place(&f.at.path),
                    f.at.line,
                    f.at.column
                )
            })
            .collect();
        Some(ScriptNavigation { url, replace, kind, frames })
    }

    /// The last form script asked to submit since the previous call, with
    /// its submitter (raw NodeIds).
    fn take_submit_request(&self, id: EngineViewId) -> Option<(usize, Option<usize>)> {
        self.views.get(&id)?.live_bindings()?.take_submit_requests().pop()
    }

    /// Fire one mouse event at the element hit at VIEWPORT coordinates and
    /// flush its DOM writes. Returns false when a listener cancelled it.
    fn dispatch_mouse_at_point(
        &mut self,
        id: EngineViewId,
        event_type: &str,
        viewport_x: f32,
        viewport_y: f32,
    ) -> bool {
        let buttons = if matches!(event_type, "mousedown" | "pointerdown") { 1 } else { 0 };
        self.dispatch_mouse_button(id, event_type, viewport_x, viewport_y, 0, buttons)
    }

    /// [`Self::dispatch_mouse_at_point`] for any button. `detail` is the
    /// click count for a press, release, `click` or `auxclick`, 2 for
    /// `dblclick`, 0 for the rest (Chromium 143, CH2.E4).
    fn dispatch_mouse_button(
        &mut self,
        id: EngineViewId,
        event_type: &str,
        viewport_x: f32,
        viewport_y: f32,
        button: i16,
        buttons: u16,
    ) -> bool {
        let Some(view) = self.views.get_mut(&id) else {
            return true;
        };
        let Some(hit) = Self::hit_at(view, viewport_x, viewport_y) else {
            return true;
        };
        // A text run is hit, but mouse events target its element.
        let target = hit.node_id.and_then(|raw| {
            let doc = view.document.as_ref()?;
            let mut node = doc.get_node(rustkit_dom::NodeId::new(raw))?;
            while !node.is_element() {
                node = node.parent()?;
            }
            Some(node.id.raw())
        });
        // A press on a scrollbar keeps its events on the scroller.
        let Some(target) = view.scrollbar_pressed.or(target) else {
            return true;
        };
        let data = rustkit_bindings::MouseEventBindingData {
            client_x: viewport_x as f64,
            client_y: viewport_y as f64,
            screen_x: viewport_x as f64,
            screen_y: viewport_y as f64,
            offset_x: hit.local_x as f64,
            offset_y: hit.local_y as f64,
            button,
            buttons,
            detail: Some(match event_type {
                "mousedown" | "mouseup" | "click" | "auxclick" => view.event_clicks.max(1),
                "dblclick" => 2,
                _ => 0,
            }),
            ..Default::default()
        };
        let not_cancelled = self.fire_mouse(id, target, event_type, &data);
        if let Err(e) = self.flush_script_dom_writes(id, Some(RelayoutCause::Input)) {
            debug!(?id, error = %e, "relayout after mouse event failed");
        }
        not_cancelled
    }

    /// Fire one mouse event at an element (raw NodeId) and file what its
    /// listeners threw. Returns false when a listener cancelled it. The
    /// caller flushes the DOM writes.
    fn fire_mouse(
        &mut self,
        id: EngineViewId,
        target: usize,
        event_type: &str,
        data: &rustkit_bindings::MouseEventBindingData,
    ) -> bool {
        let not_cancelled = self.run_listeners(id, target, event_type, true, |bindings| {
            bindings.fire_mouse_event(target, event_type, data)
        });
        debug!(?id, event_type, target, not_cancelled, "Mouse event dispatched");
        not_cancelled
    }

    /// Run the listeners of one input event `fire` dispatches, in a live
    /// turn, and file what they threw. `fallback` is the answer when there
    /// is no page, a listener threw, or the document is being left.
    /// `target` (a raw NodeId) is for the log only.
    fn run_listeners<T>(
        &mut self,
        id: EngineViewId,
        target: usize,
        event_type: &str,
        fallback: T,
        fire: impl FnOnce(&DomBindings) -> Result<T, rustkit_bindings::BindingError>,
    ) -> T {
        let Some(view) = self.views.get_mut(&id) else {
            return fallback;
        };
        let Some(bindings) = view.doc.bindings.as_ref().filter(|_| !view.doc.script_retired) else {
            return fallback;
        };
        // The window has asked to leave this document (`navigate`,
        // `load_html`, a reload's cancel): its interrupt word is ALL until
        // the next document commits, and a listener run now is refused at
        // its first opcode. Not dispatched at all: until S2's reopening
        // each refusal was a "stopped at the script budget" line, an
        // over-budget record in the Inspector and a stop note of its own
        // (959 lines in one hand test, all for the page being left). A
        // navigation that ends without a commit lifts the word, and the
        // document hears input again.
        if view.control.stops_all() {
            debug!(?id, event_type, target, "Input event not dispatched: the document is being left");
            return fallback;
        }
        let source = format!("event:{event_type}");
        let _turn = rustkit_js::DiagTurn::enter("live");
        let armed = arm_live_turn(&self.config, bindings);
        let fired = fire(bindings);
        let stopped = end_live_turn(&self.config, armed, bindings, &source);
        let answer = match fired {
            Ok(answer) => answer,
            Err(e) => {
                // A stopped listener's error is the stop itself, which has
                // its own record.
                if stopped.is_none() {
                    let record = ScriptRecord {
                        source: source.clone(),
                        bytes: 0,
                        elapsed_ms: 0,
                        outcome: ScriptOutcome::Threw(e.to_string()),
                    };
                    inspector_glue::log_script(&mut view.doc.script_log, &view.inspector, record);
                }
                fallback
            }
        };
        inspector_glue::drain_reports(bindings, &view.inspector, &mut view.doc.script_log, &source, 0);
        view.doc.script_log.extend(stopped);
        answer
    }

    /// One turn of the live loop for a loaded page: run the timers that came
    /// due in the `elapsed_ms` since the last turn, answer what the page
    /// asked of the network, and lay out what the callbacks wrote.
    ///
    /// The load runs a page's timers once, on a virtual clock up to its
    /// horizon. This is what runs them afterwards: the caller's loop passes
    /// the real time since its last turn and comes back when
    /// [`LivePump::next_timer_ms`] says the next timer is due. Requests go
    /// through the document's own `FetchPolicy`, as they did during the
    /// load; a page with none (`load_html`) has no network.
    /// `true` when an inserted script is queued or its fetch is still out.
    /// Enqueues anything the page prepared since the last take. Does not
    /// run a script and does not wait.
    fn inserted_chain_pending(
        &self,
        id: EngineViewId,
        bindings: &DomBindings,
        loader: &Arc<ResourceLoader>,
        referrer: &SubresourceReferrer,
        inspector: &Arc<Inspector>,
    ) -> bool {
        let Some(inserted) = self.views.get(&id).map(|view| view.live_inserted.clone()) else {
            return false;
        };
        if !script_net::enqueue_inserted_scripts(bindings, loader, referrer, inspector, &inserted) {
            return false;
        }
        inserted.pending()
    }

    /// The views that share `id`'s runtime: a frame's runtime is its parent's (a child realm), so the
    /// frame tree is one unit. Walks up to the top of the tree, then down.
    ///
    /// Only a view's current frames count: after a navigation the old page's frame views stay in
    /// `frames` until `drive_frames` clears them (`frames_nav` still names the old document), and they
    /// belong to a runtime that is gone. Following them would retire the new page with the old one's.
    fn script_tree(&self, id: EngineViewId) -> Vec<EngineViewId> {
        let current = |v: &ViewState| v.frames_nav == v.nav_id;
        let mut top = id;
        while let Some(parent) = self
            .views
            .iter()
            .find(|(_, v)| current(v) && v.frames.values().any(|f| f.view == top))
            .map(|(parent, _)| *parent)
        {
            top = parent;
        }
        let mut all = Vec::new();
        let mut stack = vec![top];
        while let Some(at) = stack.pop() {
            if let Some(view) = self.views.get(&at) {
                all.push(at);
                if current(view) {
                    stack.extend(view.frames.values().map(|f| f.view));
                }
            }
        }
        all
    }

    /// Retire the script of `id` and of every view that shares its runtime.
    fn retire_script(&mut self, id: EngineViewId) {
        for at in self.script_tree(id) {
            if let Some(view) = self.views.get_mut(&at) {
                view.doc.script_retired = true;
            }
        }
    }

    /// A view that set its own flag (the sites that hold the view borrowed) retires the views that share
    /// its runtime, before the next turn runs anything in them.
    fn spread_retirement(&mut self, id: EngineViewId) {
        let tree = self.script_tree(id);
        if tree.iter().any(|at| self.views.get(at).is_some_and(|v| v.doc.script_retired)) {
            for at in tree {
                if let Some(view) = self.views.get_mut(&at) {
                    view.doc.script_retired = true;
                }
            }
        }
    }

    /// A yielded load whose view was retired (a panic in its script): the tail runs no more script, but the
    /// load still ends, `PageLoaded` and all (the page is as loaded as it will get).
    async fn finish_retired_tail(&mut self, id: EngineViewId, nav_id: u64) {
        let Some(view) = self.views.get_mut(&id) else {
            return;
        };
        if view.load_tail != Some(nav_id) {
            return;
        }
        view.load_tail = None;
        if view.nav_id == nav_id {
            view.live_inserted.abandon();
        }
        if let Err(e) = self.publish_yielded_load(id, nav_id).await {
            warn!(?id, error = %e, "A retired view's yielded load failed while it was finishing");
        }
        if let Some(view) = self.views.get(&id) {
            if view.control.loading_nav() == nav_id {
                view.control.end_load(nav_id);
            }
        }
    }

    fn abandon_load_tail(&mut self, id: EngineViewId, nav_id: u64) {
        let Some(view) = self.views.get_mut(&id) else {
            return;
        };
        if view.load_tail != Some(nav_id) {
            return;
        }
        view.load_tail = None;
        // A newer document owns the queue. Retire already dropped the old
        // jobs; abandoning here would cancel the new document's.
        if view.nav_id == nav_id {
            view.live_inserted.abandon();
        }
        view.control.end_load(nav_id);
    }

    fn tail_watch(&self, id: EngineViewId, nav_id: u64) -> Option<NavWatch> {
        let view = self.views.get(&id)?;
        Some(NavWatch {
            canceller: NavCanceller::new(view.control.clone(), view.nav_signal.clone()),
            nav_id,
        })
    }

    fn note_tail_pump(&mut self, id: EngineViewId, found: script_net::Pump) -> bool {
        let Some(view) = self.views.get_mut(&id) else {
            return found.poisoned;
        };
        let inspector = view.inspector.clone();
        let inserted = view.live_inserted.clone();
        Self::absorb_inserted_pump(&mut view.script_log, &inspector, found, &inserted)
    }

    /// One live turn of a parked load: at most one arrived inserted script.
    /// When nothing is left queued, fire `load` and finish the document.
    async fn advance_load_tail(&mut self, id: EngineViewId) {
        let Some(nav_id) = self.views.get(&id).and_then(|view| view.load_tail) else {
            return;
        };
        if self.nav_superseded(id, nav_id) {
            self.abandon_load_tail(id, nav_id);
            return;
        }
        let loader = self.loader.clone();
        let referrer = self.subresource_referrer(id);
        let ready = self
            .views
            .get(&id)
            .is_some_and(|view| view.bindings.is_some());
        if !ready {
            self.abandon_load_tail(id, nav_id);
            return;
        }
        if self.views.get(&id).is_some_and(|view| view.doc.script_retired) {
            self.finish_retired_tail(id, nav_id).await;
            return;
        }
        let Some(view) = self.views.get(&id) else {
            return;
        };
        let Some(bindings) = view.live_bindings() else {
            return;
        };
        let inserted = view.live_inserted.clone();
        let inspector = view.inspector.clone();
        let found = script_net::drive_at_most_one(
            bindings,
            &loader,
            &referrer,
            &inspector,
            &inserted,
            !script_js_exhausted(),
        );
        let poisoned = self.note_tail_pump(id, found);
        if poisoned {
            if let Some(view) = self.views.get_mut(&id) {
                view.doc.script_retired = true;
            }
        }
        if poisoned && !self.nav_superseded(id, nav_id) {
            self.finish_retired_tail(id, nav_id).await;
            return;
        }
        if poisoned || self.nav_superseded(id, nav_id) {
            self.abandon_load_tail(id, nav_id);
            return;
        }
        let idle = self
            .views
            .get(&id)
            .is_some_and(|view| view.load_tail == Some(nav_id) && !view.live_inserted.pending());
        if idle {
            self.complete_load_tail(id, nav_id).await;
        }
    }

    /// The chain is idle. `readyState` becomes `complete`, `window` `load`
    /// fires, then the timer horizon and scripts the load handler inserted.
    /// `PageLoaded` is sent after that, not before.
    ///
    /// This runs inside a live turn, on the window's thread, so it waits
    /// for no answer. What the load handler and the horizon's timers ask
    /// of the network is started by the rest of this turn, as any live
    /// request is, and answered on a later one. Until #727's R1 (H1) the
    /// tail pumped those requests here with the load's 30 s network cap:
    /// a slow beacon from a `load` handler held the window for as long.
    async fn complete_load_tail(&mut self, id: EngineViewId, nav_id: u64) {
        if self.nav_superseded(id, nav_id) {
            self.abandon_load_tail(id, nav_id);
            return;
        }
        let horizon = self.config.timer_horizon_ms;
        let loader = self.loader.clone();
        let referrer = self.subresource_referrer(id);
        let Some(view) = self.views.get_mut(&id) else {
            return;
        };
        if view.load_tail != Some(nav_id) {
            return;
        }
        // A view whose script was retired (a panic in an earlier turn) finishes no more of a load that
        // would run script: the tail is dropped and the load ends.
        if view.doc.script_retired {
            self.abandon_load_tail(id, nav_id);
            return;
        }
        view.load_tail = None;
        let Some(bindings) = view.bindings.take() else {
            view.control.end_load(nav_id);
            return;
        };
        let mut log = std::mem::take(&mut view.script_log);
        let inspector = view.inspector.clone();
        let watch = NavWatch {
            canceller: NavCanceller::new(view.control.clone(), view.nav_signal.clone()),
            nav_id,
        };
        let watch = Some(watch);

        let mut stopped = nav_cancel::cancelled(watch.as_ref());
        let mut tail_panicked = false;
        if !stopped {
            self.refresh_layout_for_script(id, &bindings);
            // E54: the images that have settled hear `load` or `error`
            // before the window's `load` (the live turns since the yield
            // told most of them already). Nothing is waited for here.
            self.note_image_writes_of(id, &bindings);
            let (_, events) = self.image_events_due(id, false);
            if !events.is_empty() {
                let (caught, _) = with_script_js(&bindings, || {
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Self::fire_image_events(&bindings, &events)))
                });
                stopped = caught.is_err();
                tail_panicked |= stopped;
                self.refresh_layout_for_script(id, &bindings);
            }
        }
        if !stopped {
            // The same lines the blocking load logs. A yielded tail used to
            // fire `load` without them, so a live run never showed
            // `source=event:load`.
            info!(source = "event:load", "Running page lifecycle step");
            inspector.lifecycle("load");
            let step_started = std::time::Instant::now();
            let (caught, load_stopped) = with_script_js(&bindings, || {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    #[cfg(test)]
                    timer_turn_tests_hook::at("tail_load");
                    bindings
                        .set_ready_state("complete")
                        .map_err(Self::strip_binding)?;
                    bindings
                        .fire_lifecycle_event(rustkit_bindings::LifecycleTarget::Window, "load")
                        .map_err(Self::strip_binding)
                }))
            });
            if load_stopped {
                log_script_stopped("event:load", step_started.elapsed().as_millis() as u64, take_script_js_overrun());
            }
            // A step that ends in a record of its own has its time there,
            // not in its errors' records too (SCRIPT-TIME-DUP).
            let own_record = !matches!(caught, Ok(Ok(())));
            match caught {
                Ok(Ok(())) => {}
                Ok(Err(message)) => {
                    log_step_threw(&mut log, &inspector, "event:load", step_started.elapsed().as_millis() as u64, message)
                }
                Err(_) => {
                    log.push(ScriptRecord {
                        source: "event:load".into(),
                        bytes: 0,
                        elapsed_ms: step_started.elapsed().as_millis() as u64,
                        outcome: ScriptOutcome::EngineFailed(EngineFailure::Panic),
                    });
                    stopped = true;
                    tail_panicked = true;
                }
            }
            info!(
                source = "event:load",
                elapsed_ms = step_started.elapsed().as_millis() as u64,
                callbacks = 0u32,
                "Page lifecycle step done"
            );
            let step_ms = if own_record { 0 } else { step_started.elapsed().as_millis() as u64 };
            inspector_glue::drain_reports(&bindings, &inspector, &mut log, "event:load", step_ms);
        }
        if !stopped && !self.nav_superseded(id, nav_id) {
            self.refresh_layout_for_script(id, &bindings);
            info!(source = "timers", "Running page lifecycle step");
            let step_started = std::time::Instant::now();
            let mut timer_callbacks = 0u32;
            let (caught, timer_stopped) = with_script_js(&bindings, || {
                let _job = rustkit_js::DiagJob::enter("timer");
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    bindings
                        .run_timers(horizon, MAX_TIMER_CALLBACKS)
                        .map_err(Self::strip_binding)
                }))
            });
            if timer_stopped {
                log_script_stopped("timers", step_started.elapsed().as_millis() as u64, take_script_js_overrun());
            }
            // A step that ends in a record of its own has its time there,
            // not in its errors' records too (SCRIPT-TIME-DUP).
            let own_record = !matches!(caught, Ok(Ok(_)));
            match caught {
                Ok(Ok(ran)) => timer_callbacks = ran,
                Ok(Err(message)) => {
                    log_step_threw(&mut log, &inspector, "timers", step_started.elapsed().as_millis() as u64, message)
                }
                Err(_) => {
                    log.push(ScriptRecord {
                        source: "timers".into(),
                        bytes: 0,
                        elapsed_ms: step_started.elapsed().as_millis() as u64,
                        outcome: ScriptOutcome::EngineFailed(EngineFailure::Panic),
                    });
                    stopped = true;
                    tail_panicked = true;
                }
            }
            info!(
                source = "timers",
                elapsed_ms = step_started.elapsed().as_millis() as u64,
                callbacks = timer_callbacks,
                "Page lifecycle step done"
            );
            let step_ms = if own_record { 0 } else { step_started.elapsed().as_millis() as u64 };
            inspector_glue::drain_reports(&bindings, &inspector, &mut log, "timers", step_ms);
        }
        if !stopped {
            // A script the load handler inserted does not delay `load`,
            // which has already fired. Run one whose body is already here.
            // Not waiting, it never pumps the network.
            let mut no_pump = |_: Option<(u64, u32)>| async { None };
            stopped = self
                .settle_inserted_scripts(
                    id,
                    &bindings,
                    &mut log,
                    &loader,
                    &referrer,
                    &inspector,
                    watch.as_ref(),
                    tokio::time::Instant::now(),
                    !script_js_exhausted(),
                    false,
                    &mut no_pump,
                )
                .await;
        }
        if let Some(view) = self.views.get_mut(&id) {
            log.append(&mut view.script_log);
            view.script_log = log;
            view.bindings = Some(bindings);
        }
        // A panic in a yielded load's image event, `load` listener or timer horizon retires the script;
        // the load itself still finishes (the page is as loaded as it will get), unless a cancel or a
        // newer navigation took it.
        let finish_anyway = tail_panicked && !nav_cancel::cancelled(watch.as_ref());
        if tail_panicked {
            self.retire_script(id);
        }
        if (stopped && !finish_anyway) || self.nav_superseded(id, nav_id) {
            if let Some(view) = self.views.get(&id) {
                if view.nav_id == nav_id {
                    view.live_inserted.abandon();
                }
                if view.control.loading_nav() == nav_id {
                    view.control.end_load(nav_id);
                }
            }
            return;
        }
        if let Err(e) = self.publish_yielded_load(id, nav_id).await {
            warn!(?id, error = %e, "Yielded load failed while it was finishing");
        }
        if let Some(view) = self.views.get(&id) {
            if view.control.loading_nav() == nav_id {
                view.control.end_load(nav_id);
            }
        }
    }

    fn strip_binding(error: rustkit_bindings::BindingError) -> String {
        let message = error.to_string();
        message
            .strip_prefix("JS error: Execution error: ")
            .map(str::to_string)
            .unwrap_or(message)
    }

    /// Images the yielded load's scripts added, then `PageLoaded`.
    ///
    /// Same ending as [`Engine::load_url`]: a cancel or a newer navigation
    /// sends nothing.
    async fn publish_yielded_load(
        &mut self,
        id: EngineViewId,
        nav_id: u64,
    ) -> Result<(), EngineError> {
        if self.nav_superseded(id, nav_id) {
            return Ok(());
        }
        if let Some(view) = self.views.get(&id) {
            let settled = load_lost_a_script(&view.script_log)
                && view
                    .document
                    .as_ref()
                    .is_some_and(|document| document.settle_custom_element_definitions());
            if let (true, Some(bindings)) = (settled, view.live_bindings()) {
                bindings.mark_dirty(DomDirty::Style);
            }
        }
        self.flush_script_dom_writes(id, None)?;
        let Some(watch) = self.tail_watch(id, nav_id) else {
            return Ok(());
        };
        let leaving = self.config.follows_script_navigation
            && self
                .views
                .get(&id)
                .and_then(|view| view.live_bindings())
                .is_some_and(|bindings| bindings.navigation_requested());
        if leaving {
            info!(
                ?id,
                "Page asked to navigate: not waiting for images its scripts added"
            );
        }
        // The images the scripts added are fetched as a live turn's are: no
        // turn waits for them, and the turn they arrive on lays them out.
        // This is the window's thread (#727 R1 H1).
        if !leaving && !watch.is_cancelled() {
            match self.plan_image_loads(id, true) {
                Ok(Some(plan)) if !plan.is_empty() => {
                    if let Some(view) = self.views.get_mut(&id) {
                        view.live_images.extend(Self::start_planned_images(plan));
                    }
                }
                Ok(_) => {}
                Err(e) => warn!(?e, "Failed to load images added by page scripts"),
            }
        }
        if self.nav_superseded(id, nav_id) {
            return Ok(());
        }
        let still_loading = self
            .views
            .get(&id)
            .is_some_and(|view| view.control.end_load(nav_id));
        if !still_loading {
            debug!(?id, nav_id, "Yielded load was cancelled as it finished");
            return Ok(());
        }
        self.scroll_to_loaded_fragment(id);
        // A resize observation held for a frame gets that frame now: no turn may follow.
        if let Err(e) = self.run_held_observation_frame(id) {
            debug!(?id, ?e, "Held resize observation frame failed");
        }
        let view = self
            .views
            .get_mut(&id)
            .ok_or(EngineError::ViewNotFound(id))?;
        view.navigation
            .finish_navigation()
            .map_err(|e| EngineError::NavigationError(e.to_string()))?;
        let url = view
            .url
            .clone()
            .unwrap_or_else(|| Url::parse("about:blank").expect("about:blank parses"));
        let title = view.title.clone();
        if let Some(ref title) = title {
            let _ = self.event_tx.send(EngineEvent::TitleChanged {
                view_id: id,
                title: title.clone(),
            });
        }
        view.inspector
            .emit_with(|inspector| InspectorEvent::LoadFinished {
                url: Some(inspector.url(&url)),
                scripts_over_budget: view
                    .script_log
                    .iter()
                    .filter(|record| record.outcome == ScriptOutcome::OverBudget)
                    .count() as u32,
            });
        let _ = self.event_tx.send(EngineEvent::PageLoaded {
            view_id: id,
            url,
            title: view.title.clone(),
        });
        Ok(())
    }

    /// One live turn that steps the page's clock by `elapsed_ms` of virtual time the page has not
    /// lived through yet (a capture's settle, a test): every timer due inside it runs on that clock,
    /// and what it sets counts from its own due time. The app's loops, whose `elapsed_ms` is real time
    /// that has passed, use [`Self::pump_live_real`].
    pub async fn pump_live(&mut self, id: EngineViewId, elapsed_ms: u64) -> LivePump {
        self.pump_live_on(id, elapsed_ms, false).await
    }

    /// One live turn after `elapsed_ms` of real time: a timer due inside it was held back (a long
    /// task, a late turn), so it runs once, and what it sets (a chain's next link, an interval's next
    /// run) counts from the turn's time, as in Chrome, not from the due time it was held back from
    /// (CLOCK3: a 10 ms chain replayed every link it had missed in one turn).
    pub async fn pump_live_real(&mut self, id: EngineViewId, elapsed_ms: u64) -> LivePump {
        self.pump_live_on(id, elapsed_ms, true).await
    }

    /// [`Self::pump_live_real`] for a turn whose clock kept `fraction_ms` of real time it did not
    /// give the page (the content loop's `LiveClock`): the turn's real instant is that much
    /// earlier than its start, so the timers' clock reads real time (LINKS-SLOW).
    pub async fn pump_live_real_at(&mut self, id: EngineViewId, elapsed_ms: u64, fraction_ms: f64) -> LivePump {
        LIVE_FRACTION_MS.with(|f| f.set(if fraction_ms.is_finite() && fraction_ms > 0.0 { fraction_ms } else { 0.0 }));
        let out = self.pump_live_on(id, elapsed_ms, true).await;
        LIVE_FRACTION_MS.with(|f| f.set(0.0));
        out
    }

    /// Nested browsing contexts, Stage 2: take what this view's document
    /// asked of its iframes and do it. A same-origin `src` (or none:
    /// about:blank) is fetched, parsed and bound in a new realm of the
    /// view's runtime; its classic scripts run in document order, then its
    /// `DOMContentLoaded` and `load`, then `load` at the iframe element.
    /// A cross-origin `src` is not fetched: the frame stays blank and the
    /// element hears `load`; so does a frame with a `sandbox` attribute
    /// (`frame_sandbox_tests`). A frame whose element left, or that is
    /// navigated again, is dropped first. Not here yet (later stages):
    /// layout and paint of the frame, the child's timers and network
    /// (`fetch`/XHR), module scripts, nested frames, the parent's `load`
    /// waiting for its frames.
    /// The URLs of view `id`'s document and of each document above it, from
    /// `id` up to the top page (frames are found through their parents'
    /// `frames`). Its length less one is `id`'s nesting depth.
    fn frame_ancestry_urls(&self, id: EngineViewId) -> Vec<Option<Url>> {
        let mut out = Vec::new();
        let mut cur = Some(id);
        while let Some(at) = cur {
            out.push(self.views.get(&at).and_then(|v| v.doc.url.clone()));
            cur = self
                .views
                .iter()
                .find(|(_, v)| v.frames.values().any(|f| f.view == at))
                .map(|(pid, _)| *pid);
            if out.len() > MAX_FRAME_DEPTH + 1 {
                break;
            }
        }
        out
    }

    async fn drive_frames(&mut self, id: EngineViewId) {
        let loader = self.loader.clone();
        let referrer = self.subresource_referrer(id);
        let (requests, page_url, policy) = {
            let Some(view) = self.views.get_mut(&id) else { return };
            let Some(parent) = view.doc.live_bindings() else { return };
            let mut stale = Vec::new();
            if view.frames_nav != view.nav_id {
                // A new document: the old one's frames went with its runtime.
                stale.extend(view.frames.drain().map(|(_, f)| f.view));
                view.frames_nav = view.nav_id;
                if let Err(e) = parent.scan_frames() {
                    debug!(error = %e, "frames: the scan for the parser's iframes failed");
                }
            }
            let requests = parent.take_frame_requests();
            let out = (requests, view.doc.url.clone(), view.doc.script_policy.clone());
            for fid in stale {
                self.views.remove(&fid);
            }
            out
        };
        let mut changed = false;
        // What decides whether a frame of this document may load at all: its
        // nesting depth and the URLs above it (the requesting document first).
        let ancestry = self.frame_ancestry_urls(id);
        // An idle frames turn: nothing to drain. Spares are built only on one
        // (Atlas ruling C): never inside a drain on the load path.
        let idle = requests.is_empty();
        for request in requests {
            changed |= self.drop_frame(id, request.node);
            let Some(mut target) = request.url.as_deref().and_then(|u| Url::parse(u).ok()) else { continue };
            // A nesting cap, so a chain of frames cannot recurse without end
            // (a stated deviation: Chrome caps the frame count, not the
            // depth). Past it, the floor: no document, no window, one `load`.
            if ancestry.len() > MAX_FRAME_DEPTH {
                if let Some(parent) = parent_of_view(self, id) {
                    let _ = parent.frame_loaded(request.node, false);
                }
                continue;
            }
            // Chrome's recursion check (Blink allows one level of
            // self-reference): a frame whose URL is already the URL of two of
            // the documents above it, fragment aside, is left blank.
            if target.scheme() != "about" {
                let unfragmented = |u: &Url| {
                    let mut u = u.clone();
                    u.set_fragment(None);
                    u
                };
                let wanted = unfragmented(&target);
                let seen = ancestry.iter().flatten().filter(|u| unfragmented(u) == wanted).count();
                if seen >= 2 {
                    target = Url::parse("about:blank").expect("about:blank");
                }
            }
            let blank = target.scheme() == "about";
            let same_origin = page_url.as_ref().is_some_and(|page| page.origin() == target.origin());
            fn parent_of(engine: &Engine, id: EngineViewId) -> Option<&DomBindings> {
                engine.views.get(&id).and_then(|v| v.doc.live_bindings())
            }
            // A frame with a `sandbox` attribute (as it was when the page
            // asked for this navigation) takes the same path, whatever the
            // attribute's tokens: `allow-scripts` and `allow-same-origin`
            // are not acted on in this stage.
            if request.sandbox.is_some() || (!blank && !same_origin) {
                // The cross-origin floor: no request, no document, one `load`.
                if let Some(parent) = parent_of(self, id) {
                    let _ = parent.frame_loaded(request.node, false);
                }
                continue;
            }
            // A spare the page half attached inside the insertion
            // (JETSTREAM-IFRAME-SYNC): adopt it instead of making a child. It
            // is already bound to its about:blank document and is the frame's
            // window; what is left is its size, and the view below.
            let adopted = if request.prebuilt && blank {
                parent_of(self, id).and_then(|parent| parent.take_spare().map(|child| (child, parent.frame_size(request.node))))
            } else {
                None
            };
            // An adopted spare's document was never parsed from a response:
            // it is the blank document plus what script wrote into it since
            // the insertion, and `document.write` already ran those scripts.
            let was_adopted = adopted.is_some();
            let (child, document, target, width, height) = if let Some((child, (width, height))) = adopted {
                let document = child.document();
                let held = parent_of(self, id).is_some_and(|parent| parent.frame_holds_window(request.node));
                let Some(document) = document.filter(|_| held && child.set_dimensions(width, height).is_ok()) else {
                    if let Some(parent) = parent_of(self, id) {
                        parent.drop_child(child);
                    }
                    continue;
                };
                (child, document, target, width, height)
            } else {
            // The document's URL is the response's, after redirects; it is
            // same-origin only when every URL of the chain is the page's
            // origin (one that left and came back is not).
            let (html, target) = if blank {
                ("<html><head></head><body></body></html>".to_string(), target)
            } else {
                let fetched = loader.fetch(referrer.get_for(target.clone(), RequestDestination::Iframe)).await;
                let page_origin = page_url.as_ref().map(|page| page.origin());
                let ours = |url: &Url| page_origin.as_ref().is_some_and(|origin| *origin == url.origin());
                match fetched {
                    Ok(response) if response.redirect_chain.iter().any(|(url, _)| !ours(url)) || !ours(&response.url) => {
                        // The cross-origin floor, as for a cross-origin `src`.
                        if let Some(parent) = parent_of(self, id) {
                            let _ = parent.frame_loaded(request.node, false);
                        }
                        continue;
                    }
                    Ok(response) if response.ok() => {
                        let url = response.url.clone();
                        let essence = response.content_type.as_ref().map(|m| m.essence_str().to_ascii_lowercase());
                        let kind = FrameDocumentKind::of(essence.as_deref());
                        if kind == FrameDocumentKind::Download {
                            // Chrome downloads it: the frame keeps its
                            // initial document and hears no `load`.
                            continue;
                        }
                        let body = response.text().await.unwrap_or_default();
                        (kind.markup(body, &url), url)
                    }
                    Ok(response) => (String::new(), response.url.clone()),
                    // No response to decide on (the loader refused a
                    // redirect, or the request failed): the floor too.
                    Err(_) => {
                        if let Some(parent) = parent_of(self, id) {
                            let _ = parent.frame_loaded(request.node, false);
                        }
                        continue;
                    }
                }
            };
            // With the engine's scripting setting, as the top-level load
            // parses (HTML §13.2.3.5: `<noscript>` content is text).
            let Ok(document) = Document::parse_html_scripted(&html, self.config.javascript_enabled) else {
                if let Some(parent) = parent_of(self, id) {
                    let _ = parent.frame_loaded(request.node, false);
                }
                continue;
            };
            let document = Rc::new(document);
            let Some((child, (width, height))) = parent_of(self, id).and_then(|parent| {
                let child = parent.new_child().ok()?;
                Some((child, parent.frame_size(request.node)))
            }) else {
                continue;
            };
            // A frame's own frames are browsing contexts too (with nested
            // contexts on, as the top page's are): a frame made inside a
            // frame gets a window, as in Chrome (JetStream's `magicframe`).
            let bound = child
                .set_document(document.clone())
                .and_then(|_| child.set_location(&target))
                .and_then(|_| child.set_dimensions(width, height))
                .and_then(|_| child.enable_net_bridge())
                .and_then(|_| if self.config.nested_contexts { child.enable_frames() } else { Ok(()) })
                // A frame's realm has WebAssembly too, with the flag on.
                .and_then(|_| if self.config.webassembly { child.enable_webassembly() } else { Ok(()) });
            if bound.is_ok() && blank {
                if let Some(parent) = parent_of(self, id) {
                    child.inherit_origin_from(parent);
                }
            }
            let attached = bound.is_ok()
                && parent_of(self, id).is_some_and(|parent| matches!(parent.attach_frame(request.node, &child), Ok(true)));
            if !attached {
                if let Some(parent) = parent_of(self, id) {
                    parent.drop_child(child);
                }
                continue;
            }
            (child, document, target, width, height)
            };
            // The frame's own page state, offscreen, at its viewport.
            let bounds = Bounds { x: 0, y: 0, width: width.round().max(1.0) as u32, height: height.round().max(1.0) as u32 };
            let Ok(fid) = self.insert_offscreen_view(bounds) else {
                if let Some(parent) = parent_of(self, id) {
                    parent.drop_child(child);
                }
                continue;
            };
            child.set_canvas_text_measurer(Some(canvas_paint::text_measurer()));
            child.set_media_can_play(Some(Box::new(media::can_play_type)));
            child.set_media_playback(self.media_backend.is_some());
            // The images its canvases draw: what the frame's own image loads
            // put in the engine's image store, as for a top-level page.
            child.set_canvas_image_loader(Some(canvas_paint::image_loader(self.lctx.image_manager.clone(), self.lctx.canvas_svgs.clone())));
            // What a top-level page's bindings are given at load, for the
            // frame's: the engine's selector matcher (without it script's
            // `querySelector` fell back to the bindings' own, which does not
            // look inside a shadow tree), the microtask cap, and the view's
            // interrupt word, so a stop reaches a script running in a frame.
            child.set_armed_max_job_iterations(armed_microtask_job_cap(&self.config));
            let lay = self.views.get(&fid).map(|view| view.lay.clone());
            child.set_selector_matcher(Rc::new(move |node, selector, checked| {
                let _focus = lay
                    .as_ref()
                    .filter(|_| selector.contains(":focus"))
                    .map(|lay| WalkFocusScope::enter(lay.focus_chain.borrow().clone(), lay.focus_visible.get()));
                SelectorMatcher.node_matches(node, selector, checked)
            }));
            if let Some(control) = self.views.get(&id).map(|view| view.control.clone()) {
                child.set_view_control(Some(control));
            }
            self.attach_editing(fid, &child);
            if let Some(frame) = self.views.get_mut(&fid) {
                frame.canvases = Some(child.canvas_source());
                frame.doc.url = Some(target.clone());
                frame.doc.document = Some(document.clone());
                frame.doc.script_policy = policy.clone();
                frame.announced_viewport = Some((bounds.width, bounds.height));
                // Not yet scanned for its markup frames: the first turn of
                // this view scans (`drive_frames` scans when the two differ),
                // so a frame's own `<iframe>` in its markup is requested.
                frame.frames_nav = frame.nav_id.wrapping_add(1);
            }
            // The frame's linked stylesheets, before its scripts and its
            // `load`, as a page's are before its own: what the parent's
            // `load` handler measures in the frame is styled (Chrome 148,
            // docs/diagnostics/2026-11-15/frame_style_cft148.json). A sheet
            // over the subresource budget lands on a live turn, as a page's.
            // Nothing of the page runs during this wait (the tree's one
            // loop is here), so the frame cannot be navigated under it; a
            // later request for the element drops this view and its sheets
            // with it. The wait ends at the subresource budget.
            match self.load_external_stylesheets_slotted(fid).await {
                Ok((links, fetched, late)) => {
                    if let Some(frame) = self.views.get_mut(&fid) {
                        frame.sheet_links = links;
                        frame.fetched_sheets = fetched;
                        frame.live_sheets = late;
                        frame.rebuild_link_sheets();
                    }
                }
                // The live turn's link check asks for them again.
                Err(e) => debug!(error = %e, "frames: the frame's stylesheets were not loaded before its scripts"),
            }
            // The child's classic scripts, in document order: none for an
            // adopted spare (above), whose written scripts ran in `write`.
            // The engine's own question (not a page script: nothing of it
            // is announced to the frame's page).
            let listed = if was_adopted {
                Ok(rustkit_js::JsValue::String("[]".into()))
            } else {
                child.evaluate(
                "JSON.stringify(Array.prototype.map.call(document.querySelectorAll('script'), function (s) { \
                   var t = (s.getAttribute('type') || '').trim().toLowerCase(); \
                   return [s.getAttribute('src'), s.textContent, t === 'module' ? 'module' : (t === '' || /javascript|ecmascript/.test(t)) ? 'classic' : '']; }))",
                )
            };
            let scripts: Vec<(Option<String>, String, String)> = match listed {
                Ok(rustkit_js::JsValue::String(json)) => serde_json::from_str(&json).unwrap_or_default(),
                _ => Vec::new(),
            };
            // Module scripts are deferred: after the classic ones, in order.
            let mut modules: Vec<(String, String)> = Vec::new();
            for (index, (src, text, kind)) in scripts.into_iter().enumerate() {
                if kind.is_empty() {
                    continue;
                }
                let is_module = kind == "module";
                let (source, name) = match src {
                    Some(src) => {
                        let Ok(url) = target.join(&src) else { continue };
                        if url.origin() != target.origin() {
                            continue;
                        }
                        let fetched = loader.fetch(referrer.get_for(url.clone(), RequestDestination::Script)).await;
                        match fetched {
                            Ok(response) if response.ok() => {
                                // What its `error` events may say, from where it was served in the end.
                                child.register_script(url.as_str(), url.as_str(), script_error_detail::of_response(Some(&target), &response));
                                (response.text().await.unwrap_or_default(), url.to_string())
                            }
                            _ => continue,
                        }
                    }
                    None => {
                        let name = if is_module { format!("{target}#inline-module-{}", index + 1) } else { format!("frame-inline#{}", index + 1) };
                        // The frame's own code.
                        child.register_script(&name, target.as_str(), false);
                        (text, name)
                    }
                };
                if is_module {
                    modules.push((name, source));
                    continue;
                }
                if let Err(e) = child.evaluate_named(&source, &name) {
                    debug!(error = %e, "frames: a child script threw");
                }
            }
            if !modules.is_empty() {
                // The module map and base are the runtime's: the frame's
                // graph is loaded with the frame's URL as base, then the
                // page's base is put back.
                child.set_module_base(target.as_str());
                for (url, source) in modules {
                    let Ok(handle) = child.begin_module(&url, &source) else { continue };
                    for _ in 0..64 {
                        let wanted = child.take_module_requests();
                        if wanted.is_empty() {
                            break;
                        }
                        for requested in wanted {
                            let outcome = match Url::parse(&requested) {
                                Ok(u) if u.origin() == target.origin() => {
                                    match loader.fetch(referrer.get_for(u.clone(), RequestDestination::Script)).await {
                                        Ok(response) if response.ok() => {
                                            let final_url = response.url.to_string();
                                            response
                                                .text()
                                                .await
                                                .map(|source| rustkit_js::FetchedModule { final_url, source })
                                                .map_err(|e| e.to_string())
                                        }
                                        Ok(response) => Err(format!("status {}", response.status.as_u16())),
                                        Err(e) => Err(e.to_string()),
                                    }
                                }
                                _ => Err("not same-origin with the frame".to_string()),
                            };
                            child.supply_module(&requested, outcome);
                        }
                    }
                    if let rustkit_js::ModuleState::Failed(why) | rustkit_js::ModuleState::Threw(why) = child.poll_module(&handle) {
                        debug!(module = %url, %why, "frames: a child module did not run");
                    }
                }
                if let Some(page) = &page_url {
                    child.set_module_base(page.as_str());
                }
            }
            if let Some(frame) = self.views.get_mut(&fid) {
                // The frame's first layout starts its animations: at the timeline's time now,
                // not at the tree clock's zero, before the frame was made (TIMELINE2).
                frame.doc.lay.animations.borrow_mut().clock_ms = child.animation_clock_ms();
                frame.doc.bindings = Some(child);
            }
            if let Err(e) = self.relayout_for(fid, RelayoutCause::InitialLoad) {
                debug!(error = %e, "frames: the frame's first layout failed");
            }
            if let Some(child) = self.views.get(&fid).and_then(|v| v.doc.live_bindings()) {
                let _ = child.fire_lifecycle_event(rustkit_bindings::LifecycleTarget::Document, "DOMContentLoaded");
                let _ = child.fire_lifecycle_event(rustkit_bindings::LifecycleTarget::Window, "DOMContentLoaded");
                let _ = child.fire_lifecycle_event(rustkit_bindings::LifecycleTarget::Window, "load");
            }
            if let Some(view) = self.views.get_mut(&id) {
                view.frames.insert(request.node, FrameState { view: fid, url: target, scroll_index: Default::default() });
            }
            // The initial about:blank of a frame nothing listened to at
            // its insertion: Chrome fired that `load` inside the insertion,
            // so a handler set since must not hear it now.
            if !request.quiet {
                if let Some(parent) = parent_of(self, id) {
                    let _ = parent.frame_loaded(request.node, request.initial);
                }
            }
            changed = true;
        }
        if changed {
            if let Err(e) = self.relayout_for(id, RelayoutCause::Timer) {
                debug!(error = %e, "frames: the parent's layout after a frame change failed");
            }
        }
        if idle {
            self.refill_spare(id);
        }
    }

    /// Give view `id`'s document a spare child if it should hold one and does
    /// not (JETSTREAM-IFRAME-SYNC [R1]): a document that has frames, or is
    /// itself a frame, within the nesting cap. Built OFF the load path (Atlas
    /// ruling C, after the [R5] measurement: one spare is ~134 ms and ~13 MB):
    /// only on an idle frames turn (no request drained in it) after the
    /// document's window `load`, so never inside a load-path drain. A frame
    /// inserted by script before then attaches late (pinned by a test); a
    /// frameless page never pays for one. The spare is a
    /// child exactly as the drain makes one for an about:blank frame, and it
    /// belongs to this document: a navigation replaces the document's
    /// bindings, and the spare goes with them ([R2]).
    ///
    /// Every outcome is one `debug!` line on target `frames_spare`
    /// (`RUST_LOG=frames_spare=debug`), with `outcome` = `built`, or the
    /// early return's reason: what shows a page's spare work, or that it
    /// had none.
    fn refill_spare(&mut self, id: EngineViewId) {
        if !self.config.frame_spares {
            debug!(target: "frames_spare", outcome = "off");
            return;
        }
        let Some(view) = self.views.get(&id) else { return };
        let Some(parent) = view.doc.live_bindings() else { return };
        if parent.has_spare() {
            debug!(target: "frames_spare", outcome = "held");
            return;
        }
        if !parent.window_loaded() {
            debug!(target: "frames_spare", outcome = "before_load");
            return;
        }
        let ancestry = self.frame_ancestry_urls(id);
        let depth = ancestry.len();
        // SPARE-COST: a frame document gets one only while it shows
        // about:blank (JetStream's `#magic`, filled by script and read at
        // once; a spare's own spare). A URL document gets one once it has
        // frames, as a top-level page does: before that, its first frame
        // attaches at the drain. Every Speedometer workload is a frameless
        // URL document in a frame, and built a spare it never used.
        let blank = ancestry.first().is_none_or(|url| url.as_ref().is_none_or(|u| u.scheme() == "about"));
        let wanted = !view.frames.is_empty() || (depth > 1 && blank);
        if !wanted {
            debug!(target: "frames_spare", outcome = "not_wanted");
            return;
        }
        if depth >= MAX_FRAME_DEPTH {
            debug!(target: "frames_spare", outcome = "too_deep");
            return;
        }
        let started = std::time::Instant::now();
        let Ok(child) = parent.new_child() else { return };
        let built = Document::parse_html_scripted("<html><head></head><body></body></html>", self.config.javascript_enabled)
            .ok()
            .zip(Url::parse("about:blank").ok());
        let Some((document, blank)) = built else {
            parent.drop_child(child);
            return;
        };
        let bound = child
            .set_document(Rc::new(document))
            .and_then(|_| child.set_location(&blank))
            .and_then(|_| child.enable_net_bridge())
            .and_then(|_| child.enable_frames())
            // As the drain's frames do: a spare becomes a frame's realm.
            .and_then(|_| if self.config.webassembly { child.enable_webassembly() } else { Ok(()) });
        if bound.is_err() {
            parent.drop_child(child);
            return;
        }
        child.inherit_origin_from(parent);
        match parent.offer_spare(child) {
            Ok(true) => {
                debug!(target: "frames_spare", outcome = "built");
                use std::sync::atomic::Ordering::Relaxed;
                let built = SPARES_BUILT.fetch_add(1, Relaxed) + 1;
                let took = started.elapsed().as_micros() as u64;
                let us = SPARE_BUILD_US.fetch_add(took, Relaxed) + took;
                // Running totals, the stress harness's `frame_spares` (tools/stress/run.py, log_spares).
                info!("frames spare built: total {} in {:.1} ms", built, us as f64 / 1000.0);
            }
            Ok(false) => debug!(target: "frames_spare", outcome = "refused"),
            Err(e) => debug!(target: "frames_spare", outcome = "refused", error = %e),
        }
    }

    /// Drop the frame of iframe `node` of view `id`, if it has one: its
    /// offscreen view goes, and its realm with it.
    fn drop_frame(&mut self, id: EngineViewId, node: usize) -> bool {
        let Some(frame) = self.views.get_mut(&id).and_then(|v| v.frames.remove(&node)) else { return false };
        let child = self.views.remove(&frame.view).and_then(|mut v| v.doc.bindings.take());
        if let (Some(child), Some(parent)) = (child, self.views.get(&id).and_then(|v| v.doc.live_bindings())) {
            parent.drop_child(child);
        }
        true
    }

    /// The frames' own live turns, after the parent's frame requests: each
    /// frame's timers, animation frames, script network and relayouts. The
    /// parent is laid out again when a frame was (its paint includes the
    /// frame's).
    async fn pump_frames(&mut self, id: EngineViewId, elapsed_ms: u64, real_clock: bool) -> LivePump {
        let frames: Vec<EngineViewId> = self
            .views
            .get(&id)
            .map(|v| v.frames.values().map(|f| f.view).collect())
            .unwrap_or_default();
        let mut all = LivePump::default();
        for fid in frames {
            let turn = Box::pin(self.pump_live_on(fid, elapsed_ms, real_clock)).await;
            all.relaid_out |= turn.relaid_out;
            all.in_flight += turn.in_flight;
            all.next_timer_ms = match (all.next_timer_ms, turn.next_timer_ms) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
        }
        if all.relaid_out {
            // NO-MUTATION-RELAYOUT: the parent's paint includes its frames', and that is all that
            // changed: paint it again over its laid-out boxes. Anything else pending for it (a
            // mutation of its own, a resize) still takes the relayout.
            match self.repaint_over_layout(id) {
                Ok(true) => {}
                _ => {
                    if let Err(e) = self.relayout_for(id, RelayoutCause::Timer) {
                        debug!(error = %e, "frames: the parent's layout after a frame's failed");
                    }
                }
            }
        }
        all
    }

    /// NO-MUTATION-RELAYOUT: build view `id`'s display list again over the boxes it last laid out
    /// and paint it, with no build and no layout: what a parent needs when only its frames' paint
    /// changed (`display_list_for` splices each frame's current list in at its iframe). `false` when
    /// the view needs a relayout instead: nothing laid out yet, a relayout or restyle pending, or its
    /// size changed (the same guards as `paint_animation_frame`).
    fn repaint_over_layout(&mut self, id: EngineViewId) -> Result<bool, EngineError> {
        let Some(view) = self.views.get(&id) else {
            return Ok(false);
        };
        let (Some(_), Some(laid), Some(_)) = (view.laid_with.as_ref(), view.layout.clone(), view.display_list.as_ref())
        else {
            return Ok(false);
        };
        if !view.relayout_pending.is_empty() || view.pending_dirty.is_some() || view.pointer_restyle {
            return Ok(false);
        }
        let size = match view.headless_bounds {
            Some(b) => (b.width, b.height),
            None => match self.presenter.as_mut().map(|p| p.host_bounds(self.views[&id].viewhost_id)) {
                Some(Ok(b)) => (b.width, b.height),
                _ => return Ok(false),
            },
        };
        if self.views[&id].laid_with.as_ref().is_some_and(|w| w.size != size) {
            return Ok(false);
        }
        let display_list = self.display_list_for(id, &laid, ListBuild::ChildFrame);
        let view = self.views.get_mut(&id).ok_or(EngineError::ViewNotFound(id))?;
        view.display_list = Some(Arc::new(display_list));
        view.animation_list_behind = false;
        // The images this list paints are the ones laid out, as for an animation frame.
        let planned = view.images_planned_for == view.frame_generation;
        view.frame_generation += 1;
        if planned {
            view.images_planned_for = view.frame_generation;
        }
        view.relayout_stats.layouts_skipped = view.relayout_stats.layouts_skipped.saturating_add(1);
        self.render(id)?;
        Ok(true)
    }

    /// One live turn of view `id` and, with nested browsing contexts on,
    /// of its frames first: what the page asked of its iframes is done,
    /// each frame takes its own turn, then the page takes its. What the
    /// frames still need joins the answer, because nothing else wakes the
    /// loop for them: a frame's next timer, its requests that are out, and a
    /// frame request the page made during this turn (a `load` handler that
    /// sets `src` again: Speedometer's runner between workloads) ask for the
    /// next turn at once. `real_clock`: see [`Self::pump_live_real`]; the
    /// tree's turn is on one clock, so its frames' turns take the same.
    async fn pump_live_on(&mut self, id: EngineViewId, elapsed_ms: u64, real_clock: bool) -> LivePump {
        self.spread_retirement(id);
        let out = self.pump_live_on_turns(id, elapsed_ms, real_clock).await;
        // A panic in this view's turn retires the views that share its runtime now, not at the next
        // pump: an input event into a frame in between must not run script in the panicked runtime.
        self.spread_retirement(id);
        out
    }

    async fn pump_live_on_turns(&mut self, id: EngineViewId, elapsed_ms: u64, real_clock: bool) -> LivePump {
        rustkit_flight::fr_event!(TurnStart, id.0, elapsed_ms, if real_clock { "real" } else { "live" });
        let _flight_end = FlightEndOnDrop(rustkit_flight::Kind::TurnEnd, id.0, std::time::Instant::now());
        // DOM-NODE-TABLE: the last turn's detached trees that only script holds go to their
        // tokens, so the next collection frees the ones script can no longer reach.
        if let Some(view) = self.views.get(&id) {
            // An image outside the document whose load is out has pending activity: its tree
            // stays strong until the load settles (it then leaves `detached`).
            if let Some(document) = view.document.as_ref() {
                let ids = view.lay.loaded_images.borrow().detached.iter().map(|&raw| rustkit_dom::NodeId::new(raw)).collect::<Vec<_>>();
                document.set_busy(ids);
            }
            if let Some(bindings) = view.doc.live_bindings() {
                bindings.sweep_nodes();
            }
        }
        // WEB-STORAGE-ORIGIN: another tab's `localStorage` writes, as this turn's first task.
        self.deliver_storage_events(id);
        // RAF-ONE-ROUND / CLOCK-AT-PRESENT / ANIM-UPDATE-ORDER: the tree's late rounds are the
        // frames of their turns' time, and animations update to that frame time before callbacks.
        if let Some(bindings) = self.views.get(&id).and_then(|v| v.doc.live_bindings()) {
            if let Err(e) = bindings.set_one_round(true) {
                debug!(error = %e, "the one-round mark failed");
            }
        }
        let at = self.presample_animations(id, elapsed_ms);
        struct ResetPresampled;
        impl Drop for ResetPresampled {
            fn drop(&mut self) {
                PRESAMPLED_FRAME.with(|p| p.set(None));
                PRESAMPLED_PAINTED.with(|s| s.borrow_mut().clear());
            }
        }
        PRESAMPLED_FRAME.with(|p| p.set(at));
        let _reset_presampled = ResetPresampled;
        if !self.config.nested_contexts {
            return self.pump_live_turn(id, elapsed_ms, real_clock).await;
        }
        self.drive_frames(id).await;
        let has_frames = self.views.get(&id).is_some_and(|v| !v.frames.is_empty());
        // A frame's own frames are the tree's: only its top runs the timers.
        let is_frame = self.views.values().any(|v| v.frames.values().any(|f| f.view == id));
        if !has_frames || is_frame {
            let frames = self.pump_frames(id, elapsed_ms, real_clock).await;
            let mut out = self.pump_live_turn(id, elapsed_ms, real_clock).await;
            out.relaid_out |= frames.relaid_out;
            out.in_flight += frames.in_flight;
            out.next_timer_ms = match (out.next_timer_ms, frames.next_timer_ms) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            return self.frame_requests_wake(id, out);
        }
        // A frame tree is one event loop (HTML 8.1.7): one timer queue and
        // clock for every document in it (the page's lifecycle script shares
        // them), run from the page's turn alone. Each timer task is its own
        // evaluation, so its microtasks run before the next task, whichever
        // document set it; the frames' turns take no timers and do what
        // their documents' scripts asked of the network and of layout. The
        // turn's time is the tree's.
        let started = std::time::Instant::now();
        // The turn is one presented frame, so it runs one animation-frame round, however many
        // calls below run its parts (RAF-ONE-ROUND): a frame a late round's callbacks ask for,
        // due already, is the next turn's, not a second round in a sub-turn or the stop's.
        self.set_tree_turn(id, true);
        self.live_timer_cap = 0;
        let mut frames = self.pump_frames(id, 0, real_clock).await;
        self.live_timer_cap = 1;
        let mut out = self.pump_live_turn(id, elapsed_ms, real_clock).await;
        let mut stopped = false;
        while out.timers_ran > 0 && out.next_timer_ms == Some(0) {
            if started.elapsed() >= std::time::Duration::from_millis(LIVE_FRAME_MS) {
                stopped = true;
                break;
            }
            let turn = self.pump_live_turn(id, 0, real_clock).await;
            out.timers_ran += turn.timers_ran;
            out.requests += turn.requests;
            out.in_flight = turn.in_flight;
            out.relaid_out |= turn.relaid_out;
            out.next_timer_ms = turn.next_timer_ms;
            if turn.timers_ran == 0 {
                break;
            }
        }
        self.live_timer_cap = MAX_LIVE_TIMER_CALLBACKS;
        if stopped {
            // The turn's frame still comes (#776): the tree's due animation
            // frame callbacks run once before it returns.
            if let Some(bindings) = self.views.get(&id).and_then(|v| v.doc.live_bindings()) {
                // The callbacks are page script: the W-gate hold and the frame stage totals
                // charge their time to the script bucket, not to the turn's `other`.
                let _script = wgate::script_turn();
                if let Err(e) = bindings.run_animation_round(MAX_LIVE_TIMER_CALLBACKS) {
                    debug!(error = %e, "frames: the tree's animation round failed");
                }
            }
            out.yielded_for_frame = true;
        }
        self.set_tree_turn(id, false);
        // The frames lay out and send what this turn's tasks wrote and asked.
        self.live_timer_cap = 0;
        let after = self.pump_frames(id, 0, real_clock).await;
        self.live_timer_cap = MAX_LIVE_TIMER_CALLBACKS;
        merge_live(&mut frames, after);
        out.relaid_out |= frames.relaid_out;
        out.in_flight += frames.in_flight;
        out.next_timer_ms = match (out.next_timer_ms, frames.next_timer_ms) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        self.frame_requests_wake(id, out)
    }

    /// ANIM-UPDATE-ORDER (one round a turn): when the turn `elapsed_ms` on will run an animation
    /// frame, update the animations of `id` and of its frames to that frame's time first, as HTML's
    /// update-the-rendering does before the animation frame callbacks, so a computed read in a
    /// callback (or in a task of the turn, whose timeline is that frame's) is the frame's value,
    /// and the frame's animation events reach script before the callbacks.
    /// The after-turn settle then has nothing left to draw unless script wrote. Returns the time.
    fn presample_animations(&mut self, id: EngineViewId, elapsed_ms: u64) -> Option<f64> {
        let at = self
            .views
            .get(&id)
            .and_then(|v| v.doc.live_bindings())
            .and_then(|b| b.turn_frame_at(elapsed_ms))?;
        let mut views = vec![id];
        if let Some(v) = self.views.get(&id) {
            views.extend(v.frames.values().map(|f| f.view));
        }
        for vid in views {
            {
                let Some(view) = self.views.get(&vid) else { continue };
                let mut anims = view.lay.animations.borrow_mut();
                if !anims.active() {
                    continue;
                }
                if at > anims.clock_ms {
                    anims.clock_ms = at;
                }
            }
            // Draw the frame at that time and send its animation and transition events, before
            // the round (Chrome 148: every event before its frame's rAF callbacks,
            // `anim_event_order_probe_cft148.json`); what their listeners write is laid out.
            let painted_before = self
                .views
                .get(&vid)
                .map_or(0, |v| v.relayout_stats.animation_frames_painted);
            if let Err(e) = self.settle_animations(vid) {
                debug!(error = %e, "the turn's animation update failed");
            }
            if self
                .views
                .get(&vid)
                .is_some_and(|v| v.relayout_stats.animation_frames_painted > painted_before)
            {
                PRESAMPLED_PAINTED.with(|s| {
                    s.borrow_mut().insert(vid);
                });
            }
        }
        Some(at)
    }

    /// Open or close the frame tree's turn on `id`'s timer queue (the tree's one).
    fn set_tree_turn(&self, id: EngineViewId, open: bool) {
        if let Some(bindings) = self.views.get(&id).and_then(|v| v.doc.live_bindings()) {
            if let Err(e) = bindings.set_tree_turn(open) {
                debug!(error = %e, open, "frames: the tree's turn mark failed");
            }
        }
    }

    /// A frame request the page made during this turn asks for the next
    /// turn at once (see [`Self::pump_live`]).
    fn frame_requests_wake(&self, id: EngineViewId, mut out: LivePump) -> LivePump {
        let asked = self
            .views
            .get(&id)
            .and_then(|v| v.doc.live_bindings())
            .is_some_and(|bindings| bindings.has_frame_requests());
        if asked {
            out.next_timer_ms = Some(0);
        }
        out
    }

    async fn pump_live_turn(&mut self, id: EngineViewId, elapsed_ms: u64, real_clock: bool) -> LivePump {
        debug_assert!(!serving(), "a live turn ran at a load's safe point");
        // The turn's instant: on the real clock its timers count from here, not from when the
        // timer slice begins after the turn's own work (CLOCK3 R1).
        let turn_began = std::time::Instant::now();
        let tracing = links_trace_on();
        if tracing {
            LINKS_TRACE.with(|t| {
                let mut v = t.get();
                if v[0].is_none() {
                    v[0] = Some(turn_began);
                }
                t.set(v);
            });
        }
        let _hold = wgate::hold("live_turn");
        let image_inputs = self.views.get(&id).map(|v| {
            (v.frame_generation, v.scroll_offset, rustkit_dom::mutation_generation())
        });
        let mut out = LivePump::default();
        // The window's size as of this turn, laid out once, before the
        // page's timers run and see it.
        match self.flush_pending_resize(id) {
            Ok(resized) => out.relaid_out = resized,
            Err(e) => debug!(?id, error = %e, "layout after a resize failed"),
        }
        // A yielding load parked `window` `load` on this view. One arrived
        // inserted script, then return, so the event loop can present.
        let tail_open = self
            .views
            .get(&id)
            .is_some_and(|view| view.load_tail.is_some());
        if tail_open {
            let _tail_js = install_load_script_js(
                &self.config,
                std::time::Duration::from_millis(self.config.script_budget_ms),
                id,
                false,
            );
            charge_load_script_js_in_work(&self.config);
            self.advance_load_tail(id).await;
        }
        // The turn that fired `load` ran the load's timer horizon.
        let defer_post_load_timers = tail_open
            && self
                .views
                .get(&id)
                .is_some_and(|view| view.doc.load_tail.is_none());
        let loader = self.loader.clone();
        let referrer = self.subresource_referrer(id);
        let live_timer_cap = self.live_timer_cap;
        let Some(view) = self.views.get_mut(&id) else {
            return out;
        };
        let _turn = rustkit_js::DiagTurn::enter("live");
        rustkit_js::set_diag_nav(view.nav_id);
        let Some(bindings) = view.doc.bindings.as_ref() else {
            return out;
        };
        if view.doc.script_retired {
            return out;
        }
        let policy = view.doc.script_policy.clone();
        let document = view.doc.url.clone();
        let inspector = view.inspector.clone();
        let live_requests = &mut view.doc.live_requests;
        let live_modules = &mut view.doc.live_modules;
        let live_modules_started = &mut view.doc.live_modules_started;
        // A module supplied this turn can ask for more, or for the network:
        // the next turn is due at once.
        let mut supplied_modules = false;
        let mut threw: Vec<(&str, ScriptOutcome)> = Vec::new();
        // One budget of JavaScript time for the script this turn runs.
        // Each callback arms the watchdog on its own. The waits between
        // them do not, and a wait cannot refuse a host call. This thread
        // is the window's: until 2026-10-12 a callback that did not end
        // held it for as long as it ran.
        // The allowance paces the turn (no callback starts once it is
        // spent); each execution is stopped at the live stop.
        let _js = install_script_js(
            std::time::Duration::from_millis(self.config.live_turn_budget_ms),
            self.config.live_script_stop_ms.map(|_| std::time::Duration::from_millis(live_stop_ms(&self.config))),
            self.config.interrupt_scripts_at_budget,
        );
        // Where in `threw` the error that unwound a stopped script is. The
        // stop has its own record, and the error reads as the loop limit's.
        let mut unwound = None;
        // Set when a frame's worth of real time passed between timer tasks.
        let frame_yield = std::cell::Cell::new(false);
        // A panic out of the page's script (a timer, a response handler, a module, a request take): the
        // context may be left mid-call, so nothing else runs script in it this turn or any later one (the
        // load paths stop at `poisoned`). The error is logged as a load-time panic is, and no timer is
        // due on a retired view.
        let mut net_panicked = false;
        macro_rules! retire_turn {
            () => {{
                view.doc.script_retired = true;
                for (source, outcome) in threw.drain(..) {
                    let record = ScriptRecord { source: source.to_string(), bytes: 0, elapsed_ms: 0, outcome };
                    inspector_glue::log_script(&mut view.doc.script_log, &view.inspector, record);
                }
                return out;
            }};
        }

        // Timers first: what they ask of the network is answered this turn.
        // Not on the turn that just fired `load`: that turn already ran the
        // load's timer horizon, and `elapsed_ms` includes time from before
        // `load`. While the tail is still open they run, as in Chrome, where
        // a timer does not wait for `load`. Until #730's fix they waited for
        // it: a `scroll` listener's debounce timer did not run while a news
        // page's inserted scripts arrived, and the rows it fills stayed white.
        //
        // Due timers are not drained for the whole turn. After about 16 ms
        // of wall time the turn returns so a frame can be published, and
        // the timers still due run on the next one. Both the content thread
        // and the flag-off live loop use this turn; a handful of timers
        // that finish inside the budget still run together, as before.
        let mut retired = false;
        let timer_stopped = if defer_post_load_timers {
            false
        } else {
            if tracing {
                LINKS_TRACE.with(|t| {
                    let mut v = t.get();
                    if v[1].is_none() {
                        v[1] = Some(std::time::Instant::now());
                    }
                    t.set(v);
                });
            }
            let (timers, timer_stopped) = with_script_js(bindings, || {
                let _job = rustkit_js::DiagJob::enter("timer");
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    #[cfg(test)]
                    timer_turn_tests_hook::before_timers();
                    let (ran, yielded) = if real_clock {
                        bindings.advance_real_timers_for_frame_since(
                            elapsed_ms,
                            live_timer_cap,
                            LIVE_FRAME_MS,
                            turn_began.elapsed().as_secs_f64() * 1000.0 + LIVE_FRACTION_MS.with(|f| f.get()),
                        )?
                    } else {
                        bindings.advance_timers_for_frame(elapsed_ms, live_timer_cap, LIVE_FRAME_MS)?
                    };
                    frame_yield.set(yielded);
                    Ok::<_, rustkit_bindings::BindingError>(ran)
                }))
            });
            match timers {
                Ok(Ok(ran)) => out.timers_ran = ran,
                Ok(Err(e)) => {
                    if timer_stopped {
                        unwound = Some(threw.len());
                    }
                    threw.push(("timers", ScriptOutcome::Threw(e.to_string())));
                }
                Err(_) => {
                    threw.push(("timers", ScriptOutcome::EngineFailed(EngineFailure::Panic)));
                    retired = true;
                }
            }
            if tracing {
                LINKS_TRACE.with(|t| {
                    let mut v = t.get();
                    v[2] = Some(std::time::Instant::now());
                    t.set(v);
                });
            }
            // What the timers threw or left rejected is theirs in the Inspector.
            inspector_glue::drain_errors(bindings, &view.inspector, "timers");
            timer_stopped
        };
        if retired {
            retire_turn!();
        }
        out.yielded_for_frame = frame_yield.get();
        // The animation clock is the document timeline as the timers left
        // it (TIMELINE2: the frame's time once this turn's frame ran), so
        // the layout below (and the one `settle_animations` makes) reads the
        // transitions at the time script animations read.
        // ANIM-UPDATE-ORDER: a turn whose animations were updated to its frame's time before its
        // round keeps that time when the frame's stamp is within a millisecond of it (the stamp
        // carries the clock's reads), so the settle below does not draw the same frame again.
        let clock = bindings.animation_clock_ms();
        view.doc.lay.animations.borrow_mut().clock_ms = turn_animation_clock(clock, PRESAMPLED_FRAME.with(|p| p.get()));
        // Whose script spent the budget: a timer's, or a response handler's
        // below.
        let spent_by_timers = timer_stopped;
        // MSE-M2: what the timers' appends did to an attached MediaSource reaches its
        // element now, before this turn's network answers run more script (Chrome 148
        // fires the metadata events right after the init segment's `updateend`, before
        // the next append: media_mse_cft148 append).
        if Self::poll_mse(&mut view.doc.media, bindings) {
            *view.doc.lay.media_sizes.borrow_mut() = view.doc.media.video_sizes();
        }
        // The frame the new data shows decodes before its readiness events fire: one
        // that does not decode takes them back (Chrome 148 decode_error).
        Self::show_mse(&mut view.doc.media, bindings);
        if Self::fire_media_events(&mut view.doc.media, bindings, id) > 0 {
            inspector_glue::drain_errors(bindings, &view.inspector, "media");
        }
        if let Some(policy) = policy {
            // Start what the page has asked for since the last turn. No turn
            // waits for an answer: this thread is the window's.
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| bindings.take_net_requests())) {
                Ok(requests) => {
                    let deadline = tokio::time::Instant::now() + LIVE_REQUEST_TIMEOUT;
                    for request in requests {
                        let out = live_requests.len();
                        live_requests.push(script_net::start_live(
                            policy.clone(),
                            loader.clone(),
                            request,
                            deadline,
                            inspector.clone(),
                            out,
                        ));
                    }
                }
                Err(_) => {
                    threw.push(("network", ScriptOutcome::EngineFailed(EngineFailure::Panic)));
                    net_panicked = true;
                }
            }
            if net_panicked {
                retire_turn!();
            }
            // Delivery only: a timer a response handler sets runs on a later
            // turn, when its time has passed, and a request it makes starts
            // on the next.
            //
            // An answer is handed over only while the turn has JavaScript
            // budget left. The bridge forgets a request before it calls
            // the page's handler, so an answer handed to a turn that was
            // stopped (by a timer, or by the handler of the answer before
            // it) was lost: the handler's first host call was refused and
            // the request never finished (#666 review). What is not handed
            // over waits, in order, for the next turn. Callbacks shelved
            // when the load's script budget ran out are waiting here too.
            let _ = bindings.unshelve_net_requests();
            let mut answers = script_net::settle_live(live_requests, LIVE_NETWORK_SLICE)
                .await
                .into_iter();
            while !net_panicked && !script_js_exhausted() && !script_js_resume_would_be_stopped() {
                let Some((request_id, outcome)) = answers.next() else {
                    break;
                };
                out.requests += 1;
                script_net::log_live_handoff(&outcome, "delivered");
                let (delivered, stopped) = with_script_js(bindings, || {
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        #[cfg(test)]
                        timer_turn_tests_hook::at("deliver");
                        bindings.deliver_net_response(request_id, outcome)
                    }))
                });
                match delivered {
                    Ok(Ok(_)) => {}
                    Ok(Err(e)) => {
                        if stopped {
                            unwound = Some(threw.len());
                        }
                        threw.push(("network", ScriptOutcome::Threw(e.to_string())));
                    }
                    Err(_) => {
                        threw.push(("network", ScriptOutcome::EngineFailed(EngineFailure::Panic)));
                        net_panicked = true;
                    }
                }
            }
            if net_panicked {
                retire_turn!();
            }
            for (at, answer) in answers.enumerate() {
                script_net::log_live_handoff(&answer.1, "parked");
                live_requests.insert(at, Box::pin(std::future::ready(answer)));
            }
            out.in_flight = live_requests.len();
            // A fetch queued while a response was delivered (a beacon in
            // the same task as `location.href` or `link.click()`) is not
            // in the take above. Start it before this turn returns. The
            // next command may replace the document, and a request that
            // is still only queued is dropped with it. Chrome starts a
            // plain `fetch` before the navigation commits and aborts the
            // response; this is that fetch, not `sendBeacon` or
            // `keepalive`. The completed body waits for a later turn, and
            // a navigation drops it.
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| bindings.take_net_requests())) {
                Ok(requests) if !requests.is_empty() => {
                    let deadline = tokio::time::Instant::now() + LIVE_REQUEST_TIMEOUT;
                    for request in requests {
                        let out = live_requests.len();
                        live_requests.push(script_net::start_live(
                            policy.clone(),
                            loader.clone(),
                            request,
                            deadline,
                            inspector.clone(),
                            out,
                        ));
                    }
                    let handed =
                        script_net::settle_live(live_requests, LIVE_HANDOFF_SLICE).await;
                    for (at, answer) in handed.into_iter().enumerate() {
                        script_net::log_live_handoff(&answer.1, "handed off");
                        live_requests.insert(at, Box::pin(std::future::ready(answer)));
                    }
                    out.in_flight = live_requests.len();
                }
                Ok(_) => {}
                Err(_) => {
                    threw.push(("network", ScriptOutcome::EngineFailed(EngineFailure::Panic)));
                    net_panicked = true;
                }
            }
            if net_panicked {
                retire_turn!();
            }
            // The modules a dynamic `import()` asked for, the same way: an
            // answer that has come is supplied while the turn has budget,
            // and what the page asks for now is started, never waited for.
            // Until #727's second hold a turn fetched them inside itself for
            // up to two seconds (`LIVE_NETWORK_BUDGET`, now gone) and failed the
            // import as timed out.
            if let Some(document) = document.as_ref() {
                let mut arrived = script_net::settle_live(live_modules, LIVE_NETWORK_SLICE)
                    .await
                    .into_iter();
                while !script_js_exhausted() && !script_js_resume_would_be_stopped() {
                    let Some((url, outcome)) = arrived.next() else {
                        break;
                    };
                    out.requests += 1;
                    supplied_modules = true;
                    let (supplied, _) = with_script_js(bindings, || {
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            #[cfg(test)]
                            timer_turn_tests_hook::at("module");
                            bindings.supply_module(&url, outcome)
                        }))
                    });
                    if supplied.is_err() {
                        threw.push(("network", ScriptOutcome::EngineFailed(EngineFailure::Panic)));
                        net_panicked = true;
                        break;
                    }
                }
                if net_panicked {
                    retire_turn!();
                }
                for (at, module) in arrived.enumerate() {
                    live_modules.insert(at, Box::pin(std::future::ready(module)));
                }
                // With its budget gone, the requests stay with the page
                // for the next turn.
                if !script_js_exhausted() {
                    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| bindings.take_module_requests())) {
                        Ok(urls) => live_modules.extend(script_net::start_live_modules(
                            &policy,
                            &loader,
                            urls,
                            document,
                            tokio::time::Instant::now() + LIVE_REQUEST_TIMEOUT,
                            live_modules_started,
                            &inspector,
                        )),
                        Err(_) => {
                            threw.push(("network", ScriptOutcome::EngineFailed(EngineFailure::Panic)));
                            net_panicked = true;
                        }
                    }
                    if net_panicked {
                        retire_turn!();
                    }
                }
                out.in_flight += live_modules.len();
            }
            // Scripts the page inserted, including one whose fetch is still
            // out. A turn does not wait a fetch out and does not drop it.
            // The fetch runs on its own thread, at most a few at a time; a
            // finished body is queued, and this turn runs it when its fetch
            // has finished (in insertion order only when `async` was set
            // false), then fires `load` or `error`. The arrival woke the
            // loop. Nothing here polls, and the fetch is not part of
            // `in_flight`. A turn whose JavaScript budget is already spent
            //             only enqueues.
            // The open tail already ran its one script for this turn.
            if view.doc.load_tail.is_none() {
                let inserted = view.doc.live_inserted.clone();
                let execute = !script_js_exhausted();
                let found = script_net::drive_inserted_scripts(
                    bindings,
                    loader.clone(),
                    &referrer,
                    &inspector,
                    &inserted,
                    tokio::time::Instant::now(),
                    execute,
                )
                .await;
                out.requests += found.requests;
                threw.extend(found.threw.into_iter().map(|message| ("network", ScriptOutcome::Threw(message))));
                if found.poisoned {
                    threw.push(("network", ScriptOutcome::EngineFailed(EngineFailure::Panic)));
                    net_panicked = true;
                }
                for record in found.records {
                    if view.doc.script_log.len() < MAX_LIVE_SCRIPT_RECORDS {
                        inspector_glue::log_script(&mut view.doc.script_log, &view.inspector, record);
                    }
                }
                if net_panicked {
                    retire_turn!();
                }
            }
        }
        let stopped_in = if spent_by_timers { "timers" } else { "network" };
        // A turn that ran out of JavaScript budget held work back (answers,
        // modules, the timers behind the one that was stopped): the next
        // is due. Network time does not count, and with interruption off
        // a long callback is not stopped, but it does spend the budget.
        let held_back = script_js_exhausted();
        let stopped = script_js_stopped().then(|| {
            record_stopped_script(
                &self.config,
                bindings,
                stopped_in,
                script_js_stopped_ms(),
                take_script_js_overrun(),
            )
        });
        if let Some(at) = unwound.filter(|_| stopped.is_some()) {
            threw.remove(at);
        }
        let reported = bindings.take_reported_errors();
        inspector_glue::drain_quiet(bindings, &view.inspector, "network");
        out.next_timer_ms = if held_back || out.yielded_for_frame || supplied_modules {
            Some(0)
        } else {
            bindings.next_timer_delay()
        };
        out.next_timer_exact_us = if out.next_timer_ms.is_some_and(|ms| ms > 0) {
            bindings.next_timer_delay_exact().map(|ms| (ms * 1000.0).ceil() as u64)
        } else {
            None
        };
        view.doc.script_log.extend(stopped);
        let threw = threw
            .into_iter()
            .chain(reported.into_iter().map(|message| ("timers", ScriptOutcome::Threw(message))));
        for (source, outcome) in threw {
            if view.doc.script_log.len() >= MAX_LIVE_SCRIPT_RECORDS {
                // The log is full; the Inspector's buffer bounds itself (the
                // page's errors reached it from their reports above).
                if let ScriptOutcome::EngineFailed(failure) = &outcome {
                    inspector_glue::engine_error(&view.inspector, failure, source);
                }
                continue;
            }
            let record = ScriptRecord {
                source: source.to_string(),
                bytes: 0,
                elapsed_ms: 0,
                outcome,
            };
            inspector_glue::log_script(&mut view.doc.script_log, &view.inspector, record);
        }

        match self.flush_script_dom_writes(id, Some(RelayoutCause::Timer)) {
            // Or the resize above already did.
            Ok(relaid_out) => out.relaid_out |= relaid_out,
            Err(e) => debug!(?id, error = %e, "relayout after a live turn failed"),
        }
        // Running transitions: a frame of theirs, their events, and the
        // next turn no later than the next frame.
        match self.settle_animations(id) {
            Ok(relaid_out) => out.relaid_out |= relaid_out,
            Err(e) => debug!(?id, error = %e, "relayout for animations failed"),
        }
        // The frame this turn publishes moved what is under a still
        // pointer: `:hover` follows it (CH2.E15).
        self.update_hover_after_layout(id);
        if self
            .views
            .get(&id)
            .is_some_and(|view| view.lay.animations.borrow().active() || view.media.busy())
        {
            out.next_timer_ms = Some(out.next_timer_ms.map_or(LIVE_FRAME_MS, |ms| ms.min(LIVE_FRAME_MS)));
        }
        // What the callbacks added may show images the load never saw. Their
        // fetch starts here and no turn waits for it (until 2026-10-05 this
        // one did, for as long as the slowest image took). So may a layout
        // since the last turn that this loop did not make: until 2026-10-22
        // an image an IntersectionObserver gave its `src` while the user
        // scrolled (`scroll_view` lays out what the page's observers write)
        // was never fetched on a page whose timers had gone quiet, and the
        // rows it filled stayed white.
        let unplanned = self
            .views
            .get(&id)
            .is_some_and(|v| v.images_planned_for != v.frame_generation);
        // A `src` script wrote starts that image's load over (E54), also
        // with no layout to show for it: the same value again, or an image
        // that is in no document.
        let rewritten = self.note_image_writes(id);
        // A script scroll reports a visual change through relaid_out even
        // when the page still uses the exact same DOM and display list.
        // Reuse its image plan in that case. Observer writes, new layouts
        // and explicit src writes still take the normal discovery path.
        let scroll_only = image_inputs.is_some_and(|(generation, offset, dom)| {
            self.views.get(&id).is_some_and(|v| {
                offset != v.scroll_offset && generation == v.frame_generation && dom == rustkit_dom::mutation_generation()
            })
        });
        if (out.relaid_out && !scroll_only) || unplanned || rewritten {
            if let Some(view) = self.views.get_mut(&id) {
                view.images_planned_for = view.frame_generation;
            }
            match self.plan_image_loads(id, true) {
                Ok(Some(plan)) if !plan.is_empty() => {
                    if let Some(view) = self.views.get_mut(&id) {
                        view.live_images.extend(Self::start_planned_images(plan));
                    }
                }
                Ok(_) => {}
                Err(e) => debug!(?id, error = %e, "Failed to look for images added by live page scripts"),
            }
        }
        // Stylesheet links the page's scripts inserted, moved, changed or
        // removed (CH2.E20): looked for on the first turn of the document
        // and after every layout, as images are. A new URL is fetched like
        // a late load sheet below; a changed link list restyles now.
        if self
            .views
            .get(&id)
            .is_some_and(|v| v.sheets_checked_for != Some(v.frame_generation))
            && self.sync_stylesheet_links(id)
        {
            match self.relayout_for(id, RelayoutCause::Other("stylesheet links changed")) {
                Ok(()) => out.relaid_out = true,
                Err(e) => debug!(?id, error = %e, "relayout after a stylesheet link change failed"),
            }
        }
        // Stylesheets that missed the load's budget (Z row S6) or that a
        // script's link asked for: each lands under its URL and the sheets
        // are rebuilt in link order, then the page restyles.
        let late_sheets = match self.views.get_mut(&id) {
            Some(view) => script_net::settle_live(&mut view.live_sheets, LIVE_NETWORK_SLICE).await,
            None => Vec::new(),
        };
        let mut sheets_arrived = 0;
        // SHEET-ADD-SCOPED-RESTYLE B: whether every sheet that arrived can
        // style no element here (`sheet_styles_nothing`), and none replaced
        // a sheet the page had under its URL.
        let mut styles_nothing = true;
        let viewport = self.view_viewport(id);
        if let Some(view) = self.views.get_mut(&id) {
            for (url, sheet) in late_sheets {
                if sheet.is_some() && view.sheet_links.iter().any(|link| link.url == url) {
                    sheets_arrived += 1;
                    let replaced = view.fetched_sheets.get(&url).is_some_and(Option::is_some);
                    styles_nothing &= !replaced && sheet.as_ref().is_some_and(|s| sheet_styles_nothing(s, viewport));
                }
                view.fetched_sheets.insert(url, sheet);
            }
            if sheets_arrived > 0 {
                view.rebuild_link_sheets();
            }
        }
        if sheets_arrived > 0 {
            info!(count = sheets_arrived, "Applied external stylesheets that arrived after the load");
            let fonts = self.load_local_web_fonts(id);
            if fonts > 0 {
                debug!(count = fonts, "Loaded web fonts from late stylesheets");
            }
            // A face that loaded changes text; anything else such a sheet
            // holds changes no element's style, so the page stays as built.
            // The next build takes the new sheet list as any build does.
            if styles_nothing && fonts == 0 {
                info!(count = sheets_arrived, "Late stylesheets style nothing here: no restyle");
            } else {
                match self.relayout_for(id, RelayoutCause::StylesheetLoaded) {
                    Ok(()) => out.relaid_out = true,
                    Err(e) => debug!(?id, error = %e, "relayout after late stylesheets failed"),
                }
            }
        }
        // YAHOO-Y1: each stylesheet link whose sheet has an outcome fires
        // `load` (a sheet) or `error` (a failed fetch or parse) once, as
        // HTML's link fetch does. webpack settles a route's CSS chunk only
        // from these, with no timeout.
        out.relaid_out |= self.fire_sheet_link_events(id);
        let fetched = match self.views.get_mut(&id) {
            Some(view) => script_net::settle_live(&mut view.live_images, LIVE_NETWORK_SLICE).await,
            None => Vec::new(),
        };
        let mut arrived = 0;
        for images in fetched {
            arrived += self.keep_fetched_images(id, images);
        }
        if arrived > 0 {
            info!(count = arrived, "Loaded images added by live page scripts");
            match self.relayout_for(id, RelayoutCause::ImageLoaded { count: arrived }) {
                Ok(()) => out.relaid_out = true,
                Err(e) => debug!(?id, error = %e, "relayout after live images failed"),
            }
            // An arrival shows no image the page did not already ask for.
            if let Some(view) = self.views.get_mut(&id) {
                view.images_planned_for = view.frame_generation;
            }
        }
        // Images that settled (E54, LAT9-r1): each `<img>` whose image is
        // in hears `load`; for one that failed, the old image of a swapped
        // `src` goes and the element hears `error`. What a listener wrote
        // may name images of its own (the real `src`, a fallback).
        let (image_layout, more_image_events) = self.settle_image_events(id);
        if more_image_events {
            // The rest are due at once, after the frame this turn made.
            out.yielded_for_frame = true;
            out.next_timer_ms = Some(0);
        }
        if image_layout {
            out.relaid_out = true;
            if let Some(view) = self.views.get_mut(&id) {
                view.images_planned_for = view.frame_generation;
            }
            match self.plan_image_loads(id, true) {
                Ok(Some(plan)) if !plan.is_empty() => {
                    if let Some(view) = self.views.get_mut(&id) {
                        view.live_images.extend(Self::start_planned_images(plan));
                    }
                }
                Ok(_) => {}
                Err(e) => debug!(?id, error = %e, "Failed to look for images an image listener added"),
            }
        }
        // MEDIA-AVF: media elements' loading (media.rs), and their players' answers.
        let media = self.settle_media(id).await;
        if media.resized {
            match self.relayout_for(id, RelayoutCause::Other("media metadata")) {
                Ok(()) => out.relaid_out = true,
                Err(e) => debug!(?id, error = %e, "relayout after media metadata failed"),
            }
        } else if media.new_frames {
            // A new video frame changes no box: present it with no build (§3.3).
            if let Err(e) = self.present_video_frame(id) {
                debug!(?id, error = %e, "video frame present failed");
            }
        }
        if let Some(view) = self.views.get(&id) {
            out.in_flight += view.live_images.len() + view.live_sheets.len() + view.live_media.len();
        }
        if out.timers_ran > 0 || out.requests > 0 {
            debug!(?id, ?out, "Live turn");
        }
        out
    }

    /// Use `clipboard` for every view's copy/cut/paste and
    /// `navigator.clipboard`. The default is an in-memory clipboard
    /// ([`MemoryClipboard`]); the macOS `NSPasteboard` one (CH2.E3) is
    /// installed here by the app.
    pub fn set_clipboard(&mut self, clipboard: SharedClipboard) {
        for view in self.views.values() {
            if let Some(bindings) = view.live_bindings() {
                bindings.set_clipboard(clipboard.clone());
            }
        }
        self.clipboard = clipboard;
    }

    /// The clipboard this engine's views edit with.
    pub fn clipboard(&self) -> SharedClipboard {
        self.clipboard.clone()
    }

    /// CH3.A7: mark view `id` as one the app owns (the chrome, the shelf,
    /// the Inspector, the settings page). Documents the app loads into it
    /// from then on get the app bridge; a web view (the default) never does.
    pub fn set_app_owned(&mut self, id: EngineViewId, owned: bool) {
        if let Some(view) = self.views.get_mut(&id) {
            view.app_owned = owned;
        }
    }

    /// Whether the app owns view `id` (see [`Self::set_app_owned`]).
    pub fn is_app_owned(&self, id: EngineViewId) -> bool {
        self.views.get(&id).is_some_and(|view| view.app_owned)
    }

    /// Let script in view `id` read the clipboard
    /// (`navigator.clipboard.readText`, `execCommand('paste')`), for this
    /// and later documents. Off by default: a web page must not read what
    /// the user copied in another tab. HiWave's own chrome views opt in.
    /// The user's own paste works either way.
    pub fn set_script_clipboard_read_allowed(&mut self, id: EngineViewId, allowed: bool) {
        if allowed {
            self.clipboard_readers.insert(id);
        } else {
            self.clipboard_readers.remove(&id);
        }
        if let Some(bindings) = self.views.get(&id).and_then(|v| v.live_bindings()) {
            bindings.set_clipboard_read_allowed(allowed);
        }
    }

    /// A new page's bindings edit with this engine's clipboard and the
    /// view's edit states (the ones layout paints).
    fn attach_editing(&self, id: EngineViewId, bindings: &DomBindings) {
        bindings.set_clipboard(self.clipboard.clone());
        bindings.set_clipboard_read_allowed(self.clipboard_readers.contains(&id));
        if let Some(view) = self.views.get(&id) {
            bindings.share_edit_states(view.lay.edit_states.clone());
        }
    }

    /// Deliver a key to the focused form control.
    ///
    /// `key_code` uses the Win32 virtual-key numbering that
    /// `rustkit_dom::forms::keyboard` already speaks (the model predates any
    /// platform wiring); `key` carries the typed character for insertions.
    /// Returns true when the control's value or caret changed, i.e. when the
    /// caller must relayout.
    ///
    /// With nothing focused the page still hears `keydown`, at its active
    /// element (the body unless script focused something). Then true means
    /// a listener cancelled it: the key was the page's (a shortcut), and
    /// the caller must not apply its own default (scrolling).
    pub fn handle_text_key(
        &mut self,
        id: EngineViewId,
        key_code: u32,
        key: &str,
        ctrl: bool,
        shift: bool,
        alt: bool,
    ) -> bool {
        let _hold = wgate::hold("key");

        // An open `<select>` drop-down takes the keys; the page hears none.
        if let Some(changed) = self.select_popup_key(id, key_code, key, ctrl, alt) {
            return changed;
        }
        self.note_key_held(id, key_code, key);

        // CH2.E22: Tab and Shift+Tab move the focus once the page let the
        // keydown through (sequential focus navigation).
        // The keydown goes to the page's focused element (a button or a
        // link has no engine focus), as Chromium's goes to activeElement.
        if key_code == 0x09 && !ctrl && !alt {
            let at = self.page_focus(id);
            if self.fire_key(id, at, "keydown", key_code, key, ctrl, shift, alt) {
                self.sequential_focus(id, shift);
            }
            return true;
        }
        // A key that types a character (and Enter) is followed by `keypress`
        // when its keydown was not cancelled (UI Events §7.3; Chrome for
        // Testing 148: Escape, Backspace and the arrows have none).
        let types_character = key_code == 0x0D || (!ctrl && Self::is_typed_character(key));
        let Some(focused) = self.views.get(&id).and_then(|v| v.lay.focused_node.get()) else {
            let not_cancelled = self.fire_key(id, None, "keydown", key_code, key, ctrl, shift, alt)
                && (!types_character || self.fire_key(id, None, "keypress", key_code, key, ctrl, shift, alt));
            // A focused button: Enter clicks it at the keydown; Space's
            // keydown is taken (no scroll) and clicks it at the keyup
            // (Chromium 143, CH2.E22).
            if let Some(button) = self.page_focus(id).filter(|raw| self.is_key_activated_button(id, *raw)) {
                if key_code == 0x0D && !ctrl && !alt {
                    if not_cancelled {
                        self.click_element(id, button, 0.0, 0.0);
                    }
                    return true;
                }
                if key == " " && !ctrl && !alt {
                    if let Some(view) = self.views.get_mut(&id) {
                        view.space_armed = not_cancelled.then_some(button);
                    }
                    return true;
                }
            }
            return !not_cancelled;
        };
        // A focused checkbox or radio button takes no text: Space's keydown
        // is taken and clicks it at the keyup, like a button's.
        if key_code != 0x0D && self.is_checkable_input(id, focused.raw()) {
            let not_cancelled = self.fire_key(id, Some(focused.raw()), "keydown", key_code, key, ctrl, shift, alt);
            if key == " " && !ctrl && !alt {
                if let Some(view) = self.views.get_mut(&id) {
                    view.space_armed = not_cancelled.then_some(focused.raw());
                }
                return true;
            }
            return false;
        }
        // The page hears the key first; a cancelled keydown types nothing.
        // Enter's keydown is `submit_focused_form`'s, which the caller
        // tries before this.
        if key_code != 0x0D
            && !self.fire_key(id, Some(focused.raw()), "keydown", key_code, key, ctrl, shift, alt)
        {
            return false;
        }
        // Then `keypress`, and in a text field or an editing host
        // `textInput` with the text; cancelling either types nothing.
        if key_code != 0x0D && types_character {
            if !self.fire_key(id, Some(focused.raw()), "keypress", key_code, key, ctrl, shift, alt) {
                return false;
            }
            let editable = self.focused_is_text_control(id) || self.is_editing_host(id, focused.raw());
            if editable && !self.fire_key(id, Some(focused.raw()), "textInput", key_code, key, ctrl, shift, alt) {
                return false;
            }
        }
        self.text_key_default(id, focused.raw(), key_code, key, ctrl, shift, alt)
    }

    /// `key` is one typed character (not a named key such as `Escape`).
    fn is_typed_character(key: &str) -> bool {
        let mut chars = key.chars();
        matches!((chars.next(), chars.next()), (Some(c), None) if !c.is_control())
    }

    /// What a key does in the focused element `focused` once its keydown
    /// was not cancelled: edit a contenteditable host, a drop-down or a
    /// text control. Whether a value or caret changed.
    pub(crate) fn text_key_default(
        &mut self,
        id: EngineViewId,
        focused: usize,
        key_code: u32,
        key: &str,
        ctrl: bool,
        shift: bool,
        alt: bool,
    ) -> bool {
        use rustkit_dom::forms::{keyboard, KeyHandleResult};
        // A contenteditable host: the page's DOM is what is edited.
        if self.is_editing_host(id, focused) {
            return self.editable_key(id, focused, key_code, key, ctrl);
        }
        // A focused, closed drop-down: keys open it or change its value.
        if let Some(changed) = self.closed_select_key(id, focused, key_code, key, ctrl, alt) {
            return changed;
        }
        let Some(lay) = self.views.get(&id).map(|v| v.lay.clone()) else {
            return false;
        };
        // `ctrl` is the command modifier: the window passes Ctrl-or-Cmd.
        let platform = rustkit_dom::forms::KeyPlatform::current();
        if let Some(command) = keyboard::command_for_key(platform, key_code, key, ctrl, shift, alt) {
            if let Some(changed) = self.user_edit_command(id, focused, &command) {
                return changed;
            }
        }
        // The edit state is borrowed for the key only: the flush below
        // writes script's control values into the same map.
        let (result, value) = {
            let edit_states = lay.edit_states.borrow();
            let Some(state) = edit_states.get(&focused) else {
                return false;
            };
            let result = keyboard::handle_key(
                state, None, &*self.clipboard, platform, key_code, key, ctrl, shift, alt,
            );
            (result, state.value())
        };
        if matches!(result, KeyHandleResult::ValueChanged) {
            // Script reads `value` from the bindings; keep it current,
            // then tell the page.
            let mut stopped = None;
            if let Some(view) = self.views.get(&id) {
                if let Some(bindings) = view.live_bindings() {
                    bindings.sync_control_value(focused, value);
                    // As `fire_mouse`: a document being left hears no
                    // `input`; its control's value is kept current all the
                    // same.
                    if !view.control.stops_all() {
                        let typed = (!key.is_empty() && !ctrl).then_some(key);
                        let _turn = rustkit_js::DiagTurn::enter("live");
                        let armed = arm_live_turn(&self.config, bindings);
                        if let Err(e) = bindings.fire_input_event(focused, typed) {
                            debug!(?id, error = %e, "input listener threw");
                        }
                        stopped = end_live_turn(&self.config, armed, bindings, "event:input");
                    }
                }
            }
            if let (Some(stopped), Some(view)) = (stopped, self.views.get_mut(&id)) {
                view.script_log.push(stopped);
            }
            if let Err(e) = self.flush_script_dom_writes(id, Some(RelayoutCause::Input)) {
                debug!(?id, error = %e, "relayout after input event failed");
            }
        }
        matches!(
            result,
            KeyHandleResult::ValueChanged | KeyHandleResult::SelectionChanged
        )
    }

    /// An edit command (a clipboard, history or delete-word shortcut) in the
    /// focused control `node`, through the page's bindings: `beforeinput`,
    /// the edit on the shared edit state, `input`, then a layout of what
    /// changed. Whether the value or selection changed; `None` when the
    /// page has no bindings (the caller applies the key to the edit state
    /// itself, without events).
    fn user_edit_command(
        &mut self,
        id: EngineViewId,
        node: usize,
        command: &rustkit_dom::forms::EditCommand,
    ) -> Option<bool> {
        let bindings = self.views.get(&id)?.live_bindings()?;
        let _turn = rustkit_js::DiagTurn::enter("live");
        let armed = arm_live_turn(&self.config, bindings);
        let outcome = bindings.user_edit(node, command).unwrap_or_else(|e| {
            debug!(?id, error = %e, "edit command listener threw");
            Default::default()
        });
        let stopped = end_live_turn(&self.config, armed, bindings, "event:input");
        if let (Some(stopped), Some(view)) = (stopped, self.views.get_mut(&id)) {
            view.script_log.push(stopped);
        }
        if let Err(e) = self.flush_script_dom_writes(id, Some(RelayoutCause::Input)) {
            debug!(?id, error = %e, "relayout after edit command failed");
        }
        Some(outcome.changed || outcome.selection_changed)
    }

    /// The key was released: `keyup` at the focused element, or at the
    /// page's active element when nothing is focused. Same key arguments
    /// as [`Self::handle_text_key`]. What its listeners wrote is laid out.
    pub fn handle_key_up(
        &mut self,
        id: EngineViewId,
        key_code: u32,
        key: &str,
        ctrl: bool,
        shift: bool,
        alt: bool,
    ) {
        let _hold = wgate::hold("key_up");
        self.note_key_released(id, key_code, key);
        let focused = self.views.get(&id).and_then(|v| v.lay.focused_node.get()).map(|n| n.raw());
        let not_cancelled = self.fire_key(id, focused, "keyup", key_code, key, ctrl, shift, alt);
        // The Space a focused button took at its keydown clicks it now
        // (CH2.E22).
        let armed = self.views.get_mut(&id).and_then(|v| v.space_armed.take());
        if let Some(button) = armed.filter(|b| key == " " && not_cancelled && self.page_focus(id) == Some(*b)) {
            self.click_element(id, button, 0.0, 0.0);
        }
    }

    /// Build the submission for the form containing the focused control.
    ///
    /// Returns `None` when nothing is focused, the focused control has no
    /// enclosing `<form>`, or the form has no submittable fields. Values come
    /// from live edit state where it exists, so a submit carries what the
    /// user actually typed rather than the authored attribute.
    ///
    /// GET and POST forms (`method=dialog` returns `None`). The submission carries the method, the
    /// encoded body and its Content-Type; a navigation made from it (`arm_submission`) sends them.
    pub fn form_submission_for_focus(
        &self,
        id: EngineViewId,
    ) -> Option<rustkit_dom::forms::FormSubmission> {
        let view = self.views.get(&id)?;
        let focused = view.lay.focused_node.get()?;
        let document = view.document.as_ref()?;

        // Walk up to the enclosing <form>.
        let form = {
            let mut cur = document.get_node(focused)?;
            loop {
                match &cur.node_type {
                    NodeType::Element { tag_name, .. } if tag_name.eq_ignore_ascii_case("form") => {
                        break cur
                    }
                    _ => cur = cur.parent()?,
                }
            }
        };
        self.form_submission(id, &form, None)
    }

    /// Enter in the focused field: the URL to load when that submits its
    /// form.
    ///
    /// The page hears `keydown` first. Unless a listener cancels it, the
    /// form is submitted the way the page would see a person do it
    /// (implicit submission, HTML §4.10.21.2): a click on the form's
    /// default button, validation, then `submit`. `None` when there is no
    /// form, a listener cancelled, or the form is not a GET to this view.
    /// A page without script submits as before.
    pub fn submit_focused_form(&mut self, id: EngineViewId) -> Option<String> {
        let _hold = wgate::hold("submit");
        // Enter in an open `<select>` drop-down picks an option
        // (`handle_text_key`); it submits nothing.
        if self.select_popup_open(id) {
            return None;
        }
        let focused = self.views.get(&id)?.lay.focused_node.get()?.raw();
        if !self.fire_key(id, Some(focused), "keydown", 0x0D, "", false, false, false) {
            return None;
        }
        // Enter is a character key: its `keypress` follows, and cancelling
        // that stops the submission too.
        if !self.fire_key(id, Some(focused), "keypress", 0x0D, "", false, false, false) {
            return None;
        }
        let Some(bindings) = self.views.get(&id)?.live_bindings() else {
            return self
                .form_submission_for_focus(id)
                .and_then(|sub| self.submission_here(id, sub));
        };
        // A submit made before this key has nobody to navigate for it.
        bindings.take_submit_requests();
        if let Err(e) = bindings.implicit_submit(focused) {
            debug!(?id, error = %e, "implicit submission threw");
        }
        let request = bindings.take_submit_requests().pop();
        if let Err(e) = self.flush_script_dom_writes(id, Some(RelayoutCause::Input)) {
            debug!(?id, error = %e, "relayout after implicit submission failed");
        }
        let (form, submitter) = request?;
        let form = self
            .views
            .get(&id)?
            .document
            .as_ref()?
            .get_node(rustkit_dom::NodeId::new(form))?;
        self.form_submission(id, &form, submitter)
            .and_then(|sub| self.submission_here(id, sub))
    }

    /// Fire `keydown` or `keyup` for a key at `node` (`None`: the page's
    /// active element) and lay out what its listeners wrote. `key_code` is
    /// the Win32 virtual key `handle_text_key` takes; `text` is the typed
    /// character, empty for a named key. Returns false when a listener
    /// cancelled it.
    #[allow(clippy::too_many_arguments)]
    fn fire_key(
        &mut self,
        id: EngineViewId,
        node: Option<usize>,
        event_type: &str,
        key_code: u32,
        text: &str,
        ctrl: bool,
        shift: bool,
        alt: bool,
    ) -> bool {
        self.fire_key_mods(id, node, event_type, key_code, text, (ctrl, shift, alt, false))
    }

    /// [`Self::fire_key`] with the Meta key as well: `mods` is
    /// (ctrl, shift, alt, meta). A macOS Cmd chord is `metaKey` (CH2.E3).
    pub(crate) fn fire_key_mods(
        &mut self,
        id: EngineViewId,
        node: Option<usize>,
        event_type: &str,
        key_code: u32,
        text: &str,
        mods: (bool, bool, bool, bool),
    ) -> bool {
        let (ctrl, shift, alt, meta) = mods;
        let key = match key_code {
            0x08 => "Backspace",
            0x09 => "Tab",
            0x0D => "Enter",
            0x1B => "Escape",
            0x21 => "PageUp",
            0x22 => "PageDown",
            0x23 => "End",
            0x24 => "Home",
            0x25 => "ArrowLeft",
            0x26 => "ArrowUp",
            0x27 => "ArrowRight",
            0x28 => "ArrowDown",
            0x2E => "Delete",
            _ => text,
        };
        let Some(view) = self.views.get(&id) else {
            return true;
        };
        let Some(bindings) = view.live_bindings() else {
            return true;
        };
        // As `fire_mouse`: a document being left hears no key.
        if view.control.stops_all() {
            debug!(?id, event_type, "Key event not dispatched: the document is being left");
            return true;
        }
        let data = rustkit_bindings::KeyboardEventBindingData {
            key: key.to_string(),
            // A named key's code is its name; a character's physical key
            // is not known here.
            code: if key.chars().count() > 1 { key.to_string() } else { String::new() },
            ctrl_key: ctrl,
            alt_key: alt,
            shift_key: shift,
            meta_key: meta,
            ..Default::default()
        };
        let _turn = rustkit_js::DiagTurn::enter("live");
        let armed = arm_live_turn(&self.config, bindings);
        let not_cancelled = bindings.fire_key_event(node, event_type, &data).unwrap_or_else(|e| {
            debug!(?id, event_type, error = %e, "key listener threw");
            true
        });
        let stopped = end_live_turn(&self.config, armed, bindings, &format!("event:{event_type}"));
        if let (Some(stopped), Some(view)) = (stopped, self.views.get_mut(&id)) {
            view.script_log.push(stopped);
        }
        if let Err(e) = self.flush_script_dom_writes(id, Some(RelayoutCause::Input)) {
            debug!(?id, error = %e, "relayout after key event failed");
        }
        not_cancelled
    }

    /// The URL a form submission navigates to. A POST also waits, armed on the view, for the load of
    /// that URL: the embedder navigates by URL, and that load sends the body, its Content-Type, the
    /// submitting page's Origin and its Referer (POST-NAVIGATION). A GET clears anything armed, so
    /// the next load is never a stale POST.
    fn arm_submission(&self, id: EngineViewId, sub: rustkit_dom::forms::FormSubmission) -> String {
        let policy = self.subresource_referrer(id).policy;
        let Some(view) = self.views.get(&id) else {
            return sub.url;
        };
        let armed = match (sub.is_post(), Url::parse(&sub.url), sub.body, sub.content_type, view.url.clone()) {
            (true, Ok(url), Some(body), Some(content_type), Some(from)) => Some(ArmedPost {
                url,
                body,
                content_type,
                from,
                policy,
                armed_at: std::time::Instant::now(),
                after_nav: view.navs_begun,
            }),
            _ => None,
        };
        *view.armed_post.borrow_mut() = armed;
        sub.url
    }

    /// A `<select>`'s `size`, parsed as HTML's non-negative integer (`"3px"` is 3);
    /// `None` when it is missing or not a number. 0 means the default.
    fn select_size(node: &Rc<Node>) -> Option<u32> {
        let raw = node.get_attribute("size")?;
        let digits: String = raw
            .trim_start_matches(['\t', '\n', '\x0c', '\r', ' '])
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        digits.parse::<u64>().ok().map(|n| n.min(u32::MAX as u64) as u32).filter(|&n| n > 0)
    }

    /// An option's text: its descendant text, leaving out what is inside a `script`
    /// (HTML's or SVG's), as `HTMLOptionElement.text` reads it (Chrome 148).
    fn option_text(option: &Rc<Node>) -> String {
        fn walk(node: &Rc<Node>, out: &mut String) {
            for child in node.children() {
                match &child.node_type {
                    NodeType::Text(data) => out.push_str(data),
                    NodeType::Element { tag_name, .. } if tag_name.eq_ignore_ascii_case("script") => {}
                    NodeType::Element { .. } => walk(&child, out),
                    _ => {}
                }
            }
        }
        let mut out = String::new();
        walk(option, &mut out);
        out
    }

    /// A colour input's value as submitted: the colour as lowercase `#rrggbb`, black when it is not one.
    fn sanitized_colour(value: &str) -> String {
        match rustkit_css::parse_color(value) {
            Some(c) if c.a >= 1.0 => format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b),
            _ => "#000000".to_string(),
        }
    }

    /// A range input's value as submitted (HTML value sanitization): a number clamped to [min, max] and rounded to
    /// the step grid from `min` (ties up; the grid's last point below `max`); the midpoint, rounded the same way,
    /// when it is not a number. `step=any` does not round.
    fn sanitized_range(value: &str, attr: &dyn Fn(&str) -> Option<String>) -> String {
        let num = |k: &str| attr(k).and_then(|v| v.trim().parse::<f64>().ok()).filter(|n| n.is_finite());
        let min = num("min").unwrap_or(0.0);
        let max = num("max").unwrap_or(100.0).max(min);
        let any = attr("step").is_some_and(|s| s.trim().eq_ignore_ascii_case("any"));
        let step = num("step").filter(|s| *s > 0.0).unwrap_or(1.0);
        let wanted = value.trim().parse::<f64>().ok().filter(|n| n.is_finite()).unwrap_or(min + (max - min) / 2.0);
        let mut v = wanted.clamp(min, max);
        if !any {
            let k = (v - min) / step;
            // A value already on the grid goes out as it came; otherwise the grid point, rounded to the decimals
            // of the step and the minimum so that 0.1 steps do not send 0.7000000000000001.
            if (k - k.round()).abs() > 1e-9 {
                let mut snapped = min + (k + 0.5).floor() * step;
                if snapped > max {
                    snapped -= step;
                }
                let decimals = |n: f64| {
                    let t = format!("{n}");
                    t.split_once('.').map_or(0, |(_, f)| f.len()).min(12) as i32
                };
                let scale = 10f64.powi(decimals(step).max(decimals(min)));
                v = (snapped * scale).round() / scale;
            }
        }
        format!("{v}")
    }

    /// The directionality a `dirname` entry reports: the nearest `dir` of ltr or rtl up the tree, or, for `dir=auto`
    /// on the control itself, that of the first strong character of its value; ltr otherwise.
    fn text_direction(node: &Rc<Node>, value: &str) -> &'static str {
        let mut cur = Some(node.clone());
        while let Some(n) = cur {
            if let Some(dir) = n.get_attribute("dir") {
                match dir.trim().to_ascii_lowercase().as_str() {
                    "ltr" => return "ltr",
                    "rtl" => return "rtl",
                    "auto" => {
                        // On the control: its value; on an ancestor: that element's text.
                        let own;
                        let text = if Rc::ptr_eq(&n, node) {
                            value
                        } else {
                            own = n.text_content();
                            own.as_str()
                        };
                        for c in text.chars() {
                            if matches!(c, '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}') {
                                return "rtl";
                            }
                            if c.is_alphabetic() {
                                return "ltr";
                            }
                        }
                        return "ltr";
                    }
                    _ => {}
                }
            }
            cur = n.parent();
        }
        "ltr"
    }

    /// Build the submission of `form`. `submitter` is the button that
    /// submitted it (by raw NodeId): its own name and value go with the
    /// form's data, in tree order. The same limits as
    /// [`Self::form_submission_for_focus`].
    fn form_submission(
        &self,
        id: EngineViewId,
        form: &Rc<Node>,
        submitter: Option<usize>,
    ) -> Option<rustkit_dom::forms::FormSubmission> {
        use rustkit_dom::forms::{FormDataEntry, FormDataValue, FormState};

        let view = self.views.get(&id)?;
        // What script set in this turn (a select's option, a field's value) before it
        // submitted: the writes reach the control states only at the turn's flush,
        // and the submission is built before it (NAV-FORMS).
        if let Some(bindings) = view.live_bindings() {
            Self::apply_script_control_writes(
                &mut view.lay.edit_states.borrow_mut(),
                &mut view.lay.checked_states.borrow_mut(),
                bindings,
            );
        }
        let doc_url = view.url.clone()?;
        let base = view.base_url().unwrap_or_else(|| doc_url.clone());
        let document = view.document.clone()?;
        let NodeType::Element {
            attributes: form_attrs,
            ..
        } = &form.node_type
        else {
            return None;
        };
        // The submitter's `formaction` and `formmethod` win over the form's (HTML
        // §4.10.21.3 steps 11 and 8).
        let submitter_node = submitter.and_then(|raw| document.get_node(rustkit_dom::NodeId::new(raw)));
        let from_submitter = |name: &str| submitter_node.as_ref().and_then(|b| b.get_attribute(name).map(|v| v.to_string()));

        // The action: an empty one is the document's URL, anything else is parsed
        // against the document base URL (`<base href>`); both are Chrome 148's
        // (NAV-FORMS). It used to be the document's URL for both.
        let action = from_submitter("formaction").or_else(|| form_attrs.get("action").cloned()).unwrap_or_default();
        let action = if action.trim().is_empty() {
            doc_url.to_string()
        } else {
            base.join(action.trim()).map(|u| u.to_string()).unwrap_or(action)
        };
        let state = FormState::new();
        state.set_action(action);
        if let Some(m) = from_submitter("formmethod").or_else(|| form_attrs.get("method").cloned()) {
            state.set_method(rustkit_dom::forms::FormMethod::from_str(&m));
        }
        // The submitter's `formtarget` wins over the form's `target`: another target is
        // a new tab ([`Self::submission_here`], WINDOW-OPEN).
        if let Some(t) = from_submitter("formtarget").or_else(|| form_attrs.get("target").cloned()) {
            state.set_target(t);
        }
        // `rel` decides whether that tab gets an opener (Chrome 148).
        if let Some(rel) = form_attrs.get("rel") {
            state.set_rel(rel.clone());
        }

        // GET and POST navigate; `method=dialog` closes a dialog and loads nothing.
        if !matches!(
            state.method(),
            rustkit_dom::forms::FormMethod::Get | rustkit_dom::forms::FormMethod::Post
        ) {
            debug!(?id, "Form submit skipped: not a GET or POST form");
            return None;
        }
        // The submitter's own `formenctype` overrides the form's enctype (POST-NAVIGATION).
        if let Some(enctype) = from_submitter("formenctype").or_else(|| form_attrs.get("enctype").cloned()) {
            state.set_enctype(rustkit_dom::forms::FormEnctype::from_str(&enctype.trim().to_ascii_lowercase()));
        }

        // The form's controls in tree order (HTML "constructing the entry list"): its
        // form-associated elements, those a `form="id"` names it from anywhere in the
        // document included, and those naming another form left out (NAV-FORMS).
        let form_raw = form.id.raw();
        let owner_of = |node: &Rc<Node>| -> Option<usize> {
            if let Some(named) = node.get_attribute("form") {
                return document
                    .get_element_by_id(named)
                    .filter(|f| f.tag_name().is_some_and(|t| t.eq_ignore_ascii_case("form")))
                    .map(|f| f.id.raw());
            }
            let mut cur = node.parent()?;
            loop {
                if cur.tag_name().is_some_and(|t| t.eq_ignore_ascii_case("form")) {
                    return Some(cur.id.raw());
                }
                cur = cur.parent()?;
            }
        };
        let mut entries = Vec::new();
        let mut stack = vec![document.root().clone()];
        while let Some(node) = stack.pop() {
            for child in node.children().into_iter().rev() {
                stack.push(child);
            }
            let NodeType::Element { tag_name, attributes, .. } = &node.node_type else {
                continue;
            };
            let tag = tag_name.to_ascii_lowercase();
            if !matches!(tag.as_str(), "button" | "input" | "textarea" | "select") {
                continue;
            }
            if owner_of(&node) != Some(form_raw) {
                continue;
            }
            let is_submitter = submitter == Some(node.id.raw());
            // An image button is successful only as the submitter, and sends where it
            // was clicked, from its padding edge: `name.x` and `name.y`, or `x` and `y`
            // with no name; (0, 0) for a click that was not a person's at a point
            // (a key, `click()`, `requestSubmit()`). Chrome 148.
            if tag == "input" && attributes.get("type").is_some_and(|t| t.trim().eq_ignore_ascii_case("image")) {
                if is_submitter && !Self::in_disabled_control(node.clone()) {
                    let (x, y) = view
                        .image_click
                        .get()
                        .filter(|(n, _, _)| *n == node.id.raw())
                        .map_or((0, 0), |(_, x, y)| (x, y));
                    let name = attributes.get("name").cloned().unwrap_or_default();
                    for (axis, at) in [("x", x), ("y", y)] {
                        let key = if name.is_empty() { axis.to_string() } else { format!("{name}.{axis}") };
                        entries.push(FormDataEntry { name: key, value: FormDataValue::String(at.to_string()) });
                    }
                }
                continue;
            }
            // A control without a name is not successful (HTML §4.10), and disabled
            // controls (their own `disabled`, or a disabled fieldset's) never submit.
            let name = attributes.get("name").cloned().unwrap_or_default();
            if name.is_empty() || Self::in_disabled_control(node.clone()) {
                continue;
            }
            let string = |value: String| FormDataEntry { name: name.clone(), value: FormDataValue::String(value) };
            match tag.as_str() {
                // A button is successful only as the submitter.
                "button" => {
                    let kind = attributes.get("type").map(|t| t.to_ascii_lowercase());
                    if is_submitter && !matches!(kind.as_deref(), Some("button" | "reset")) {
                        entries.push(string(attributes.get("value").cloned().unwrap_or_default()));
                    }
                }
                // Each selected option. A drop-down (no `multiple`, display size 1) with
                // none selected submits the one it shows, the first enabled; a list box
                // (`size` above 1) with none selected submits nothing. An option's value
                // is its `value`, else its text (Chrome 148).
                "select" => {
                    let options = select_popup::options_of(&node);
                    let live = view.lay.checked_states.borrow();
                    let selected = |o: &select_popup::SelectOption| live.get(&o.node).copied().unwrap_or(o.default_selected);
                    let multiple = node.get_attribute("multiple").is_some();
                    let drop_down = !multiple && Self::select_size(&node).is_none_or(|n| n <= 1);
                    let picked: Vec<usize> = if multiple {
                        (0..options.len()).filter(|&i| selected(&options[i])).collect()
                    } else if drop_down || options.iter().any(selected) {
                        select_popup::displayed_index(&options, selected).into_iter().collect()
                    } else {
                        Vec::new()
                    };
                    for i in picked {
                        let option = &options[i];
                        if option.disabled {
                            continue;
                        }
                        let Some(option_node) = document.get_node(rustkit_dom::NodeId::new(option.node)) else {
                            continue;
                        };
                        let value = match option_node.get_attribute("value") {
                            Some(v) => v.to_string(),
                            None => Self::option_text(&option_node)
                                .split(|c: char| matches!(c, '\t' | '\n' | '\x0c' | '\r' | ' '))
                                .filter(|w| !w.is_empty())
                                .collect::<Vec<_>>()
                                .join(" "),
                        };
                        entries.push(string(value));
                    }
                }
                _ => {
                    let kind = attributes.get("type").map(|t| t.to_lowercase()).unwrap_or_else(|| "text".into());
                    // A file input with nothing chosen sends one empty file (Chrome 148: `name=` in a GET).
                    if kind == "file" {
                        entries.push(FormDataEntry {
                            name: name.clone(),
                            value: FormDataValue::File { name: String::new(), content: Vec::new() },
                        });
                        continue;
                    }
                    let skip = matches!(kind.as_str(), "button" | "reset" | "image")
                        || (kind == "submit" && !is_submitter)
                        || (matches!(kind.as_str(), "checkbox" | "radio")
                            && !self.checked_in(id, node.id.raw(), attributes));
                    if skip {
                        continue;
                    }
                    // A button's value is its attribute; edit state (seeded on focus) is
                    // a text control's.
                    let value = (kind != "submit")
                        .then(|| self.edit_value_in(id, node.id.raw()))
                        .flatten()
                        .map(|(v, _)| v)
                        .unwrap_or_else(|| {
                            if tag == "textarea" {
                                node.text_content()
                            } else if kind == "submit" && !attributes.contains_key("value") {
                                // A submit button with no value sends its label (Chrome 148).
                                "Submit".into()
                            } else if matches!(kind.as_str(), "checkbox" | "radio") {
                                attributes.get("value").cloned().unwrap_or_else(|| "on".into())
                            } else {
                                attributes.get("value").cloned().unwrap_or_default()
                            }
                        });
                    // A hidden `_charset_` carries the encoding; a colour is sanitised to lowercase #rrggbb (any CSS colour
                    // Chrome parses, else black); a range is clamped and stepped (Chrome 148).
                    let value = if kind == "hidden" && name.eq_ignore_ascii_case("_charset_") {
                        "UTF-8".to_string()
                    } else if kind == "color" {
                        Self::sanitized_colour(&value)
                    } else if kind == "range" {
                        Self::sanitized_range(&value, &|k| attributes.get(k).cloned())
                    } else {
                        value
                    };
                    // `dirname` adds the control's directionality after its value, for the text-like types.
                    let dirname_applies = tag == "textarea"
                        || !matches!(
                            kind.as_str(),
                            "button" | "reset" | "file" | "image" | "submit" | "checkbox" | "radio" | "number" | "date"
                                | "month" | "week" | "time" | "datetime-local" | "color" | "range"
                        );
                    let dir = dirname_applies.then(|| attributes.get("dirname").cloned()).flatten().map(|d| {
                        let dir = Self::text_direction(&node, &value);
                        (d, dir)
                    });
                    entries.push(string(value));
                    if let Some((dirname, dir)) = dir {
                        entries.push(FormDataEntry { name: dirname, value: FormDataValue::String(dir.into()) });
                    }
                }
            }
        }

        // A form with no successful controls still submits (HTML form
        // submission algorithm): a GET goes to `action?`.
        Some(state.create_submission(doc_url.as_str(), &entries))
    }

}

impl layout_ctx::LayoutCtx {
    /// The selected characters `[start, end)` of a text control in the view
    /// being laid out, when its selection is not collapsed. The edit state
    /// counts bytes; the painter counts characters.
    fn edit_selection(&self, node_raw: usize) -> Option<(usize, usize)> {
        self.with_building_lay(|lay| {
            let states = lay.edit_states.borrow();
            let state = states.get(&node_raw)?;
            let sel = state.selection().normalize();
            let value = state.value();
            (!sel.is_collapsed()).then(|| {
                (selection::char_of_byte(&value, sel.start), selection::char_of_byte(&value, sel.end))
            })
        })
        .flatten()
    }

    /// Current value of a control's live edit state, if it has one.
    ///
    /// Layout reads through this so an edited field renders its typed text
    /// while the DOM attribute stays untouched.
    /// The caret of a control's live edit state as the painter takes it: a
    /// CHARACTER index into the value, as `edit_selection` gives the
    /// selection (the edit state counts UTF-8 bytes; after `é` the painter
    /// put the caret a character too far right). CARET-ONE-RUN.
    fn edit_caret(&self, node_raw: usize) -> Option<usize> {
        self.edit_value(node_raw)
            .map(|(value, caret)| selection::char_of_byte(&value, caret))
    }

    pub fn edit_value(&self, node_raw: usize) -> Option<(String, usize)> {
        // Resolves against the view currently being laid out; outside a
        // build there is no unambiguous answer, so it declines rather than
        // guessing across views.
        self.with_building_lay(|lay| {
            lay.edit_states
                .borrow()
                .get(&node_raw)
                .map(|s| (s.value(), s.caret_position()))
        })
        .flatten()
    }

    /// Resolve a possibly-relative resource URL against the document being
    /// laid out.
    ///
    /// The load path already resolves and caches under the ABSOLUTE url
    /// (`discover_images`), while layout and paint used the raw attribute —
    /// so `src="portal/img/logo.png"` was cached under
    /// `https://.../portal/img/logo.png` and then looked up under
    /// `portal/img/logo.png`, matching nothing. Paint additionally re-parsed
    /// it and logged `Invalid URL for image` once per image PER FRAME (1120
    /// warnings in one live session). One resolution point, at build, fixes
    /// the cache key, the natural size, and the paint lookup together.
    fn resolve_resource_url(&self, raw: &str) -> Option<Url> {
        self.building.borrow().as_ref()?;
        match self.building_base_url() {
            Some(base) => base.join(raw).ok(),
            None => Url::parse(raw).ok(),
        }
    }
}

impl Engine {

    /// A view's viewport in CSS px, as `relayout` sizes it: the headless
    /// bounds if it has them, otherwise its host surface.
    fn view_viewport(&self, id: EngineViewId) -> Option<(f32, f32)> {
        let view = self.views.get(&id)?;
        let bounds = match view.headless_bounds {
            Some(b) => b,
            None => self
                .presenter
                .as_ref()?
                .host_bounds(view.viewhost_id)
                .ok()?,
        };
        Some((bounds.width as f32, bounds.height as f32))
    }

    /// Same, against a named view. Used where the build scope has already
    /// been cleared (display-list assembly runs after the layout build).
    fn resolve_resource_url_in(&self, id: EngineViewId, raw: &str) -> Option<Url> {
        match self.views.get(&id).and_then(|v| v.base_url()).as_ref() {
            Some(base) => base.join(raw).ok(),
            None => Url::parse(raw).ok(),
        }
    }

    /// Whether a checkbox or radio button in a SPECIFIC view is checked:
    /// what a click or script last set, else its `checked` attribute.
    fn checked_in(&self, id: EngineViewId, node_raw: usize, attributes: &rustkit_dom::AttrMap) -> bool {
        self.views
            .get(&id)
            .and_then(|v| v.lay.checked_states.borrow().get(&node_raw).copied())
            .unwrap_or_else(|| attributes.contains_key("checked"))
    }

}

impl layout_ctx::LayoutCtx {
    /// An element's attributes as the build of the current view reads
    /// them: an `<input>`'s with `checked` present exactly when the control
    /// is checked, and the hovered (pressed) element's and its ancestors'
    /// with [`HOVER_MARK`] ([`ACTIVE_MARK`]). Selector matching (`:checked`,
    /// `:hover` and `:active`, also on an ancestor or a sibling) and the
    /// control's box read the attribute map, so this one substitution is
    /// what makes them follow a click and the pointer.
    fn live_attributes<'a>(
        &self,
        node: &Rc<Node>,
        tag_lower: &str,
        attributes: &'a rustkit_dom::AttrMap,
    ) -> std::borrow::Cow<'a, rustkit_dom::AttrMap> {
        let node_raw = node.id.raw();
        let read = self.with_building_lay(|lay| {
            let checked = match tag_lower {
                "input" | "option" => lay
                    .checked_states.borrow()
                    .get(&node_raw)
                    .copied()
                    .filter(|checked| *checked != attributes.contains_key(checkedness_attribute(tag_lower))),
                _ => None,
            };
            let hovered = lay.hover_chain.borrow().contains(&node_raw);
            let active = lay.active_chain.borrow().contains(&node_raw);
            // CH2.E22: the focused element (`:focus`, `:focus-visible`) and
            // the elements above it (`:focus-within`).
            let focus = {
                let chain = lay.focus_chain.borrow();
                match chain.iter().position(|raw| *raw == node_raw) {
                    None => FocusMarks::default(),
                    Some(at) => FocusMarks {
                        focus: at == 0,
                        within: true,
                        visible: at == 0 && lay.focus_visible.get(),
                    },
                }
            };
            // INDETERMINATE-DEFAULT-PSEUDO: `:indeterminate` and `:default` from the tree and the live state.
            let form_state = form_state_marks(
                node,
                tag_lower,
                attributes,
                &|other, own| {
                    let live = lay.checked_states.borrow().get(&other.id.raw()).copied();
                    live.unwrap_or_else(|| own.contains_key("checked"))
                },
                lay.checked_states.borrow().get(&(node_raw | rustkit_bindings::INDETERMINATE_KEY_BIT)) == Some(&true),
            );
            (checked, hovered, active, focus, form_state)
        });
        let Some((checked, hovered, active, focus, form_state)) = read else {
            return std::borrow::Cow::Borrowed(attributes);
        };
        if checked.is_none() && !hovered && !active && !focus.within && form_state == (false, false) {
            return std::borrow::Cow::Borrowed(attributes);
        }
        let mut attributes = attributes.clone();
        match checked {
            Some(true) => {
                attributes.insert(checkedness_attribute(tag_lower).to_string(), String::new());
            }
            Some(false) => {
                attributes.remove(checkedness_attribute(tag_lower));
            }
            None => {}
        }
        if form_state.0 {
            attributes.insert(INDETERMINATE_MARK.to_string(), String::new());
        }
        if form_state.1 {
            attributes.insert(DEFAULT_MARK.to_string(), String::new());
        }
        if hovered {
            attributes.insert(HOVER_MARK.to_string(), String::new());
        }
        if active {
            attributes.insert(ACTIVE_MARK.to_string(), String::new());
        }
        for (on, mark) in [
            (focus.focus, FOCUS_MARK),
            (focus.within, FOCUS_WITHIN_MARK),
            (focus.visible, FOCUS_VISIBLE_MARK),
        ] {
            if on {
                attributes.insert(mark.to_string(), String::new());
            }
        }
        std::borrow::Cow::Owned(attributes)
    }
}

/// The focus pseudo-classes one element matches (CH2.E22).
#[derive(Default, Clone, Copy)]
struct FocusMarks {
    focus: bool,
    within: bool,
    visible: bool,
}

impl Engine {

    /// The HTTP status the view's document came with: 200 for an ordinary
    /// page, 403 or 404 for a server's error page shown as the page. None
    /// for a document that came from no response.
    pub fn http_status(&self, id: EngineViewId) -> Option<u16> {
        self.views.get(&id).and_then(|v| v.http_status)
    }

    /// Live value + caret for a control in a SPECIFIC view.
    pub fn edit_value_in(&self, id: EngineViewId, node_raw: usize) -> Option<(String, usize)> {
        self.views
            .get(&id)?
            .lay.edit_states.borrow()
            .get(&node_raw)
            .map(|s| (s.value(), s.caret_position()))
    }

    /// Make a view's NATIVE view the window's first responder so the OS
    /// routes keyboard events to it. Engine-side focus (focused_node) decides
    /// which element gets the keys; this decides whether the keys arrive at
    /// all. Two systems, both required.
    pub fn grab_keyboard(&self, id: EngineViewId) {
        let Some(presenter) = self.presenter.as_ref() else {
            return;
        };
        if let Some(view) = self.views.get(&id) {
            presenter.grab_keyboard(view.viewhost_id);
        }
    }

    /// The DOM node currently holding focus in a view, if any.
    pub fn focused_node(&self, id: EngineViewId) -> Option<rustkit_dom::NodeId> {
        self.views.get(&id).and_then(|v| v.lay.focused_node.get())
    }

    /// Whether the focused element is a text field: a text-like `<input>`
    /// (number included), a `<textarea>`, or editable content
    /// (`contenteditable`). The window sends the editing chords (Cmd+A/C/V/
    /// X/Z, Cmd+arrows) to the page only then; with a link, button or
    /// `<select>` focused they stay menu shortcuts (CH2.E1 R1).
    pub fn focused_is_text_control(&self, id: EngineViewId) -> bool {
        let Some(view) = self.views.get(&id) else {
            return false;
        };
        let Some(doc) = view.document.as_ref() else {
            return false;
        };
        let Some(node) = view.lay.focused_node.get().and_then(|n| doc.get_node(n)) else {
            return false;
        };
        is_text_field(&node)
    }

    /// Get the current scroll offset of a view.
    pub fn get_scroll_offset(&self, id: EngineViewId) -> Result<(f32, f32), EngineError> {
        let view = self.views.get(&id).ok_or(EngineError::ViewNotFound(id))?;
        Ok(view.scroll_offset)
    }

    /// Set the scroll offset directly.
    pub fn set_scroll_offset(
        &mut self,
        id: EngineViewId,
        x: f32,
        y: f32,
    ) -> Result<(), EngineError> {
        let view = self
            .views
            .get_mut(&id)
            .ok_or(EngineError::ViewNotFound(id))?;

        view.scroll_offset = (
            x.max(0.0).min(view.max_scroll_offset.0),
            y.max(0.0).min(view.max_scroll_offset.1),
        );

        debug!(?id, offset = ?view.scroll_offset, "Scroll offset set");
        Ok(())
    }

    /// Focus a view.
    pub fn focus_view(&self, id: EngineViewId) -> Result<(), EngineError> {
        let view = self.views.get(&id).ok_or(EngineError::ViewNotFound(id))?;

        debug!(?id, "Focusing view");

        self.presenter.as_ref().unwrap().focus(view.viewhost_id)?;

        Ok(())
    }

    /// Set view visibility.
    pub fn set_view_visible(&self, id: EngineViewId, visible: bool) -> Result<(), EngineError> {
        let view = self.views.get(&id).ok_or(EngineError::ViewNotFound(id))?;

        debug!(?id, visible, "Setting view visibility");

        self.presenter
            .as_ref()
            .unwrap()
            .set_visible(view.viewhost_id, visible)?;

        Ok(())
    }

    /// Whether a page's script navigation is followed (and, on the content
    /// thread, ends the load that asked for it; LAT17).
    pub(crate) fn follows_script_navigation(&self) -> bool {
        self.config.follows_script_navigation
    }

    /// Load a URL in a view.
    /// What the current document's scripts did on load: one record per
    /// `<script>` in execution order, then any exception that escaped a
    /// lifecycle listener or timer callback.
    pub fn script_log(&self, id: EngineViewId) -> Option<&[ScriptRecord]> {
        self.views.get(&id).map(|v| v.script_log.as_slice())
    }

    /// The view's Inspector: its event buffer and sinks. The handle can be
    /// kept and read from any thread, including while the page's script is
    /// running ([`Inspector::snapshot_since`]); reading runs no script.
    pub fn inspector(&self, id: EngineViewId) -> Option<Arc<Inspector>> {
        self.views.get(&id).map(|v| v.inspector.clone())
    }

    /// Send the view's Inspector events to `sink` from now on (this turns
    /// recording on for the view). Console capture and rejection tracking
    /// are set up when a document is committed, so attach before loading.
    pub fn add_inspector_sink(
        &mut self,
        id: EngineViewId,
        sink: Box<dyn InspectorSink>,
    ) -> Result<(), EngineError> {
        let view = self.views.get(&id).ok_or(EngineError::ViewNotFound(id))?;
        view.inspector.add_sink(sink);
        Ok(())
    }

    /// Collect the document's `<script>`s in document order and start
    /// fetching the external ones. The returned feed borrows nothing from
    /// the engine, so `load_url` drives it alongside `load_subresources`:
    /// script bytes arrive while stylesheets, images and fonts do, instead
    /// of after them. Each script lands in its own slot as it arrives, and
    /// the run takes it from there (LAT17). A fetch that is still waiting
    /// when the network cap runs out fails; that cap is not the script
    /// budget.
    fn fetch_page_scripts(
        &self,
        id: EngineViewId,
        base: &Url,
        policy: Option<Arc<FetchPolicy>>,
    ) -> Option<ScriptFeed> {
        let document = self.views.get(&id).and_then(|v| v.document.clone())?;
        // The document's own URL, for what each fetched script's errors may say.
        let page_url = self.views.get(&id).and_then(|v| v.url.clone());

        // Collect in document order.
        enum Body {
            Inline(String),
            /// The `src`, and a classic script's `crossorigin` credentials mode (SCRIPT-CROSSORIGIN-MODE).
            External(Url, Option<rustkit_net::CredentialsMode>),
        }
        let mut entries: Vec<(String, usize, Result<(ScriptTiming, Body), ScriptOutcome>, bool, &'static str)> =
            Vec::new();
        let mut index = 0usize;
        // Inline import maps, for resolving the module graph prefetch.
        let mut import_maps: Vec<String> = Vec::new();
        // The base URL in force where the parser meets each script: the first `<base
        // href>` before it in tree order, else the document's address (Chrome 148: a
        // `<script src>` before the `<base>` is fetched from the address, one after it
        // from the base; NAV-FORMS-2). This is `document_base_url` frozen at the script.
        let mut frozen_base: Option<Url> = None;
        let mut parser_sheets = rustkit_dom::ParserSheets::default();
        document.traverse(|node| {
            record_parser_sheet(&mut parser_sheets, node, entries.len());
            if frozen_base.is_none() && node.tag_name().is_some_and(|t| t.eq_ignore_ascii_case("base")) {
                if let Some(href) = node.get_attribute("href") {
                    frozen_base = Some(base.join(href.trim()).unwrap_or_else(|_| base.clone()));
                }
            }
            if node.tag_name().map(|t| t.eq_ignore_ascii_case("script")) != Some(true) {
                return;
            }
            let script_base = frozen_base.as_ref().unwrap_or(base);
            if node.get_attribute("src").is_none()
                && node
                    .get_attribute("type")
                    .is_some_and(|t| t.trim().eq_ignore_ascii_case("importmap"))
            {
                import_maps.push(node.text_content());
            }
            let Some(timing) = script_timing(node) else { return };
            index += 1;
            let kind = match timing {
                _ if is_module_script(node) => "module",
                Ok(ScriptTiming::Defer) => "defer",
                Ok(ScriptTiming::Async) => "async",
                _ => "parser",
            };
            let src = node.get_attribute("src").map(str::trim);
            let label = match src {
                // Not the text itself: what does not parse cannot be reduced
                // to origin and path, and its query may carry a session.
                Some(s) => script_base.join(s).map(|u| u.to_string()).unwrap_or_else(|_| format!("unparseable#{index}")),
                None => format!("inline#{index}"),
            };
            let entry = timing.and_then(|timing| match src {
                Some(s) => script_base
                    .join(s)
                    .map(|u| (timing, Body::External(u, script_cors::credentials(node.get_attribute("crossorigin")))))
                    .map_err(|_| ScriptOutcome::Skipped("unparseable src")),
                None => Ok((timing, Body::Inline(node.text_content()))),
            });
            entries.push((label, node.id.raw(), entry, is_module_script(node), kind));
        });
        // A document with no scripts still has a lifecycle: `load` fires and
        // the timers run (a `<meta http-equiv=refresh>`'s among them).

        // Each fetch has its own network cap, from when it starts. The
        // script budget is not spent here: a slow script still runs once
        // its body arrives.

        // Fetch every external script concurrently, keeping document order.
        use futures::{stream::StreamExt, FutureExt};
        const MAX_CONCURRENT_SCRIPT_LOADS: usize = 8;
        let loader = self.loader.clone();
        let referrer = self.subresource_referrer(id);
        let base = base.clone();
        let inspector = self.views.get(&id).map(|v| v.inspector.clone())?;
        // The module map keys the fetch, not just the evaluation: tags that
        // name one module URL share one request and its answer, as in
        // Chromium. A store page names one component module from each of
        // its instances (S12: 220 tags, 31 URLs); fetching each tag's copy
        // queued the duplicates behind the window below and held the first
        // script back by seconds.
        type SharedModuleFetch = futures::future::Shared<
            futures::future::LocalBoxFuture<'static, Result<(String, String), ScriptOutcome>>,
        >;
        let mut module_fetches: HashMap<Url, SharedModuleFetch> = HashMap::new();
        // S15: each module script's static import graph is fetched as soon
        // as the script's source is in hand, concurrently with the page's
        // other script fetches (see `module_prefetch`). The walk stops when
        // the scripts are all in; it never holds them. Boa takes the
        // answers (or awaits the one still out) when it asks for those
        // imports at run time.
        let prefetch = module_prefetch::ModulePrefetch::default();
        let (discovered, discoveries) = futures::channel::mpsc::unbounded::<module_prefetch::DiscoveredModule>();
        let walker = match &policy {
            Some(policy) if entries.iter().any(|(_, _, entry, is_module, _)| *is_module && entry.is_ok()) => {
                Some(module_prefetch::walk(
                    discoveries,
                    prefetch.clone(),
                    policy.clone(),
                    loader.clone(),
                    base.clone(),
                    import_maps,
                    tokio::time::Instant::now() + SCRIPT_NETWORK_CAP,
                    inspector.clone(),
                ))
            }
            _ => None,
        };
        // What the run needs before anything arrives: the label (for a
        // cancel record), the kind, and the pass the script runs in.
        let meta: Vec<(String, &'static str, u8)> = entries
            .iter()
            .map(|(label, _, entry, is_module, kind)| {
                let pass = match entry {
                    Ok((ScriptTiming::Classic, _)) => 0,
                    Ok((ScriptTiming::Defer, _)) => 1,
                    Ok((ScriptTiming::Async, _)) => 2,
                    // A module that cannot be fetched keeps its place so
                    // its `error` fires in order; a classic one is logged
                    // in its place.
                    Err(_) if *is_module => 1,
                    Err(_) => 0,
                };
                (label.clone(), *kind, pass)
            })
            .collect();
        let slots: Rc<std::cell::RefCell<Vec<Option<FetchedScript>>>> =
            Rc::new(std::cell::RefCell::new((0..meta.len()).map(|_| None).collect()));
        let scripts = futures::stream::iter(entries.into_iter().enumerate().map(move |(position, (label, node_id, entry, is_module, kind))| {
                let loader = loader.clone();
                let referrer = referrer.clone();
                let policy = policy.clone();
                let base = base.clone();
                let inspector = inspector.clone();
                let discovered = discovered.clone();
                let shared_module = match &entry {
                    Ok((_, Body::External(url, _))) if is_module => {
                        let shared = module_fetches.entry(url.clone()).or_insert_with(|| {
                            let (policy, loader, base, inspector, url) =
                                (policy.clone(), loader.clone(), base.clone(), inspector.clone(), url.clone());
                            async move {
                                let Some(policy) = policy else {
                                    return Err(ScriptOutcome::FetchFailed(FetchFailure::Transport(
                                        "no network policy for this page".into(),
                                    )));
                                };
                                let guard = inspector
                                    .begin_request(&url, "GET", ResourceType::Module, Some("parser"))
                                    .map(|g| g.waits_on(&rustkit_net::policy::SlotWait::new()));
                                let wait = guard.as_ref().and_then(|g| g.slot()).cloned();
                                let fetch = policy.fetch_module_waited(&loader, &url, &base, wait.as_ref());
                                let deadline = tokio::time::Instant::now() + SCRIPT_NETWORK_CAP;
                                let guard = guard.map(|g| g.deadline(deadline));
                                let fetched = tokio::time::timeout_at(deadline, fetch).await;
                                inspector::answer_module(guard, &fetched);
                                match fetched {
                                    Ok(Ok(module)) => Ok((module.final_url.to_string(), module.source)),
                                    Ok(Err(denial)) => Err(ScriptOutcome::FetchFailed(match denial {
                                        rustkit_net::policy::Denial::BadStatus(status) => FetchFailure::Status(status),
                                        denial => FetchFailure::Transport(format!("{denial}")),
                                    })),
                                    Err(_) => Err(ScriptOutcome::FetchFailed(FetchFailure::Transport(
                                        "timed out".into(),
                                    ))),
                                }
                            }
                            .boxed_local()
                            .shared()
                        });
                        Some(shared.clone())
                    }
                    _ => None,
                };
                let page_url = page_url.clone();
                async move {
                    let mut label = label;
                    let external = matches!(entry, Ok((_, Body::External(..))));
                    let requested = match &entry {
                        Ok((_, Body::External(url, _))) => Some(url.clone()),
                        _ => None,
                    };
                    let fetch_started = std::time::Instant::now();
                    // An inline script's errors are the page's; a fetched
                    // one's are until its response is known to be the
                    // document's origin all the way.
                    let mut without_detail = external;
                    let result = match entry {
                        Err(outcome) => Err(outcome),
                        Ok((timing, Body::Inline(text))) => Ok((timing, text)),
                        // A module is fetched through the policy's one
                        // module entry point (script destination, CORS,
                        // JavaScript MIME, 2xx, shield, budgets); its
                        // identity is the URL it ends up at.
                        // One fetch per module URL (see `module_fetches`).
                        Ok((timing, Body::External(..))) if is_module => match shared_module {
                            Some(shared) => shared.await.map(|(final_url, source)| {
                                without_detail = match Url::parse(&final_url) {
                                    Ok(landed) => script_error_detail::without_detail(page_url.as_ref(), requested.iter(), &landed),
                                    Err(_) => true,
                                };
                                label = final_url;
                                (timing, source)
                            }),
                            None => Err(ScriptOutcome::Skipped("module fetch not started")),
                        },
                        Ok((timing, Body::External(url, cors))) => {
                            let fetch = async {
                                let deadline = tokio::time::Instant::now() + SCRIPT_NETWORK_CAP;
                                let guard = inspector
                                    .begin_request(&url, "GET", ResourceType::Script, Some("parser"))
                                    .map(|g| g.timeout_at(deadline, "timed out"));
                                let request = referrer.get_for(url, RequestDestination::Script);
                                let request = match cors {
                                    Some(credentials) => script_cors::cors_request(request, credentials),
                                    None => request,
                                };
                                let fetched = tokio::time::timeout_at(deadline, loader.fetch(request)).await;
                                // `<script crossorigin>`: a response the CORS check refuses is a network error.
                                let refused = match (&fetched, cors) {
                                    (Ok(Ok(response)), Some(credentials)) if response.ok() => {
                                        script_cors::check(page_url.as_ref(), response, credentials).err()
                                    }
                                    _ => None,
                                };
                                match fetched {
                                    Ok(Ok(response)) if response.ok() && refused.is_some() => {
                                        let why = refused.unwrap_or_default();
                                        if let Some(guard) = guard {
                                            guard.received(&response).fail(FailureStage::Cors, "CORS refused");
                                        }
                                        Err(ScriptOutcome::FetchFailed(FetchFailure::Cors(why)))
                                    }
                                    Ok(Ok(response)) if response.ok() => {
                                        // A crossorigin script the CORS check allowed is reported in full.
                                        without_detail = cors.is_none()
                                            && script_error_detail::of_response(page_url.as_ref(), &response);
                                        let received = guard.map(|g| g.received(&response));
                                        match response.text().await {
                                            Ok(text) => {
                                                if let Some(received) = received {
                                                    received.read(text.len());
                                                }
                                                Ok((timing, text))
                                            }
                                            Err(e) => {
                                                if let Some(received) = received {
                                                    received.fail(FailureStage::Decode, "body is not UTF-8");
                                                }
                                                Err(ScriptOutcome::FetchFailed(FetchFailure::Transport(format!("{e}"))))
                                            }
                                        }
                                    }
                                    Ok(Ok(response)) => {
                                        if let Some(guard) = guard {
                                            guard.received(&response).unread();
                                        }
                                        Err(ScriptOutcome::FetchFailed(FetchFailure::Status(response.status.as_u16())))
                                    }
                                    // CORS-HOP-STOP: a redirect the CORS check refused, before its target
                                    // was asked, fails the script as the final response's refusal does.
                                    Ok(Err(rustkit_net::NetError::HttpError(rustkit_http::HttpError::RedirectRefused(why)))) => {
                                        if let Some(guard) = guard {
                                            guard.fail(FailureStage::Cors, "CORS refused");
                                        }
                                        Err(ScriptOutcome::FetchFailed(FetchFailure::Cors(why)))
                                    }
                                    Ok(Err(e)) => {
                                        inspector::fail_net(guard, &e);
                                        Err(ScriptOutcome::FetchFailed(FetchFailure::Transport(format!("{e}"))))
                                    }
                                    Err(_) => Err(ScriptOutcome::FetchFailed(FetchFailure::Transport(
                                        "timed out".into(),
                                    ))),
                                }
                            };
                            fetch.await
                        }
                    };
                    let fetched = ScriptFetched {
                        kind,
                        fetch: external.then(|| fetch_started.elapsed()),
                        arrived: external.then(std::time::Instant::now),
                        without_detail,
                    };
                    // A module's source is in: its imports start now. An
                    // external module's imports resolve against the URL it
                    // was served from (its label), an inline one's against
                    // the document.
                    if let (true, Ok((_, text))) = (is_module, &result) {
                        let base = match &requested {
                            Some(_) => Url::parse(&label).ok(),
                            None => Some(base.clone()),
                        };
                        if let Some(base) = base {
                            let _ = discovered.unbounded_send(module_prefetch::DiscoveredModule {
                                requested,
                                base,
                                source: text.clone(),
                            });
                        }
                    }
                    (position, (label, node_id, result, is_module, fetched))
                }
            }))
            // Started in document order, at most this many at once. A
            // fetch that lands frees its place at once: a slow early script
            // does not hold back the later fetches.
            .buffer_unordered(MAX_CONCURRENT_SCRIPT_LOADS);
        let filled = slots.clone();
        let driver = async move {
            // The stream (and with it every sender) is gone once drained,
            // which is what lets the walker finish.
            let fill = async move {
                let mut scripts = std::pin::pin!(scripts);
                while let Some((position, fetched)) = scripts.next().await {
                    filled.borrow_mut()[position] = Some(fetched);
                }
            };
            let walk = async move {
                if let Some(walker) = walker {
                    walker.await;
                }
            };
            futures::join!(fill, walk);
        }
        .boxed_local();
        Some(ScriptFeed { entries: meta, parser_sheets: Rc::new(parser_sheets), slots, driver: Some(driver), prefetch })
    }

    /// Fetch and run external scripts the page inserted.
    ///
    /// `wait` stays until each script prepared so far has fired `load` or
    /// `error`, or `deadline` passes. That is what holds `window` `load`.
    /// `wait` false only enqueues, and runs a body that has already arrived,
    /// so a script inserted from the load handler does not hold the event.
    /// `true` means the load must stop (cancelled, or the JS engine panicked).
    #[allow(clippy::too_many_arguments)]
    async fn settle_inserted_scripts<P, Fut>(
        &self,
        id: EngineViewId,
        bindings: &DomBindings,
        log: &mut Vec<ScriptRecord>,
        loader: &Arc<ResourceLoader>,
        referrer: &SubresourceReferrer,
        inspector: &Arc<Inspector>,
        watch: Option<&NavWatch>,
        deadline: tokio::time::Instant,
        execute: bool,
        wait: bool,
        pump: &mut P,
    ) -> bool
    where
        P: FnMut(Option<(u64, u32)>) -> Fut,
        Fut: std::future::Future<Output = Option<script_net::Pump>>,
    {
        if nav_cancel::cancelled(watch) {
            return true;
        }
        let Some(inserted) = self.views.get(&id).map(|view| view.live_inserted.clone()) else {
            return true;
        };
        let rounds = if wait { 4 } else { 1 };
        for _ in 0..rounds {
            if nav_cancel::cancelled(watch) {
                inserted.abandon();
                return true;
            }
            let driving = wgate::bucket(wgate::HoldBucket::ScriptNet);
            let driven = nav_cancel::unless_cancelled(
                watch,
                script_net::drive_inserted_scripts(
                    bindings,
                    loader.clone(),
                    referrer,
                    inspector,
                    &inserted,
                    deadline,
                    execute,
                ),
            )
            .await;
            drop(driving);
            let Some(found) = driven else {
                inserted.abandon();
                return true;
            };
            // One drive stops after a fixed number of scripts. A page that
            // inserted more than that still has them queued; keep going
            // while a drive ran something or a response started more.
            let ran = found.requests;
            if Self::absorb_inserted_pump(log, inspector, found, &inserted) {
                return true;
            }
            if !wait {
                break;
            }
            let answered = pump(None).await;
            if let Some(found) = answered {
                let requests = found.requests;
                if Self::absorb_inserted_pump(log, inspector, found, &inserted) {
                    return true;
                }
                if requests == 0 && ran == 0 {
                    break;
                }
            } else if nav_cancel::cancelled(watch) {
                inserted.abandon();
                return true;
            } else {
                break;
            }
        }
        false
    }

    /// Record one inserted-script pump. `true` when the JS engine panicked
    /// and the queue has been dropped.
    fn absorb_inserted_pump(
        log: &mut Vec<ScriptRecord>,
        inspector: &Arc<Inspector>,
        found: script_net::Pump,
        inserted: &script_net::InsertedScripts,
    ) -> bool {
        for record in found.records {
            inspector_glue::log_script(log, inspector, record);
        }
        for message in found.threw {
            // Through `log_script`, as the records are: a limit that ended a continuation here is the
            // load's one stop (#2410).
            inspector_glue::log_script(
                log,
                inspector,
                ScriptRecord {
                    source: "network".into(),
                    bytes: 0,
                    elapsed_ms: 0,
                    outcome: ScriptOutcome::Threw(message),
                },
            );
        }
        if found.poisoned {
            inserted.abandon();
            log.push(ScriptRecord {
                source: "network".into(),
                bytes: 0,
                elapsed_ms: 0,
                outcome: ScriptOutcome::EngineFailed(EngineFailure::Panic),
            });
        }
        found.poisoned
    }

    /// Run the fetched `<script>`s: classic scripts in document order,
    /// then `defer`, then `async`; then `DOMContentLoaded`, `load`, and the
    /// page's timers up to `timer_horizon_ms` of virtual time. External
    /// scripts inserted while the document was loading do not delay
    /// `DOMContentLoaded`. They do delay `window` `load` and `readyState`
    /// `complete`: each runs and fires `load` or `error` first. Every
    /// outcome lands in the view's script log. A script not started once
    /// the budget of JavaScript time is spent is over budget. Network
    /// waits are not part of that budget.
    ///
    /// The document is fully parsed before any script runs, so a script
    /// sees the whole tree rather than the part above it. A script does not
    /// wait for the fetches of the scripts after it (LAT17): each runs once
    /// it and every script before it in its pass are in.
    async fn run_page_scripts(
        &mut self,
        id: EngineViewId,
        mut feed: ScriptFeed,
        budget: std::time::Duration,
        policy: Option<Arc<FetchPolicy>>,
        watch: Option<&NavWatch>,
        yield_inserted: bool,
        serve: Option<&mut ServeFn<'_>>,
    ) {
        // The page's scripts run on the view's bindings and log, taken out of
        // the view for the run so that the engine can lay the page out again
        // between the lifecycle steps (`refresh_layout_for_script`), which
        // needs the view. `&mut self` is held for the whole run, so nothing
        // else can look for them meanwhile.
        let (bindings, mut log) = match self.views.get_mut(&id) {
            Some(view) => match view.bindings.take() {
                Some(bindings) => (bindings, std::mem::take(&mut view.script_log)),
                None => return,
            },
            None => return,
        };
        let _turn = rustkit_js::DiagTurn::enter("load");
        if let Some(watch) = watch {
            rustkit_js::set_diag_nav(watch.nav_id);
        }
        // One budget of JavaScript time for the phase. Each script,
        // callback and microtask drain arms the watchdog on its own; the
        // fetches between them do not.
        let _js = install_load_script_js(&self.config, budget, id, true);
        charge_load_script_js_in_work(&self.config);
        // Out of the view, except while a safe point lends the engine out
        // between two scripts (LAT15): then the view holds them again, so
        // the window's input reaches the page's listeners.
        let mut slot = Some(bindings);
        let load_poisoned = Cell::new(false);
        self.run_page_scripts_with(
            id,
            &mut feed,
            budget,
            policy,
            &mut slot,
            &mut log,
            watch,
            yield_inserted,
            serve,
            &load_poisoned,
        )
        .await;
        let parked = script_net::take_parked_deliveries();
        let handed = script_net::take_handed_requests();
        if let Some(view) = self.views.get_mut(&id) {
            for delivery in parked {
                view.live_requests
                    .push(Box::pin(std::future::ready(delivery)));
            }
            // The timer horizon's requests still out (LOAD-WAITS-ON-TIMER-BEACONS).
            view.live_requests.extend(handed);
        }
        if let Some(view) = self.views.get_mut(&id) {
            log.append(&mut view.script_log);
            view.script_log = log;
            if let Some(bindings) = slot {
                view.bindings = Some(bindings);
            }
            // A panic in a script, listener or timer of the load: no later turn runs script in that context.
            view.doc.script_retired |= load_poisoned.get();
        }
    }

    /// Safe point (c) and its kin while a script's fetch is awaited
    /// (LAT15, LAT17): the bindings go back to the view so the window's
    /// input reaches the listeners the scripts so far added, and come back
    /// after. Without `serve` (or a watch) the load only yields.
    async fn lend_at_safe_point(
        &mut self,
        id: EngineViewId,
        watch: Option<&NavWatch>,
        serve: &mut Option<&mut ServeFn<'_>>,
        slot: &mut Option<DomBindings>,
        log: &mut Vec<ScriptRecord>,
        poisoned: &Cell<bool>,
    ) {
        match (serve.is_some(), watch) {
            (true, Some(watch)) => {
                // PANIC-LEND-AT-SAFE-POINT: a script of this load panicked, so the context may be left
                // mid-call and must run no more script. The view is retired at the panic (here, before
                // the bindings go back to it), not when the load ends: a click or an eval the window
                // sent meanwhile is served at this safe point and would run in it.
                if poisoned.get() {
                    self.retire_script(id);
                }
                if let Some(view) = self.views.get_mut(&id) {
                    view.bindings = slot.take();
                }
                self.safe_point(id, watch, serve).await;
                // What the served commands logged (a listener that threw,
                // one the budget stopped) follows the scripts already run,
                // in time order.
                if let Some(view) = self.views.get_mut(&id) {
                    log.append(&mut view.script_log);
                }
                *slot = self.views.get_mut(&id).and_then(|view| view.bindings.take());
                // The other way round: a command served here panicked (a timer's turn) and its catch site
                // retired the view. The load's own cell follows, or its next parser script runs in the
                // panicked context.
                self.spread_retirement(id);
                if self.views.get(&id).is_some_and(|view| view.doc.script_retired) {
                    poisoned.set(true);
                }
            }
            _ => tokio::task::yield_now().await,
        }
    }

    /// The load ended because its page asked to navigate: the requests the
    /// page made before that still go out, as in Chromium, with nobody to
    /// answer (LAT17). Not when the load goes on (the window did not take
    /// the navigation): the page then gets its answers as usual.
    ///
    /// `queued` was taken from the page before the safe point. If the load
    /// goes on after all, they start as live requests and the page gets its
    /// answers from the live loop, after the load.
    fn send_leaving_requests(
        &mut self,
        id: EngineViewId,
        queued: Vec<rustkit_bindings::NetRequest>,
        policy: &Option<Arc<FetchPolicy>>,
        loader: &Arc<ResourceLoader>,
        inspector: &Arc<Inspector>,
        watch: Option<&NavWatch>,
    ) {
        let Some(policy) = policy.as_ref() else {
            return;
        };
        if queued.is_empty() {
            return;
        }
        if nav_cancel::cancelled(watch) {
            let deadline = tokio::time::Instant::now() + SCRIPT_NETWORK_CAP;
            let sent = script_net::send_for_leaving_page(policy, loader, queued, deadline, inspector);
            debug!(sent, "The page left with requests out: sent, unanswered");
            return;
        }
        let Some(view) = self.views.get_mut(&id) else { return };
        let deadline = tokio::time::Instant::now() + LIVE_REQUEST_TIMEOUT;
        for request in queued {
            let out = view.live_requests.len();
            view.live_requests.push(script_net::start_live(
                policy.clone(),
                loader.clone(),
                request,
                deadline,
                inspector.clone(),
                out,
            ));
        }
    }

    /// What the page has queued for the network and not yet sent.
    fn take_queued_requests(slot: &Option<DomBindings>) -> Vec<rustkit_bindings::NetRequest> {
        let Some(bindings) = slot.as_ref() else { return Vec::new() };
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| bindings.take_net_requests())).unwrap_or_default()
    }

    async fn run_page_scripts_with(
        &mut self,
        id: EngineViewId,
        feed: &mut ScriptFeed,
        _budget: std::time::Duration,
        policy: Option<Arc<FetchPolicy>>,
        slot: &mut Option<DomBindings>,
        log: &mut Vec<ScriptRecord>,
        watch: Option<&NavWatch>,
        yield_inserted: bool,
        mut serve: Option<&mut ServeFn<'_>>,
        poisoned: &Cell<bool>,
    ) {
        let Some(bindings) = slot.as_ref() else { return };
        let horizon_ms = self.config.timer_horizon_ms;
        let post_load_live = self.config.post_load_requests_live;
        let loop_limit = self.config.script_loop_iteration_limit;
        let net_rounds = self.config.script_network_rounds;
        let loader = self.loader.clone();
        let referrer = self.subresource_referrer(id);
        let Some(view) = self.views.get(&id) else { return };
        let document_url = view.url.clone();
        let inspector = view.inspector.clone();
        let view_document = view.document.clone();
        bindings.set_scroll_state(view.scroll_offset, view.max_scroll_offset);
        if view.view_blurred {
            let _ = bindings.set_view_focused(false);
        }
        bindings.set_loop_iteration_limit(loop_limit);
        bindings.set_max_job_iterations(microtask_job_cap(&self.config));
        bindings.set_armed_max_job_iterations(armed_microtask_job_cap(&self.config));

        // Execution order: classic, defer (module scripts run here, in
        // document order with them), async (stable within each). A module
        // whose fetch failed keeps its place so its `error` event fires in
        // order; a classic script failure is only logged, in its place.
        // Each is taken from the feed when its turn comes, waiting for its
        // fetch only then (LAT17).
        let prefetch = feed.prefetch.clone();
        let prefetch = &prefetch;
        let mut order: Vec<usize> = (0..feed.entries.len()).collect();
        order.sort_by_key(|&position| feed.entries[position].2);

        // A panic inside the JS engine leaves its state unknowable: record
        // it and run nothing more on this page.
        // `f` is given the source's label.
        let run = |bindings: &DomBindings, source: String, bytes: usize, f: &dyn Fn(&str) -> Result<(), String>| {
            // Lifecycle steps (`DOMContentLoaded`, `load`, timers) still run
            // after the budget is spent. Only a script not yet started is
            // skipped; that check is at the script loop. With interruption
            // off a step runs to its end, so it is not an over-budget record.
            let started = std::time::Instant::now();
            // One execution: the script or callback, and the microtask drain
            // `evaluate` runs before it returns. The turn is not armed
            // across a later network wait.
            let (caught, stopped) = with_script_js(bindings, || {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&source)))
            });
            let elapsed_ms = started.elapsed().as_millis() as u64;
            let outcome = if stopped {
                log_script_stopped(&source, elapsed_ms, take_script_js_overrun());
                ScriptOutcome::OverBudget
            } else {
                match caught {
                    Ok(Ok(())) => ScriptOutcome::Ran,
                    Ok(Err(message)) => ScriptOutcome::Threw(message),
                    Err(_) => {
                        poisoned.set(true);
                        ScriptOutcome::EngineFailed(EngineFailure::Panic)
                    }
                }
            };
            ScriptRecord {
                source,
                bytes,
                elapsed_ms,
                outcome,
            }
        };
        let strip = |e: rustkit_bindings::BindingError| {
            let message = e.to_string();
            message
                .strip_prefix("JS error: Execution error: ")
                .map(str::to_string)
                .unwrap_or(message)
        };

        // Import maps (inline only, as the spec has it) are read before any
        // module is resolved. A map that is not usable is reported and
        // changes nothing.
        if let Some(document) = view_document.clone() {
            let mut maps: Vec<String> = Vec::new();
            document.traverse(|node| {
                if node.tag_name().map(|t| t.eq_ignore_ascii_case("script")) == Some(true)
                    && node.get_attribute("src").is_none()
                    && node
                        .get_attribute("type")
                        .map(|t| t.trim().eq_ignore_ascii_case("importmap"))
                        .unwrap_or(false)
                {
                    maps.push(node.text_content());
                }
            });
            for text in maps {
                if let Err(message) = bindings.add_import_map(&text) {
                    let record = ScriptRecord {
                        source: "importmap".into(),
                        bytes: text.len(),
                        elapsed_ms: 0,
                        outcome: ScriptOutcome::EngineFailed(EngineFailure::ImportMap(message)),
                    };
                    inspector_glue::log_script(log, &inspector, record);
                }
            }
        }
        let _ = bindings.set_ready_state("loading");
        let scripts_started = std::time::Instant::now();
        let mut frame_at = std::time::Instant::now();
        let modules_fetched = Cell::new(0usize);
        let mut external_scripts = 0usize;
        // What listeners reported while a script ran, for the script log at
        // the next lifecycle step.
        let mut carried: Vec<String> = Vec::new();
        // A cancelled load runs none of the rest; each still gets its one
        // Inspector record, arrived or not.
        let cancel_rest = |feed: &mut ScriptFeed, rest: &mut dyn Iterator<Item = usize>| {
            for position in rest {
                let taken = feed.slots.borrow_mut()[position].take();
                match taken {
                    Some((label, _, _, _, facts)) => facts.cancelled(&inspector, &label),
                    None => {
                        let (label, kind, _) = &feed.entries[position];
                        ScriptFetched { kind, fetch: None, arrived: None, without_detail: true }.cancelled(&inspector, label);
                    }
                }
            }
        };
        let follows = self.config.follows_script_navigation;
        // The leave boundary is offered once per load: a navigation the
        // window does not take (nothing reported it) does not turn every
        // later boundary into a safe point, and the requests later scripts
        // make stay with the load's own pump.
        let mut offered = false;
        let mut rest = order.into_iter();
        // `readyState` has moved on from `loading`.
        let mut parsing_ended = false;
        // Counts the scripts that reach their run, as before LAT17.
        let mut index = 0usize;
        while let Some(position) = rest.next() {
            // Between scripts, on the same cadence as a live turn: the load
            // stays pending and the poll loop publishes the frame.
            //
            // Safe point (c) (LAT15): the bindings go back to the view for
            // it, so a click reaches the listeners the scripts so far added.
            // At once when the last script asked to leave the page: the
            // safe point reports it, and the window's navigation ends this
            // load (LAT17).
            let leaving = follows
                && !offered
                && serve.is_some()
                && slot.as_ref().is_some_and(|bindings| bindings.navigation_requested());
            offered |= leaving;
            if leaving || frame_at.elapsed() >= std::time::Duration::from_millis(LIVE_FRAME_MS) {
                // Taken before the safe point: once the window takes the
                // navigation it raises the interrupt word, and the old
                // page's queue can no longer be read.
                let queued = if leaving { Self::take_queued_requests(slot) } else { Vec::new() };
                feed.alongside(self.lend_at_safe_point(id, watch, &mut serve, slot, log, poisoned)).await;
                frame_at = std::time::Instant::now();
                self.send_leaving_requests(id, queued, &policy, &loader, &inspector, watch);
            }
            // Its fetch, if it is still out. The others keep arriving
            // meanwhile, and the window is served every frame (LAT17).
            let fetched = loop {
                if nav_cancel::cancelled(watch) {
                    debug!("Navigation cancelled: the rest of its scripts do not run");
                    cancel_rest(feed, &mut std::iter::once(position).chain(&mut rest));
                    return;
                }
                if let Some(fetched) = feed.take(position) {
                    break fetched;
                }
                let waiting = wgate::bucket(wgate::HoldBucket::ScriptFetch);
                // Served every frame while it waits; with nothing to serve
                // (the same-thread load) it waits for the slot alone.
                let serving = serve.is_some() && watch.is_some();
                let tick = async move {
                    match serving {
                        true => tokio::time::sleep(std::time::Duration::from_millis(LIVE_FRAME_MS)).await,
                        false => std::future::pending::<()>().await,
                    }
                };
                let arrived = nav_cancel::unless_cancelled(watch, feed.wait_for(position, tick)).await;
                drop(waiting);
                if arrived == Some(false) {
                    feed.alongside(self.lend_at_safe_point(id, watch, &mut serve, slot, log, poisoned)).await;
                    frame_at = std::time::Instant::now();
                }
            };
            let (label, node_id, result, is_module, facts) = fetched;
            // Only a parser-blocking script (classic, no `defer`, no `async`) runs while the parser
            // still has a document to cut: `stop()` from any other finds it finished (Chrome 148).
            let parser_blocking = !is_module && matches!(&result, Ok((ScriptTiming::Classic, _)));
            let source = match result {
                Ok((_, text)) => Ok(text),
                Err(outcome) if is_module => Err(outcome),
                Err(outcome) => {
                    // A classic script that will not run: logged in its place. One the CORS check refused
                    // fires `error` at its element, as in Chrome 148 (SCRIPT-CROSSORIGIN-MODE).
                    let cors = matches!(outcome, ScriptOutcome::FetchFailed(FetchFailure::Cors(_)));
                    let record = ScriptRecord { source: label, bytes: 0, elapsed_ms: 0, outcome };
                    facts.ended(&inspector, &record, None, cors.then_some("error"));
                    inspector_glue::log_script(log, &inspector, record);
                    if let (true, Some(bindings)) = (cors, slot.as_ref()) {
                        let _ = bindings.fire_script_event(node_id, "error");
                    }
                    continue;
                }
            };
            let Some(bindings) = slot.as_ref() else {
                debug!(source = %label, "The page's bindings went away at a safe point: the rest of its scripts do not run");
                facts.cancelled(&inspector, &label);
                cancel_rest(feed, &mut rest);
                return;
            };
            // Between two scripts: a cancelled load runs none of the rest.
            #[cfg(test)]
            load_phase(&format!("script:{index}"));
            index += 1;
            if nav_cancel::cancelled(watch) {
                debug!(source = %label, "Navigation cancelled: the rest of its scripts do not run");
                facts.cancelled(&inspector, &label);
                cancel_rest(feed, &mut rest);
                return;
            }
            // The parser is done once the classic scripts have run: the
            // deferred and module scripts (and the async ones this load runs
            // after them) see `interactive` (HTML §13.2.7 "the end"; Chrome
            // for Testing 148 fires `readystatechange` before the first of
            // them). The DOMContentLoaded step's own update is then a no-op.
            if !parsing_ended && feed.entries[position].2 >= 1 {
                parsing_ended = true;
                // A stop() a handler made before this point has made the document `complete`.
                if !bindings.consume_stop() {
                    let _ = bindings.set_ready_state("interactive");
                }
            }
            let text = match source {
                Ok(text) => text,
                Err(outcome) => {
                    // A module script that could not be fetched: logged, and
                    // its element hears `error`.
                    let record = ScriptRecord {
                        source: label,
                        bytes: 0,
                        elapsed_ms: 0,
                        outcome,
                    };
                    facts.ended(&inspector, &record, None, Some("error"));
                    log.push(record);
                    let _ = bindings.fire_script_event(node_id, "error");
                    continue;
                }
            };
            if poisoned.get() || script_js_exhausted() {
                let record = ScriptRecord {
                    source: label,
                    bytes: text.len(),
                    elapsed_ms: 0,
                    outcome: if poisoned.get() {
                        ScriptOutcome::Skipped("JS engine panicked earlier on this page")
                    } else {
                        ScriptOutcome::OverBudget
                    },
                };
                facts.ended(&inspector, &record, None, None);
                log.push(record);
                continue;
            }
            // A script over MAX_PAGE_SCRIPT_BYTES is not started: Boa's
            // parse of it alone would take more memory than a page should
            // (about 85 bytes per source byte at its peak).
            if text.len() > MAX_PAGE_SCRIPT_BYTES {
                let record = ScriptRecord {
                    source: label,
                    bytes: text.len(),
                    elapsed_ms: 0,
                    outcome: ScriptOutcome::Skipped("too large to run inside the script budget"),
                };
                facts.ended(&inspector, &record, None, None);
                log.push(record);
                continue;
            }
            if is_module {
                // The identity of a module is the URL it was served from; an
                // inline module is the document plus its position.
                let module_url = match (label.strip_prefix("inline#"), &document_url) {
                    (Some(position), Some(document)) => format!("{document}#inline-module-{position}"),
                    _ => label.clone(),
                };
                // Named by the engine, so its positions read `inline#n`; a
                // page module whose URL merely ends the same way does not.
                if module_url != label {
                    inspector.alias_script(&module_url, &label);
                }
                // An inline module is the page's own code; an external one
                // is what its fetch found it to be.
                match (label.starts_with("inline#"), &document_url) {
                    (true, Some(document)) => bindings.register_script(&module_url, document.as_str(), false),
                    _ => bindings.register_script(&module_url, &module_url, facts.without_detail),
                }
                info!(source = %label, bytes = text.len(), "Running module script");
                let module_started = std::time::Instant::now();
                let (begun, begin_stopped) = with_script_js(bindings, || {
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        bindings.begin_module(&module_url, &text)
                    }))
                });
                let (outcome, event) = if begin_stopped {
                    log_script_stopped(
                        &label,
                        module_started.elapsed().as_millis() as u64,
                        take_script_js_overrun(),
                    );
                    (ScriptOutcome::OverBudget, None)
                } else {
                    match begun {
                        Err(_) => {
                            poisoned.set(true);
                            (ScriptOutcome::EngineFailed(EngineFailure::Panic), None)
                        }
                        // A syntax error: the module graph was never built.
                        Ok(Err(message)) => (ScriptOutcome::Threw(message), Some("error")),
                        Ok(Ok(handle)) => {
                            if let (Some(policy), Some(document)) = (&policy, &document_url) {
                                let mut count = modules_fetched.get();
                                let importing = wgate::bucket(wgate::HoldBucket::ScriptNet);
                                let found = feed.alongside(nav_cancel::unless_cancelled(
                                    watch,
                                    script_net::pump_modules(
                                        bindings,
                                        policy,
                                        &loader,
                                        tokio::time::Instant::now() + SCRIPT_NETWORK_CAP,
                                        document,
                                        &mut count,
                                        &inspector,
                                        Some(prefetch),
                                    ),
                                ))
                                .await;
                                drop(importing);
                                let Some(found) = found else {
                                    // Cancelled while its imports were fetched:
                                    // the graph never runs.
                                    facts.cancelled(&inspector, &label);
                                    cancel_rest(feed, &mut rest);
                                    return;
                                };
                                modules_fetched.set(count);
                                if found.poisoned {
                                    poisoned.set(true);
                                }
                            }
                            if script_js_exhausted() {
                                // A module fetch's JavaScript (not the wait) spent
                                // the budget. The graph is not evaluated.
                                if script_js_stopped() {
                                    log_script_stopped(
                                        &label,
                                        script_js_stopped_ms(),
                                        take_script_js_overrun(),
                                    );
                                }
                                (ScriptOutcome::OverBudget, None)
                            } else {
                                let (polled, poll_stopped) = with_script_js(bindings, || {
                                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                        bindings.poll_module(&handle)
                                    }))
                                });
                                if poll_stopped {
                                    log_script_stopped(
                                        &label,
                                        module_started.elapsed().as_millis() as u64,
                                        take_script_js_overrun(),
                                    );
                                    (ScriptOutcome::OverBudget, None)
                                } else {
                                    match polled {
                                        Err(_) => {
                                            poisoned.set(true);
                                            (
                                                ScriptOutcome::EngineFailed(EngineFailure::Panic),
                                                None,
                                            )
                                        }
                                        // Loaded and run (a pending top-level `await` is
                                        // still running): the element hears `load`.
                                        Ok(rustkit_bindings::ModuleState::Done)
                                        | Ok(rustkit_bindings::ModuleState::Evaluating) => {
                                            (ScriptOutcome::Ran, Some("load"))
                                        }
                                        // The graph loaded and ran, and threw: reported,
                                        // and the fetch itself succeeded.
                                        Ok(rustkit_bindings::ModuleState::Threw(message)) => {
                                            (ScriptOutcome::Threw(message), Some("load"))
                                        }
                                        // The graph could not be loaded or linked.
                                        Ok(rustkit_bindings::ModuleState::Failed(message)) => (
                                            ScriptOutcome::Threw(format!(
                                                "module graph failed: {message}"
                                            )),
                                            Some("error"),
                                        ),
                                        Ok(rustkit_bindings::ModuleState::Loading) => (
                                            ScriptOutcome::Threw(
                                                "module imports were not loaded".into(),
                                            ),
                                            Some("error"),
                                        ),
                                    }
                                }
                            }
                        }
                    }
                };
                let elapsed_ms = module_started.elapsed().as_millis() as u64;
                // What the module logged comes before what it threw: module
                // evaluation ends in no `evaluate_script`, which would flush.
                bindings.flush_console();
                let record = ScriptRecord {
                    source: label.clone(),
                    bytes: text.len(),
                    elapsed_ms,
                    outcome,
                };
                facts.ended(&inspector, &record, Some(module_started), event);
                inspector_glue::log_script(log, &inspector, record);
                inspector_glue::drain_script_reports(bindings, &inspector, &mut carried, &label);
                if let Some(event) = event {
                    let _ = bindings.fire_script_event(node_id, event);
                }
                // A `stop()` from a module finds the parser finished: nothing to cut.
                if bindings.take_stop_request() {
                    bindings.mark_parser_stopped();
                    self.release_stopped_images(id, bindings.take_stopped_image_writes());
                }
                continue;
            }
            info!(source = %label, bytes = text.len(), "Running page script");
            // The script runs under a name its positions carry: its
            // `inline#n` label, or for an external one `script#n`, which
            // the Inspector shows as its URL. Not the URL itself: that would
            // make it the base of the script's dynamic `import()`s.
            // The same names with the Inspector on or off, so the script
            // log reads the same either way; only a listening Inspector
            // records which URL each stands for. The console-log switch, when
            // set, records the same names so a log line can show the URL.
            let external: Option<String> = if label.starts_with("inline#") {
                if let Some(url) = document_url.as_ref() {
                    crate::console_log::alias(inspector.view_id(), &label, url.as_str());
                }
                // The page's own code: its `error` events name the document.
                bindings.register_script(&label, document_url.as_ref().map_or("", |url| url.as_str()), false);
                None
            } else {
                external_scripts += 1;
                let name = format!("script#{external_scripts}");
                inspector.alias_script(&name, &label);
                crate::console_log::alias(inspector.view_id(), &name, &label);
                // What its `error` events may say was decided at its fetch.
                bindings.register_script(&name, &label, facts.without_detail);
                Some(name)
            };
            let began = std::time::Instant::now();
            let record = run(bindings, label, text.len(), &|label| {
                let name = external.as_deref().unwrap_or(label);
                // `document.currentScript` is this element while it runs.
                let _ = bindings.set_current_script(Some(node_id));
                let evaluate = || bindings.evaluate_named(&text, name).map(|_| ()).map_err(strip);
                let result = match view_document.as_deref() {
                    Some(doc) if parser_blocking => bindings.with_parser_sheets(doc, &feed.parser_sheets, position, evaluate),
                    _ => evaluate(),
                };
                let _ = bindings.set_current_script(None);
                result
            });
            facts.ended(&inspector, &record, Some(began), None);
            let source = record.source.clone();
            inspector_glue::log_script(log, &inspector, record);
            // What its listeners threw (a synchronous `click()`, an `on*`
            // attribute) is this script's in the Inspector; the script log
            // keeps it for the next lifecycle step (`carried`).
            inspector_glue::drain_script_reports(bindings, &inspector, &mut carried, &source);
            // `window.stop()` in this script: the parser stops where it is. What follows the
            // script in the document was never parsed (Chrome 148), no later parser script runs.
            // The page itself goes on: this script, its timers and its handlers are not stopped.
            if bindings.take_stop_request() {
                // Chrome 148: a stopped document never fires DOMContentLoaded or load.
                bindings.mark_parser_stopped();
                // What was in flight AT the stop() call is let go: the images script had written
                // the `src` of then, which no fetch has started for. A write after the call (the
                // same script, a timer, a later script) loads.
                self.release_stopped_images(id, bindings.take_stopped_image_writes());
                if parser_blocking {
                    if let Some(script) = view_document.as_ref().and_then(|document| document.get_node(rustkit_dom::NodeId::new(node_id))) {
                        let mut at = Some(script);
                        while let Some(node) = at {
                            while let Some(next) = node.next_sibling() {
                                next.remove_from_parent();
                            }
                            at = node.parent();
                        }
                    }
                    cancel_rest(feed, &mut rest);
                    break;
                }
            }
        }
        // The last script (or a promise reaction it queued, drained with
        // it) asked to leave: the same boundary as between two scripts, so
        // the page fires no DOMContentLoaded or `load` (LAT17).
        if follows
            && !offered
            && serve.is_some()
            && slot.as_ref().is_some_and(|bindings| bindings.navigation_requested())
        {
            let queued = Self::take_queued_requests(slot);
            feed.alongside(self.lend_at_safe_point(id, watch, &mut serve, slot, log, poisoned)).await;
            self.send_leaving_requests(id, queued, &policy, &loader, &inspector, watch);
        }
        if poisoned.get() || nav_cancel::cancelled(watch) {
            return;
        }
        let Some(bindings) = slot.as_ref() else { return };

        info!(
            elapsed_ms = scripts_started.elapsed().as_millis() as u64,
            "Page scripts ran (fetching the module graphs included)"
        );
        // What the scripts asked of the network, answered before the
        // lifecycle events fire (a handler can start more; see the rounds).
        // Delivery only: the timers run in their own step below.
        load_phase("network");
        let mut pump = |timers: Option<(u64, u32)>, requests: bool| {
            let policy = policy.clone();
            let loader = loader.clone();
            let document = document_url.clone();
            let modules_fetched = &modules_fetched;
            let inspector = &inspector;
            async move {
                match policy {
                    Some(policy) => {
                        let mut count = modules_fetched.get();
                        // Network requests and dynamic imports alternate:
                        // one can start the other. The deadline is the
                        // network cap, not what is left of the script budget.
                        // Inserted scripts are not fetched here. The ones
                        // prepared while the document is still loading are
                        // settled after DOMContentLoaded and before window
                        // load.
                        let _settling = wgate::bucket(wgate::HoldBucket::ScriptNet);
                        let found = nav_cancel::unless_cancelled(
                            watch,
                            script_net::pump_all(
                                bindings,
                                &policy,
                                &loader,
                                tokio::time::Instant::now() + SCRIPT_NETWORK_CAP,
                                net_rounds,
                                timers,
                                document.as_ref(),
                                &mut count,
                                inspector,
                                requests,
                                post_load_live,
                            ),
                        )
                        .await;
                        modules_fetched.set(count);
                        found
                    }
                    None => None,
                }
            }
        };
        let after_scripts = pump(None, true).await;
        if nav_cancel::cancelled(watch) {
            return;
        }
        if let Some(mut found) = after_scripts {
            for record in found.records.drain(..) {
                inspector_glue::log_script(log, &inspector, record);
            }
            if found.poisoned {
                let record = ScriptRecord {
                    source: "network".into(),
                    bytes: 0,
                    elapsed_ms: 0,
                    outcome: ScriptOutcome::EngineFailed(EngineFailure::Panic),
                };
                inspector_glue::log_script(log, &inspector, record);
                return;
            }
            for message in found.threw {
                let record = ScriptRecord {
                    source: "network".into(),
                    bytes: 0,
                    elapsed_ms: 0,
                    outcome: ScriptOutcome::Threw(message),
                };
                inspector_glue::log_script(log, &inspector, record);
            }
        }

        let timers_ran = Cell::new(0u32);
        let mut yielded = false;
        // Lifecycle events and timers. Listener/callback exceptions are
        // caught in JS and drained after each step.
        let steps: [(&str, &dyn Fn() -> Result<(), String>); 2] = [
            ("event:DOMContentLoaded", &|| {
                if bindings.consume_stop() {
                    return Ok(());
                }
                bindings.set_ready_state("interactive").map_err(strip)?;
                bindings
                    .fire_lifecycle_event(rustkit_bindings::LifecycleTarget::Document, "DOMContentLoaded")
                    .map_err(strip)?;
                bindings
                    .fire_lifecycle_event(rustkit_bindings::LifecycleTarget::Window, "DOMContentLoaded")
                    .map_err(strip)
            }),
            ("event:load", &|| {
                if bindings.consume_stop() {
                    return Ok(());
                }
                bindings.set_ready_state("complete").map_err(strip)?;
                bindings
                    .fire_lifecycle_event(rustkit_bindings::LifecycleTarget::Window, "load")
                    .map_err(strip)
            }),
        ];
        for (index, (source, step)) in steps.into_iter().enumerate() {
            if nav_cancel::cancelled(watch) {
                return;
            }
            // What the scripts (or the previous step) wrote is laid out
            // before the next step runs, so its script reads fresh geometry.
            self.refresh_layout_for_script(id, bindings);
            // From `load` on, what the page asks of the network is the live
            // loop's (`post_load_requests_live`). The images its scripts
            // added before `load` delay it, so they are fetched now, not
            // with those the load handler and the timers add.
            let after_load = post_load_live && source != "event:DOMContentLoaded";
            let leaving = self.config.follows_script_navigation && bindings.navigation_requested();
            // E54: before the window's `load`, every image that has settled
            // hears its own `load` or `error`. The images of the markup
            // arrived before the scripts ran; what the scripts added is
            // waited for here (as the app loads a page), one subresource
            // budget at most, and an image still out then goes on as live
            // work and hears its event when it arrives. A handler may name
            // another image (a placeholder's `onload` setting the real
            // `src`): that one gets one more wait of the same length, and
            // no further round, so the window's `load` is at most two
            // budgets behind the scripts whatever the handlers do.
            // Only before `load`, at most two rounds (`source` does not change in the loop: the
            // condition was a `while` on it, which clippy refuses as a loop condition that never
            // changes).
            let rounds = if source == "event:load" { 2 } else { 0 };
            for _round in 1..=rounds {
                self.note_image_writes_of(id, bindings);
                if after_load && !leaving {
                    match nav_cancel::unless_cancelled(watch, self.load_images_added_by_scripts(id)).await {
                        None => return,
                        Some(Ok(0)) => {}
                        Some(Ok(count)) => {
                            info!(count, "Loaded images added by page scripts before load");
                            if let Err(e) = self.relayout_for(id, RelayoutCause::ImageLoaded { count }) {
                                warn!(?e, "relayout after images added before load failed");
                            }
                        }
                        Some(Err(e)) => warn!(?e, "Failed to load images added by page scripts"),
                    }
                }
                let (_, events) = self.image_events_due(id, false);
                if events.is_empty() {
                    break;
                }
                info!(count = events.len(), "Images settled before load: firing load/error");
                // Not sliced like the live turn's events: the whole batch
                // runs here under the load's one script budget, which can
                // stop it (R1 probe e).
                let record = run(bindings, "event:image".to_string(), 0, &|_| {
                    Self::fire_image_events(bindings, &events);
                    Ok(())
                });
                if record.outcome != ScriptOutcome::Ran {
                    inspector_glue::log_script(log, &inspector, record);
                }
                if poisoned.get() || nav_cancel::cancelled(watch) {
                    return;
                }
                self.refresh_layout_for_script(id, bindings);
            }
            info!(%source, "Running page lifecycle step");
            load_phase(source);
            inspector.lifecycle(if index == 0 { "DOMContentLoaded" } else { "load" });
            let step_started = std::time::Instant::now();
            let record = run(bindings, source.to_string(), 0, &|_| step());
            info!(
                %source,
                elapsed_ms = step_started.elapsed().as_millis() as u64,
                callbacks = timers_ran.get(),
                "Page lifecycle step done"
            );
            // Only an escaped error (the loop limit, a panic) is worth a
            // record of its own; a clean step is not a script.
            // The step's time is recorded once: on its own record when it
            // has one, else on the first error it reported (SCRIPT-TIME-DUP).
            let mut step_ms = step_started.elapsed().as_millis() as u64;
            if record.outcome != ScriptOutcome::Ran {
                step_ms = 0;
                inspector_glue::log_script(log, &inspector, record);
            }
            if poisoned.get() {
                return;
            }
            // The step's requests are answered now. The timer horizon is
            // its own loop below, so a response here does not run timers.
            if let Some(found) = pump(None, !after_load).await {
                for record in found.records {
                    inspector_glue::log_script(log, &inspector, record);
                }
                for message in found.threw {
                    let record = ScriptRecord {
                        source: "network".into(),
                        bytes: 0,
                        elapsed_ms: step_started.elapsed().as_millis() as u64,
                        outcome: ScriptOutcome::Threw(message),
                    };
                    inspector_glue::log_script(log, &inspector, record);
                }
                if found.poisoned {
                    let record = ScriptRecord {
                        source: "network".into(),
                        bytes: 0,
                        elapsed_ms: step_started.elapsed().as_millis() as u64,
                        outcome: ScriptOutcome::EngineFailed(EngineFailure::Panic),
                    };
                    inspector_glue::log_script(log, &inspector, record);
                    return;
                }
            }
            for message in carried.drain(..) {
                log.push(ScriptRecord {
                    source: source.to_string(),
                    bytes: 0,
                    elapsed_ms: std::mem::take(&mut step_ms),
                    outcome: ScriptOutcome::Threw(message),
                });
            }
            inspector_glue::drain_reports(bindings, &inspector, log, source, step_ms);
            // External scripts prepared while the document is still loading
            // do not hold DOMContentLoaded. They do hold `window` `load`
            // and `readyState` `complete`: each runs, and its element hears
            // `load` or `error`, before those fire. The wait is the network
            // cap. A script inserted by the load handler itself is after
            // the event, so it is settled below without waiting.
            //
            // A yielding load returns here instead of waiting out the
            // chain. The document stays `interactive`. Live turns run the
            // scripts, one arrived body each, and fire `load` when the
            // chain is idle. A page with nothing queued does not yield:
            // `load` still fires before this call returns.
            if index == 0
                && yield_inserted
                && self.inserted_chain_pending(id, bindings, &loader, &referrer, &inspector)
            {
                if let Some(watch) = watch {
                    if let Some(view) = self.views.get_mut(&id) {
                        view.load_tail = Some(watch.nav_id);
                        yielded = true;
                    }
                }
                if yielded {
                    break;
                }
            }
            if index == 0
                && self
                    .settle_inserted_scripts(
                        id,
                        bindings,
                        log,
                        &loader,
                        &referrer,
                        &inspector,
                        watch,
                        tokio::time::Instant::now() + SCRIPT_NETWORK_CAP,
                        true,
                        true,
                        // Before `load`: the page's requests are answered here.
                        &mut |timers| pump(timers, true),
                    )
                    .await
            {
                return;
            }
        }
        // The timer horizon, one frame at a time. A callback that changes
        // the page is laid out before the next slice, and the yield lets
        // the load's poll loop publish that frame while later timers and
        // the parser's remaining work continue. A single callback is not
        // cut short: the slice stops between callbacks.
        if !yielded && !poisoned.get() && !nav_cancel::cancelled(watch) {
            let mut remaining = MAX_TIMER_CALLBACKS;
            // Slices of virtual time, not real time (LOAD-VIRTUAL-TIME).
            let virtual_frames = self.config.virtual_load_frames;
            // The script time of every slice, for the errors the timers reported (H19c).
            let mut timers_ms: u64 = 0;
            loop {
                if nav_cancel::cancelled(watch) {
                    return;
                }
                self.refresh_layout_for_script(id, bindings);
                let step_started = std::time::Instant::now();
                let (caught, stopped) = with_script_js(bindings, || {
                    let _job = rustkit_js::DiagJob::enter("timer");
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        #[cfg(test)]
                        timer_turn_tests_hook::before_timers();
                        if virtual_frames {
                            bindings.run_timers_for_virtual_frame(horizon_ms, remaining, LIVE_FRAME_MS)
                        } else {
                            bindings.run_timers_for_frame(horizon_ms, remaining, LIVE_FRAME_MS)
                        }
                    }))
                });
                let slice_ms = step_started.elapsed().as_millis() as u64;
                // A slice that ends in a record of its own (stopped, threw)
                // has its time there, not in the errors' (SCRIPT-TIME-DUP).
                if !(stopped || matches!(caught, Ok(Err(_)) | Err(_))) {
                    timers_ms += slice_ms;
                }
                // A slice the budget stopped is one over-budget record, as a
                // lifecycle step's is (`run` above), not the interrupt's
                // RuntimeLimitError. The timers it did not reach stay due.
                if stopped && !matches!(caught, Err(_)) {
                    let elapsed_ms = slice_ms;
                    log_script_stopped("timers", elapsed_ms, take_script_js_overrun());
                    inspector_glue::log_script(
                        log,
                        &inspector,
                        ScriptRecord {
                            source: "timers".into(),
                            bytes: 0,
                            elapsed_ms,
                            outcome: ScriptOutcome::OverBudget,
                        },
                    );
                    if let Ok(Ok((ran, _))) = caught {
                        timers_ran.set(timers_ran.get() + ran);
                    }
                    break;
                }
                let (ran, frame_yield) = match caught {
                    Ok(Ok(ran)) => ran,
                    Ok(Err(e)) => {
                        inspector_glue::log_script(
                            log,
                            &inspector,
                            ScriptRecord {
                                source: "timers".into(),
                                bytes: 0,
                                elapsed_ms: step_started.elapsed().as_millis() as u64,
                                outcome: ScriptOutcome::Threw(strip(e)),
                            },
                        );
                        break;
                    }
                    Err(_) => {
                        poisoned.set(true);
                        inspector_glue::log_script(
                            log,
                            &inspector,
                            ScriptRecord {
                                source: "timers".into(),
                                bytes: 0,
                                elapsed_ms: step_started.elapsed().as_millis() as u64,
                                outcome: ScriptOutcome::EngineFailed(EngineFailure::Panic),
                            },
                        );
                        return;
                    }
                };
                timers_ran.set(timers_ran.get() + ran);
                remaining = remaining.saturating_sub(ran);
                info!(
                    source = "timers",
                    elapsed_ms = step_started.elapsed().as_millis() as u64,
                    callbacks = timers_ran.get(),
                    "Page lifecycle step done"
                );
                if !frame_yield || remaining == 0 || stopped || script_js_exhausted() {
                    break;
                }
                tokio::task::yield_now().await;
            }
            if nav_cancel::cancelled(watch) {
                return;
            }
            // After `load`, what the timers ask of the network is the live
            // loop's, as for the steps above (`post_load_requests_live`).
            if let Some(found) = pump(Some((horizon_ms, MAX_TIMER_CALLBACKS)), !post_load_live).await {
                for record in found.records {
                    inspector_glue::log_script(log, &inspector, record);
                }
                for message in found.threw {
                    let record = ScriptRecord {
                        source: "network".into(),
                        bytes: 0,
                        elapsed_ms: 0,
                        outcome: ScriptOutcome::Threw(message),
                    };
                    inspector_glue::log_script(log, &inspector, record);
                }
                if found.poisoned {
                    let record = ScriptRecord {
                        source: "network".into(),
                        bytes: 0,
                        elapsed_ms: 0,
                        outcome: ScriptOutcome::EngineFailed(EngineFailure::Panic),
                    };
                    inspector_glue::log_script(log, &inspector, record);
                    return;
                }
            }
            inspector_glue::drain_reports(bindings, &inspector, log, "timers", timers_ms);
        }
        if yielded {
            return;
        }
        // Scripts the load handler or a timer inserted. Enqueue them, and
        // run one whose body has already arrived. Do not wait: they must
        // not delay the load event, which has already fired.
        if self
            .settle_inserted_scripts(
                id,
                bindings,
                log,
                &loader,
                &referrer,
                &inspector,
                watch,
                tokio::time::Instant::now(),
                !script_js_exhausted(),
                false,
                &mut |timers| pump(timers, !post_load_live),
            )
            .await
        {
            return;
        }
    }

    /// A load's safe point (LAT15): lend the engine to `serve`, then yield
    /// so the load's poll loop publishes what that changed.
    ///
    /// The load reaches one after its first layout, once a frame while its
    /// images arrive, and between page scripts. No script of the load is
    /// running and the view holds its document, bindings and layout, so the
    /// window's input, resizes, evals and devtools reads run as they would
    /// on a live turn, each as its own W-gate entry. A cancelled load serves
    /// nothing. A command that asked to leave the page cancels this load:
    /// the window loads the page asked for, and this one fires no `load`.
    ///
    /// The style memo spans two of the load's builds on the promise that
    /// no script runs between them; anything served breaks that promise,
    /// so the memo is put aside while serving and dropped if anything ran.
    async fn safe_point(&mut self, id: EngineViewId, watch: &NavWatch, serve: &mut Option<&mut ServeFn<'_>>) {
        let Some(serve) = serve.as_deref_mut() else {
            return;
        };
        if self.nav_superseded(id, watch.nav_id) {
            return;
        }
        let served = {
            let _hold = wgate::suspend_hold();
            let mut memo = StyleMemoAside::take();
            let _serving = ServingScope::enter();
            let served = serve(self);
            if served.ran {
                memo.0 = None;
            }
            served
        };
        if served.leave {
            debug!(?id, nav_id = watch.nav_id, "A command at a safe point left the page: the load ends");
            watch.canceller.cancel_nav(watch.nav_id);
        }
        tokio::task::yield_now().await;
    }

    pub async fn load_url(&mut self, id: EngineViewId, url: Url) -> Result<(), EngineError> {
        self.begin_view_visit(id, url.host_str());
        let _hold = wgate::hold("load");
        self.load_url_with_disposition(id, url, false, false, None, None)
            .await
            .map(|_| ())
    }

    /// Load `url` through `DOMContentLoaded`, then return while an inserted
    /// script is still arriving.
    ///
    /// [`LoadYield::Complete`] is [`Engine::load_url`]: `window` `load` has
    /// fired and `PageLoaded` was sent. A page that inserted no external
    /// script during the parse or `DOMContentLoaded` always completes here.
    /// [`LoadYield::Yielded`] means `readyState` is `interactive` and the
    /// chain is still queued. Each later [`Engine::pump_live`] runs at most
    /// one arrived script. When the chain is idle that turn fires
    /// `readystatechange` / `complete` and `window` `load`, runs the timer
    /// horizon and any script the load handler inserted, then sends
    /// `PageLoaded`. A newer navigation abandons the chain and does not
    /// fire `load`.
    pub async fn load_url_yielding(
        &mut self,
        id: EngineViewId,
        url: Url,
    ) -> Result<LoadYield, EngineError> {
        self.begin_view_visit(id, url.host_str());
        let _hold = wgate::hold("load");
        self.load_url_with_disposition(id, url, false, true, None, None)
            .await
    }

    /// [`Engine::load_url_yielding`] for a navigation id the window already
    /// allocated. A stale id (a newer one exists, or this one was cancelled)
    /// loads nothing.
    pub async fn load_url_yielding_as(
        &mut self,
        id: EngineViewId,
        url: Url,
        nav_id: u64,
    ) -> Result<LoadYield, EngineError> {
        self.begin_view_visit(id, url.host_str());
        let _hold = wgate::hold("load");
        self.load_url_with_disposition(id, url, false, true, Some(nav_id), None)
            .await
    }

    /// [`Engine::load_url_yielding`] (`nav_id` `None`) or
    /// [`Engine::load_url_yielding_as`], lending the engine to `serve` at
    /// the load's safe points (LAT15; see [`Engine::safe_point`]). The
    /// content thread passes the half of its endpoint that applies the
    /// window's commands.
    pub(crate) async fn load_url_serving(
        &mut self,
        id: EngineViewId,
        url: Url,
        nav_id: Option<u64>,
        serve: Option<&mut ServeFn<'_>>,
    ) -> Result<LoadYield, EngineError> {
        wgate::begin_visit(id.raw(), url.host_str());
        let _hold = wgate::hold("load");
        self.load_url_with_disposition(id, url, false, true, nav_id, serve)
            .await
    }

    /// Load a URL, optionally REPLACING the current history entry instead of
    /// pushing a new one.
    ///
    /// `replace = true` is how history traversal works end to end: go_back /
    /// go_forward / reload move the SessionHistory cursor (or keep it, for
    /// reload) and then arrive here as a replace-load against the entry they
    /// landed on. Replacing an entry with its own URL is a no-op that
    /// PRESERVES the entry's state objects — which is exactly why traversal
    /// must never come through the pushing path: pushing would truncate the
    /// forward stack the user is trying to walk.
    async fn load_url_with_disposition(
        &mut self,
        id: EngineViewId,
        url: Url,
        replace: bool,
        yield_inserted: bool,
        preset_nav: Option<u64>,
        serve: Option<&mut ServeFn<'_>>,
    ) -> Result<LoadYield, EngineError> {
        let result = self
            .load_url_with_disposition_inner(id, url, replace, yield_inserted, preset_nav, serve)
            .await;
        // The load's own layouts had their images looked for by the load,
        // or were cancelled with it: not the live loop's to fetch. A yielded
        // tail's later layouts happen on live turns, which plan their own.
        if let Some(view) = self.views.get_mut(&id) {
            view.images_planned_for = view.frame_generation;
        }
        result
    }

    async fn load_url_with_disposition_inner(
        &mut self,
        id: EngineViewId,
        url: Url,
        replace: bool,
        yield_inserted: bool,
        preset_nav: Option<u64>,
        serve: Option<&mut ServeFn<'_>>,
    ) -> Result<LoadYield, EngineError> {
        debug_assert!(!serving(), "a load started at another load's safe point");
        let _turn = rustkit_js::DiagTurn::enter("load");
        if let Some(nav_id) = preset_nav {
            let newest = self.nav_seq.load(Ordering::Acquire);
            let current = self.views.get(&id).map(|view| view.nav_id).unwrap_or(0);
            let cancelled = self
                .views
                .get(&id)
                .is_some_and(|view| view.control.nav_cancelled(nav_id));
            if nav_id == 0 || newest > nav_id || nav_id < current || cancelled {
                debug!(?id, nav_id, "Navigation rejected before it started");
                return Ok(LoadYield::Complete);
            }
        }
        let view = self
            .views
            .get_mut(&id)
            .ok_or(EngineError::ViewNotFound(id))?;

        info!(?id, url = %url_for_log(&url), replace, "Loading URL");
        debug!(?id, %url, "Loading URL (whole)");

        // A load still in progress is left for this one.
        if view.navigation.is_loading() {
            view.inspector.emit_with(|inspector| InspectorEvent::LoadEndedEarly {
                url: view.url.as_ref().map(|u| inspector.url(u)),
                reason: EndReason::NavigatedAway,
                detail: "another navigation started".into(),
            });
        }
        view.inspector.navigation_started(Some(&url));

        // Start navigation
        let request = if replace {
            NavigationRequest::new(url.clone()).with_replace()
        } else {
            NavigationRequest::new(url.clone())
        };
        view.navigation
            .start_navigation(request)
            .map_err(|e| EngineError::NavigationError(e.to_string()))?;

        // This load's navigation, taken BEFORE the first await. A newer
        // load, Stop, or a cancel from another thread makes it stale, and
        // a stale load must not touch view state (M3b). A preset id the
        // window has already replaced loads nothing.
        let watch = match preset_nav {
            Some(nav_id) => self.begin_nav_as(id, nav_id)?,
            None => self.begin_nav(id)?,
        };
        if preset_nav.is_some() && self.nav_superseded(id, watch.nav_id) {
            debug!(?id, nav_id = watch.nav_id, "Navigation rejected: stale");
            return Ok(LoadYield::Complete);
        }
        rustkit_js::set_diag_nav(watch.nav_id);
        console_log::doc(
            "navigation-start",
            &format!("url={}", console_log::brief_url(url.as_str())),
        );
        let mut in_progress =
            LoadInProgress::begin(watch.canceller.control().clone(), watch.nav_id);
        // Boxed: the load's state is large, and the debug build's stack
        // is not.
        let result = Box::pin(self.load_url_for_nav(id, url, &watch, yield_inserted, serve)).await;
        if !self.nav_superseded(id, watch.nav_id)
            && self
                .views
                .get(&id)
                .is_some_and(|view| view.load_tail == Some(watch.nav_id))
        {
            // The tail fires `load` and sends `PageLoaded` from a later live
            // turn. Until then a Stop still sees this load in progress.
            in_progress.handed_off = true;
            return Ok(LoadYield::Yielded);
        }
        if self
            .views
            .get(&id)
            .is_some_and(|view| view.load_tail == Some(watch.nav_id))
        {
            self.abandon_load_tail(id, watch.nav_id);
        }
        if self.nav_superseded(id, watch.nav_id) {
            self.load_cancelled(id, watch.nav_id);
        }
        result.map(|_| LoadYield::Complete)
    }

    /// The rest of [`Engine::load_url_with_disposition`], for navigation
    /// `watch.nav_id`.
    async fn load_url_for_nav(
        &mut self,
        id: EngineViewId,
        url: Url,
        watch: &NavWatch,
        yield_inserted: bool,
        mut serve: Option<&mut ServeFn<'_>>,
    ) -> Result<(), EngineError> {
        let generation = watch.nav_id;

        // Emit event
        let _ = self.event_tx.send(EngineEvent::NavigationStarted {
            view_id: id,
            url: url.clone(),
        });

        // Fetch the URL
        // A form POST armed for this URL (POST-NAVIGATION) goes out as a POST. Whatever was armed
        // is taken either way: the next load is the POST or it is not, never a later one.
        let armed = self
            .views
            .get(&id)
            .and_then(|view| view.armed_post.borrow_mut().take())
            .filter(|armed| armed.url == url && armed.armed_at.elapsed() < ARMED_POST_TTL);
        // The next navigation of the view and no other: this one began after the arming, so the
        // count is one more. Anything that began in between (a cancelled load, a tab or about
        // page) left it behind, and Back to the URL later is a GET, not a second purchase.
        let armed = armed.filter(|armed| {
            self.views.get(&id).is_some_and(|view| view.navs_begun == armed.after_nav + 1)
        });
        let method = if armed.is_some() { "POST" } else { "GET" };
        // Who started this navigation, if the page did (NAV-INITIATOR-METADATA), taken like the armed POST:
        // for this URL, the view's next navigation, within the TTL.
        let initiator = self
            .views
            .get(&id)
            .and_then(|view| {
                let taken = view.nav_initiator.borrow_mut().take();
                taken.filter(|i| {
                    i.url == url && i.armed_at.elapsed() < ARMED_POST_TTL && view.navs_begun == i.after_nav + 1
                })
            });
        let request = match armed {
            Some(armed) => {
                let mut request = Request::post(url.clone(), bytes::Bytes::from(armed.body));
                if let Ok(value) = http::HeaderValue::from_str(&armed.content_type) {
                    request = request.header(http::header::CONTENT_TYPE, value);
                }
                // The page's referrer policy holds for a POST as for a GET, and decides its Origin
                // (POST-FORM-REFERRER).
                let origin = post_origin(armed.policy, &armed.from, &url);
                if let Ok(value) = http::HeaderValue::from_str(&origin) {
                    request = request.header(http::header::ORIGIN, value);
                }
                // A form the user submitted is user-activated (Chrome 148); one held without an initiator
                // (a form aimed at a new tab, armed by the embedder) stays as before.
                request.user_activation = initiator.as_ref().is_none_or(|i| i.user);
                request.referrer(armed.from).referrer_policy(armed.policy)
            }
            None => match &initiator {
                Some(i) => {
                    let mut request = Request::get(url.clone()).referrer(i.from.clone()).referrer_policy(i.policy);
                    request.user_activation = i.user;
                    request
                }
                None => Request::get(url.clone()),
            },
        }
        .destination(RequestDestination::Document);
        let view = self.views.get(&id).ok_or(EngineError::ViewNotFound(id))?;
        let guard = view
            .inspector
            .begin_request(&url, method, ResourceType::Document, Some("navigation"))
            .map(|g| g.dropped_as(FailureStage::Cancelled, "navigation superseded"));
        let doc_fetch = wgate::bucket(wgate::HoldBucket::DocFetch);
        let Some(fetched) = watch.unless_cancelled(self.loader.fetch(request)).await else {
            debug!(?id, %url, "Navigation cancelled during the document fetch");
            return Ok(());
        };
        let response = match fetched {
            Ok(response) => response,
            Err(e) => {
                inspector::fail_net(guard, &e);
                if let Some(view) = self.views.get(&id) {
                    view.inspector.emit_with(|inspector| InspectorEvent::LoadEndedEarly {
                        url: Some(inspector.url(&url)),
                        reason: EndReason::Failed,
                        detail: inspector::net_error_kind(&e).into(),
                    });
                }
                return Err(e.into());
            }
        };

        if let (Some(view), Some(_)) = (self.views.get(&id), &guard) {
            let chain: Vec<(Url, u16)> = response
                .redirect_chain
                .iter()
                .map(|(from, status)| (from.clone(), status.as_u16()))
                .collect();
            view.inspector.redirects(&chain, &response.url);
        }
        let received = guard.map(|g| g.received(&response));

        // First await boundary crossed — are we still the current navigation?
        if self.nav_superseded(id, generation) {
            debug!(?id, %url, "Navigation abandoned: superseded or stopped");
            return Ok(());
        }

        // After redirects the document is the last hop's: its location,
        // base URL, history entry and address bar (HTML "navigate"; Fetch
        // keeps the request's fragment when the last hop has none). Until
        // S1 the requested URL was committed, so every relative URL on
        // www.gmail.com's sign-in page was asked of www.gmail.com.
        let url = {
            let last = url_after_redirects(&url, &response.url, !response.redirect_chain.is_empty());
            if last != url {
                debug!(?id, from = %url, to = %last, "Navigation redirected");
                if let Some(view) = self.views.get_mut(&id) {
                    view.navigation.redirected_to(last.clone());
                }
            }
            last
        };

        let status = response.status;
        let header_referrer_policy = response
            .headers
            .get("referrer-policy")
            .and_then(|v| v.to_str().ok())
            .and_then(ReferrerPolicy::parse_header);

        // A 204 or 205 aborts the navigation (HTML, "process a navigate
        // response"): the document on screen stays and keeps running. It
        // is not a failure; the load just ends with nothing committed.
        if matches!(status.as_u16(), 204 | 205) {
            info!(?id, url = %url_for_log(&url), %status, "Navigation answered with no content; the page stays");
            if let Some(received) = received {
                received.read(0);
            }
            if let Some(view) = self.views.get_mut(&id) {
                let _ = view.navigation.fail_navigation(format!("HTTP {status}"));
            }
            return Ok(());
        }

        // A server's error page is a page: the body of a 403 or a 404 is
        // shown like any other document. Only an error response with
        // nothing in it fails the navigation.
        let mut response = Some(response);
        let mut received = received;
        let mut error_page = None;
        if !status.is_success() {
            let body = match response.take() {
                // Decoded like any document (NAV-UTF8-REFUSED): a strict UTF-8 read
                // turned a windows-1252 403 page into '' and failed the load.
                Some(response) => match watch.unless_cancelled(response.html_text()).await {
                    Some(text) => text.map(|(text, _)| text).unwrap_or_default(),
                    None => return Ok(()),
                },
                None => String::new(),
            };
            if let Some(received) = received.take() {
                received.read(body.len());
            }
            if self.nav_superseded(id, generation) {
                debug!(?id, %url, "Navigation abandoned after the body of an error response");
                return Ok(());
            }
            if body.trim().is_empty() {
                let error = format!("HTTP {status}");
                let view = self
                    .views
                    .get_mut(&id)
                    .ok_or(EngineError::ViewNotFound(id))?;
                view.inspector.emit_with(|inspector| InspectorEvent::LoadEndedEarly {
                    url: Some(inspector.url(&url)),
                    reason: EndReason::Failed,
                    detail: error.clone(),
                });
                view.navigation
                    .fail_navigation(error.clone())
                    .map_err(|e| EngineError::NavigationError(e.to_string()))?;

                let _ = self.event_tx.send(EngineEvent::NavigationFailed {
                    view_id: id,
                    url,
                    error,
                });

                return Err(EngineError::NavigationError("HTTP error".into()));
            }
            warn!(?id, url = %url_for_log(&url), %status, bytes = body.len(), "Showing the body of an error response as the page");
            error_page = Some(body);
        }

        // Commit navigation
        let view = self
            .views
            .get_mut(&id)
            .ok_or(EngineError::ViewNotFound(id))?;
        view.navigation
            .commit_navigation()
            .map_err(|e| EngineError::NavigationError(e.to_string()))?;
        // A committed navigation replaces the document; start at the top.
        view.scroll_offset = (0.0, 0.0);
        view.lay.forget_script_restyle();

        let _ = self.event_tx.send(EngineEvent::NavigationCommitted {
            view_id: id,
            url: url.clone(),
        });

        // Parse HTML
        let html = match (error_page, response) {
            (Some(body), _) => body,
            // Decoded by the HTML encoding sniffing algorithm, not as strict UTF-8:
            // a windows-1251 or GBK page failed the load (NAV-UTF8-REFUSED).
            (None, Some(response)) => match watch.unless_cancelled(response.html_text()).await {
                None => {
                    debug!(?id, %url, "Navigation cancelled while its body was read");
                    return Ok(());
                }
                Some(Ok((text, encoding))) => {
                    if encoding != "UTF-8" {
                        debug!(?id, encoding, "Document decoded from a legacy encoding");
                    }
                    if let Some(received) = received.take() {
                        received.read(text.len());
                    }
                    text
                }
                Some(Err(e)) => {
                    if let Some(received) = received.take() {
                        received.fail(FailureStage::Decode, "body could not be read");
                    }
                    return Err(e.into());
                }
            },
            (None, None) => String::new(),
        };

        drop(doc_fetch);
        // Body fully read — still current?
        if self.nav_superseded(id, generation) {
            debug!(?id, %url, "Navigation abandoned after body read");
            return Ok(());
        }
        let parsing = wgate::bucket(wgate::HoldBucket::Parse);
        let document =
            Document::parse_html_scripted(&html, self.config.javascript_enabled)
                .map_err(|e| EngineError::RenderError(e.to_string()))?;
        drop(parsing);
        let document = Rc::new(document);
        load_phase("parse");
        // A cancel that arrived during the parse: the parsed document never
        // replaces the one the view shows.
        if self.nav_superseded(id, generation) {
            debug!(?id, %url, "Navigation abandoned after the parse");
            return Ok(());
        }

        // Get title
        let title = document.title();

        // Store in view
        let view = self
            .views
            .get_mut(&id)
            .ok_or(EngineError::ViewNotFound(id))?;
        view.summarize_relayouts_for_navigation();
        view.url = Some(url.clone());
        view.document = Some(document.clone());
        console_log::doc(
            "document-replace",
            &format!("url={}", console_log::brief_url(url.as_str())),
        );
        view.title = title.clone();
        view.header_referrer_policy = header_referrer_policy;
        view.http_status = Some(status.as_u16());
        view.reset_for_new_document();
        // The commit: the interrupt word is this document's from here, and
        // a cancel now stops its script (M3b). Until this, a cancel ends
        // the load at its next await and leaves the shown page's script.
        view.control.commit_nav(generation);
        console_log::doc(
            "navigation-commit",
            &format!(
                "url={} status={}",
                console_log::brief_url(url.as_str()),
                status.as_u16()
            ),
        );
        // Not laid out yet. Set to whether the first layout waits for the
        // sheets below; a cancel that comes first lays it out
        // (`load_cancelled`), or the frame keeps the previous page's.
        view.initial_layout_deferred = true;
        view.inspector.emit_with(|inspector| InspectorEvent::NavigationCommit {
            url: Some(inspector.url(&url)),
            status: Some(status.as_u16()),
        });
        let inspector = view.inspector.clone();

        // Initialize JavaScript if enabled
        let mut script_policy: Option<Arc<FetchPolicy>> = None;
        if self.config.javascript_enabled {
            let mut js_runtime = JsRuntime::with_config(rustkit_js::JsRuntimeConfig {
                max_job_iterations: microtask_job_cap(&self.config),
                timeout: Some(std::time::Duration::from_millis(self.config.script_budget_ms)),
                ..Default::default()
            })
            .map_err(|e| EngineError::JsError(e.to_string()))?;
            self.apply_host_reentry_limit(&mut js_runtime);
            // Census2x's counter hook, only with HIWAVE_BENCH_HOOKS=1 and the work counters on.
            let bench_hook = work_counters::bench_hook_wanted();
            if bench_hook {
                work_counters::register_bench_hook(&mut js_runtime).map_err(|e| EngineError::JsError(e.to_string()))?;
            }

            let bindings =
                DomBindings::new(js_runtime).map_err(|e| EngineError::JsError(e.to_string()))?;
            if bench_hook {
                bindings.evaluate(work_counters::BENCH_HOOK_JS).map_err(|e| EngineError::JsError(e.to_string()))?;
            }
            // navigator reports the identity this engine's requests send
            // (docs/NETWORK_IDENTITY.md); the profile is already installed.
            if self.config.user_agent != identity::user_agent() {
                bindings
                    .set_user_agent(&self.config.user_agent)
                    .map_err(|e| EngineError::JsError(e.to_string()))?;
            }
            // A capture (animations disabled for determinism) reads a page clock with no real time in it.
            bindings.set_deterministic_clock(self.config.deterministic_page_clock);
            bindings.set_grid_frame_stamps(self.config.grid_frame_stamps);
            bindings.set_armed_max_job_iterations(armed_microtask_job_cap(&self.config));
            // Script's `matches(':focus')` reads the view's focus as the
            // cascade does (CH2.E22).
            let lay = self.views.get(&id).map(|view| view.lay.clone());
            bindings.set_selector_matcher(Rc::new(move |node, selector, checked| {
                // Only a selector that names a focus pseudo-class reads it:
                // a `querySelectorAll` of anything else clones nothing.
                let _focus = lay
                    .as_ref()
                    .filter(|_| selector.contains(":focus"))
                    .map(|lay| WalkFocusScope::enter(lay.focus_chain.borrow().clone(), lay.focus_visible.get()));
                SelectorMatcher.node_matches(node, selector, checked)
            }));
            bindings.set_canvas_text_measurer(Some(canvas_paint::text_measurer()));
            bindings.set_media_can_play(Some(Box::new(media::can_play_type)));
            bindings.set_media_playback(self.media_backend.is_some());
            bindings.set_dialog_handler(Some(self.dialog_forwarder(id)));
            bindings.set_canvas_image_loader(Some(canvas_paint::image_loader(self.lctx.image_manager.clone(), self.lctx.canvas_svgs.clone())));
            if self.config.nested_contexts {
                if let Err(e) = bindings.enable_frames() {
                    warn!(error = %e, "nested browsing contexts: the frame bindings did not install");
                }
            }
            if self.config.webassembly {
                if let Err(e) = bindings.enable_webassembly() {
                    warn!(error = %e, "WebAssembly did not install");
                }
            }
            if let Some(view) = self.views.get_mut(&id) {
                view.canvases = Some(bindings.canvas_source());
            }

            bindings
                .set_document(document.clone())
                .map_err(|e| EngineError::JsError(e.to_string()))?;

            bindings
                .set_location(&url)
                .map_err(|e| EngineError::JsError(e.to_string()))?;
            // The document is `loading` until its scripts have run and
            // DOMContentLoaded fires. Script reads it before then only at a
            // safe point (LAT15): a click's listener, the app's evals.
            let _ = bindings.set_ready_state("loading");
            // `document.cookie` is the jar the document's own requests use.
            if let Some(jar) = self.loader.cookie_jar() {
                let (read, read_url, write_url) = (jar.clone(), url.clone(), url.clone());
                bindings
                    .set_cookie_access(
                        Box::new(move || read.header_for(&read_url, true).unwrap_or_default()),
                        Box::new(move |value| jar.set(&write_url, value, rustkit_http::CookieSource::Script)),
                    )
                    .map_err(|e| EngineError::JsError(e.to_string()))?;
            }
            // WEB-STORAGE-ORIGIN: `localStorage` is the origin's, process-wide,
            // and `sessionStorage` this tab's for the origin. A document with
            // an opaque origin keeps its own Maps.
            if let Some(tab) = self.views.get(&id).map(|v| v.storage_key()) {
                let origin = url.origin();
                if origin.is_tuple() {
                    let origin = origin.ascii_serialization();
                    web_storage::show(tab, &origin);
                    let page_url = url.to_string();
                    bindings
                        .set_web_storage(Box::new(move |area, op, key, value| {
                            storage_call(tab, &origin, &page_url, area, op, key, value)
                        }))
                        .map_err(|e| EngineError::JsError(e.to_string()))?;
                }
            }
            inspector_glue::attach(&bindings, &inspector, id.raw());
            self.attach_editing(id, &bindings);

            // `window.innerWidth/innerHeight` are this view's size, not the
            // bindings' 800x600 placeholder: pages pick layouts from them.
            if let Some((width, height)) = self.view_viewport(id) {
                bindings
                    .set_dimensions(width as f64, height as f64)
                    .map_err(|e| EngineError::JsError(e.to_string()))?;
                if let Some(view) = self.views.get_mut(&id) {
                    view.announced_viewport = Some((width as u32, height as u32));
                }
            }

            // One FetchPolicy per URL-loaded document, owning its request
            // counters and preflight cache; every script-initiated fetch
            // (module graph, XHR, fetch) goes through it. A page with no URL
            // (load_html) has none.
            let page_policy = FetchPolicy::for_page(url.clone(), None);
            // FETCH-REFERRER-POLICY: the page's scripts follow its referrer policy (the header,
            // then a <meta name=referrer> the parse has seen). A meta that script inserts later
            // comes with each request (`NetRequest::document_referrer_policy`).
            page_policy.set_referrer_policy(self.subresource_referrer(id).policy);
            script_policy = Some(Arc::new(page_policy));
            bindings.set_module_base(url.as_str());
            // The script-network bridge exists only with a policy to
            // answer it, and only if enabled.
            if self.config.script_network_enabled {
                bindings
                    .enable_net_bridge()
                    .map_err(|e| EngineError::JsError(e.to_string()))?;
                // SYNC-XHR: synchronous requests (this page's and its frames', which share its
                // runtime) go through the same policy, loader and Inspector, answered while the
                // page's script waits.
                if let Some(policy) = script_policy.clone() {
                    let loader = self.loader.clone();
                    let inspector = inspector.clone();
                    bindings.set_sync_net_handler(Some(std::rc::Rc::new(move |request| {
                        script_net::execute_sync(policy.clone(), loader.clone(), request, inspector.clone())
                    })));
                }
            }

            let view = self
                .views
                .get_mut(&id)
                .ok_or(EngineError::ViewNotFound(id))?;
            // The word was handed to this document at the commit above.
            bindings.set_view_control(Some(view.control.clone()));
            view.bindings = Some(bindings);
            // A fresh runtime: the document it runs is not the one a panic retired.
            view.doc.script_retired = false;
            view.script_policy = script_policy.clone();
        }

        // LAST GATE before we mutate anything visible: a stop that landed
        // while the body was parsed must not fall through into layout.
        if self.nav_superseded(id, generation) {
            debug!(?id, %url, "Navigation abandoned before layout");
            return Ok(());
        }

        // Initial layout and render (inline data:-sourced faces first; the
        // remote ones arrive with the other subresources below)
        self.load_local_web_fonts(id);
        // ...unless the document links stylesheets. Those block rendering
        // (as in Chrome), so a layout now would cascade the whole page
        // without its sheets only for the sheets relayout to redo it:
        // the first of three full cascades per load on wikipedia.
        let defer = self
            .views
            .get(&id)
            .and_then(|v| {
                let doc = v.document.as_ref()?;
                Some(!self.discover_external_stylesheets(doc, v.url.as_ref()).is_empty())
            })
            .unwrap_or(false);
        if let Some(view) = self.views.get_mut(&id) {
            view.initial_layout_deferred = defer;
        }
        // Undeferred, this layout has every sheet the load will lay out
        // with, so `load_subresources`' relayouts join this memo span and the
        // images relayout replays it: cnn, which links no sheets, cascaded
        // twice in full. Not while a previous document's sheets are still
        // assigned (they are cleared below), and gone before any script runs.
        let style_memo = match !defer
            && self
                .views
                .get(&id)
                .is_some_and(|v| v.external_stylesheets.is_empty())
        {
            true => StyleMemoScope::arm(),
            false => None,
        };
        if !defer {
            self.relayout_for(id, RelayoutCause::InitialLoad)?;
            // The first frame is on the event channel. Yield before any
            // script runs, so the load's poll loop can publish it before
            // a beacon the script sends. A fast answer must not be the
            // first thing the window can show.
            tokio::task::yield_now().await;
            // Safe point (a): what the window sent meanwhile runs on the
            // page now shown, before any of its scripts.
            self.safe_point(id, watch, &mut serve).await;
        }

        // Load external resources (stylesheets, images, fonts), and fetch
        // the page's scripts at the same time. Scripts still run after the
        // subresources. They do not wait for each other's fetches: each runs
        // once it and the scripts before it are in (LAT17), so the feed is
        // driven here and handed over part-filled.
        let mut scripts = if self.config.javascript_enabled {
            self.fetch_page_scripts(id, &url, script_policy.clone())
        } else {
            None
        };
        let subresources = self.load_subresources_serving(id, Some(watch), serve.as_deref_mut());
        // A cancel drops every fetch still out, the page's scripts too.
        let feed = &mut scripts;
        let Some(subresources) = watch
            .unless_cancelled(Box::pin(async move {
                match feed.as_mut() {
                    Some(feed) => feed.alongside(subresources).await,
                    None => subresources.await,
                }
            }))
            .await
        else {
            debug!(?id, %url, "Navigation cancelled during its subresources");
            return Ok(());
        };
        drop(style_memo);
        // This will trigger additional relayouts as resources arrive
        if let Err(e) = subresources {
            warn!(?e, "Failed to load some subresources");
            // Continue even if some resources fail to load
        }
        // Still deferred means load_subresources failed before laying out.
        if !self.nav_superseded(id, generation)
            && self
                .views
                .get(&id)
                .is_some_and(|v| v.initial_layout_deferred)
        {
            if let Some(view) = self.views.get_mut(&id) {
                view.initial_layout_deferred = false;
            }
            self.relayout_for(id, RelayoutCause::InitialLoad)?;
            tokio::task::yield_now().await;
            self.safe_point(id, watch, &mut serve).await;
        }

        // Subresource loading awaited the network too: a stop during a
        // stylesheet or image fetch must not finish the navigation, push the
        // history entry, or announce PageLoaded for a page the user cancelled.
        if self.nav_superseded(id, generation) {
            debug!(?id, %url, "Navigation abandoned after subresources");
            return Ok(());
        }

        // Page scripts, then DOMContentLoaded / load and the timers they
        // schedule. Script failures are the page's, not the navigation's:
        // they go to the view's script log.
        //
        // The script budget is JavaScript time only. How long the fetches
        // took, including a fetch that outlasted the subresources, does
        // not spend it.
        if let Some(feed) = scripts {
            let budget = std::time::Duration::from_millis(self.config.script_budget_ms);
            self.run_page_scripts(
                id,
                feed,
                budget,
                script_policy,
                Some(watch),
                yield_inserted,
                serve.as_deref_mut(),
            )
            .await;
            if self.nav_superseded(id, generation) {
                debug!(?id, %url, "Navigation abandoned after page scripts");
                return Ok(());
            }
            if self
                .views
                .get(&id)
                .is_some_and(|view| view.load_tail.is_some())
            {
                // `DOMContentLoaded` has fired. `window` `load`, the timer
                // horizon and `PageLoaded` wait for the inserted-script chain.
                return Ok(());
            }
            // The load's scripts are over. If it lost one (a script skipped
            // or failed here that Chromium runs), a custom element present
            // now and still undefined may never get its definition: the
            // cascade treats its name as `:defined` from now on, so a rule
            // that hides it until its upgrade does not hide it for good.
            // Script still sees the registry. A load that lost no script
            // keeps Chromium's behaviour.
            if let Some(view) = self.views.get(&id) {
                let settled = load_lost_a_script(&view.script_log)
                    && view
                        .document
                        .as_ref()
                        .is_some_and(|d| d.settle_custom_element_definitions());
                if let (true, Some(bindings)) = (settled, view.live_bindings()) {
                    bindings.mark_dirty(DomDirty::Style);
                }
            }
            self.flush_script_dom_writes(id, None)?;

            // Images were discovered before the scripts ran. One more pass
            // fetches what the scripts added, and lays out again only if
            // one of those arrived. Not for a page that has asked to leave
            // and will be left: the wait is on the window's thread, for a
            // frame nobody sees (3 s of a 4.9 s stay, i0a_nav, 2026-10-12).
            let leaving = self.config.follows_script_navigation
                && self
                    .views
                    .get(&id)
                    .and_then(|view| view.live_bindings())
                    .is_some_and(|bindings| bindings.navigation_requested());
            if leaving {
                info!(?id, "Page asked to navigate: not waiting for images its scripts added");
            }
            // With `post_load_requests_live` the images added before `load`
            // have arrived; what is new now came after it, and the live loop
            // fetches it while no turn waits.
            let post_load_live = self.config.post_load_requests_live;
            if post_load_live && !leaving {
                match self.plan_image_loads(id, true) {
                    Ok(Some(plan)) if !plan.is_empty() => {
                        if let Some(view) = self.views.get_mut(&id) {
                            view.live_images.extend(Self::start_planned_images(plan));
                        }
                    }
                    Ok(_) => {}
                    Err(e) => warn!(?e, "Failed to look for images added after load"),
                }
            }
            let added = match leaving || post_load_live {
                true => Ok(0),
                false => {
                    let _images = wgate::bucket(wgate::HoldBucket::Images);
                    match watch.unless_cancelled(self.load_images_added_by_scripts(id)).await {
                        Some(added) => added,
                        None => return Ok(()),
                    }
                }
            };
            match added {
                Ok(0) => {}
                Ok(count) => {
                    info!(count, "Loaded images added by page scripts");
                    if !self.nav_superseded(id, generation) {
                        self.relayout_for(id, RelayoutCause::ImageLoaded { count })?;
                    }
                }
                Err(e) => warn!(?e, "Failed to load images added by page scripts"),
            }
            // Those images hear `load` or `error` now (E54); with
            // `post_load_requests_live` the live loop tells them.
            if !post_load_live && !leaving && !self.nav_superseded(id, generation) {
                self.settle_image_events(id);
            }
            if self.nav_superseded(id, generation) {
                debug!(?id, %url, "Navigation abandoned after script-added images");
                return Ok(());
            }
        }

        // The load is over. A cancel that came before this is reported by
        // it; one that comes after finds no load and changes nothing.
        if !watch.canceller.control().end_load(generation) {
            debug!(?id, %url, "Navigation cancelled as it finished");
            return Ok(());
        }
        self.scroll_to_loaded_fragment(id);

        // A resize observation held for a frame gets that frame now: no turn may follow.
        if let Err(e) = self.run_held_observation_frame(id) {
            debug!(?id, ?e, "Held resize observation frame failed");
        }
        // Finish navigation
        let view = self
            .views
            .get_mut(&id)
            .ok_or(EngineError::ViewNotFound(id))?;
        view.navigation
            .finish_navigation()
            .map_err(|e| EngineError::NavigationError(e.to_string()))?;

        // Emit events
        if let Some(ref title) = title {
            let _ = self.event_tx.send(EngineEvent::TitleChanged {
                view_id: id,
                title: title.clone(),
            });
        }

        view.inspector.emit_with(|inspector| InspectorEvent::LoadFinished {
            url: Some(inspector.url(&url)),
            scripts_over_budget: view
                .script_log
                .iter()
                .filter(|r| r.outcome == ScriptOutcome::OverBudget)
                .count() as u32,
        });

        let _ = self.event_tx.send(EngineEvent::PageLoaded {
            view_id: id,
            url,
            title: view.title.clone(),
        });

        Ok(())
    }

    /// Load HTML content directly into a view.
    ///
    /// This is used for loading inline HTML content like the Chrome UI,
    /// without making an HTTP request. With JavaScript on, the document's
    /// inline classic scripts run in order, then `DOMContentLoaded` and
    /// `load` fire, before `PageLoaded`.
    pub fn load_html(&mut self, id: EngineViewId, html: &str) -> Result<(), EngineError> {
        self.load_html_as(id, html, None)
    }

    /// [`Engine::load_html`] for a navigation id the window already
    /// allocated. A stale id (a newer one exists, or this one was cancelled)
    /// does not replace the document. `None` allocates, as [`Self::load_html`].
    pub fn load_html_as(
        &mut self,
        id: EngineViewId,
        html: &str,
        preset_nav: Option<u64>,
    ) -> Result<(), EngineError> {
        self.load_html_doc(id, html, preset_nav, false)
    }

    /// [`Engine::load_html_as`] for one of the app's own pages shown in a
    /// web content view (the report page). That document, and no later
    /// one, gets the internal page's `window.ipc`
    /// ([`DomBindings::new_internal_page`]); what it posts is read with
    /// [`Self::drain_view_internal_reads`] and answered with
    /// [`Self::answer_view_internal_read`]. A URL load never gets it.
    pub fn load_internal_page_as(
        &mut self,
        id: EngineViewId,
        html: &str,
        preset_nav: Option<u64>,
    ) -> Result<(), EngineError> {
        self.load_html_doc(id, html, preset_nav, true)
    }

    fn load_html_doc(
        &mut self,
        id: EngineViewId,
        html: &str,
        preset_nav: Option<u64>,
        internal_page: bool,
    ) -> Result<(), EngineError> {
        self.begin_view_visit(id, None);
        let _hold = wgate::hold("load_html");
        // A navigation of its own (M3b). Nothing in it awaits, so the only
        // cancel that can reach it is the interrupt word stopping a script.
        let _turn = rustkit_js::DiagTurn::enter("load");
        if let Some(nav_id) = preset_nav {
            let newest = self.nav_seq.load(Ordering::Acquire);
            let current = self.views.get(&id).map(|view| view.nav_id).unwrap_or(0);
            let cancelled = self
                .views
                .get(&id)
                .is_some_and(|view| view.control.nav_cancelled(nav_id));
            if nav_id == 0 || newest > nav_id || nav_id < current || cancelled {
                debug!(?id, nav_id, "HTML load rejected before it started");
                return Ok(());
            }
        }
        let watch = match preset_nav {
            Some(nav_id) => self.begin_nav_as(id, nav_id)?,
            None => self.begin_nav(id)?,
        };
        if preset_nav.is_some() && self.nav_superseded(id, watch.nav_id) {
            debug!(?id, nav_id = watch.nav_id, "HTML load rejected: stale");
            return Ok(());
        }
        rustkit_js::set_diag_nav(watch.nav_id);
        console_log::doc("navigation-start", "url=about:blank");
        let _in_progress = LoadInProgress::begin(watch.canceller.control().clone(), watch.nav_id);
        let view = self
            .views
            .get_mut(&id)
            .ok_or(EngineError::ViewNotFound(id))?;

        info!(?id, len = html.len(), "Loading HTML content");

        // Use a synthetic about:blank URL for inline content
        // SAFETY: "about:blank" is a constant URL that will always parse successfully
        let url = Url::parse("about:blank").unwrap();
        view.inspector.navigation_started(None);

        // Start navigation
        let request = NavigationRequest::new(url.clone());
        view.navigation
            .start_navigation(request)
            .map_err(|e| EngineError::NavigationError(e.to_string()))?;

        // Emit event
        let _ = self.event_tx.send(EngineEvent::NavigationStarted {
            view_id: id,
            url: url.clone(),
        });

        // Commit navigation
        view.navigation
            .commit_navigation()
            .map_err(|e| EngineError::NavigationError(e.to_string()))?;
        // A committed navigation replaces the document; start at the top.
        view.scroll_offset = (0.0, 0.0);
        view.lay.forget_script_restyle();

        let _ = self.event_tx.send(EngineEvent::NavigationCommitted {
            view_id: id,
            url: url.clone(),
        });

        // Parse HTML
        let document = Document::parse_html_scripted(html, self.config.javascript_enabled)
            .map_err(|e| EngineError::RenderError(e.to_string()))?;
        let document = Rc::new(document);

        // Get title
        let title = document.title();

        // Store in view
        let view = self
            .views
            .get_mut(&id)
            .ok_or(EngineError::ViewNotFound(id))?;
        view.summarize_relayouts_for_navigation();
        view.url = Some(url.clone());
        view.document = Some(document.clone());
        console_log::doc("document-replace", "url=about:blank");
        view.title = title.clone();
        view.header_referrer_policy = None;
        view.http_status = None;
        view.reset_for_new_document();
        // The commit: the interrupt word is this document's from here (M3b).
        view.control.commit_nav(watch.nav_id);
        console_log::doc("navigation-commit", "url=about:blank status=-");
        view.inspector.emit(InspectorEvent::NavigationCommit { url: None, status: None });
        let inspector = view.inspector.clone();

        // Initialize JavaScript if enabled
        if self.config.javascript_enabled {
            let mut js_runtime = JsRuntime::with_config(rustkit_js::JsRuntimeConfig {
                max_job_iterations: microtask_job_cap(&self.config),
                timeout: Some(std::time::Duration::from_millis(self.config.script_budget_ms)),
                ..Default::default()
            })
            .map_err(|e| EngineError::JsError(e.to_string()))?;
            self.apply_host_reentry_limit(&mut js_runtime);

            // CH3.A7: the app bridge only for a document the app itself
            // loads into a view it owns (the chrome, a panel). A URL load
            // (`load_url_for_nav`) never gets it.
            let app_owned = self.views.get(&id).is_some_and(|view| view.app_owned);
            let bindings = if app_owned {
                DomBindings::new_app_owned(js_runtime)
            } else if internal_page {
                DomBindings::new_internal_page(js_runtime)
            } else {
                DomBindings::new(js_runtime)
            }
            .map_err(|e| EngineError::JsError(e.to_string()))?;
            // navigator reports the identity this engine's requests send
            // (docs/NETWORK_IDENTITY.md); the profile is already installed.
            if self.config.user_agent != identity::user_agent() {
                bindings
                    .set_user_agent(&self.config.user_agent)
                    .map_err(|e| EngineError::JsError(e.to_string()))?;
            }
            bindings.set_deterministic_clock(self.config.deterministic_page_clock);
            bindings.set_grid_frame_stamps(self.config.grid_frame_stamps);
            bindings.set_armed_max_job_iterations(armed_microtask_job_cap(&self.config));
            // Script's `matches(':focus')` reads the view's focus as the
            // cascade does (CH2.E22).
            let lay = self.views.get(&id).map(|view| view.lay.clone());
            bindings.set_selector_matcher(Rc::new(move |node, selector, checked| {
                // Only a selector that names a focus pseudo-class reads it:
                // a `querySelectorAll` of anything else clones nothing.
                let _focus = lay
                    .as_ref()
                    .filter(|_| selector.contains(":focus"))
                    .map(|lay| WalkFocusScope::enter(lay.focus_chain.borrow().clone(), lay.focus_visible.get()));
                SelectorMatcher.node_matches(node, selector, checked)
            }));
            bindings.set_canvas_text_measurer(Some(canvas_paint::text_measurer()));
            bindings.set_media_can_play(Some(Box::new(media::can_play_type)));
            bindings.set_media_playback(self.media_backend.is_some());
            bindings.set_dialog_handler(Some(self.dialog_forwarder(id)));
            bindings.set_canvas_image_loader(Some(canvas_paint::image_loader(self.lctx.image_manager.clone(), self.lctx.canvas_svgs.clone())));
            if self.config.nested_contexts {
                if let Err(e) = bindings.enable_frames() {
                    warn!(error = %e, "nested browsing contexts: the frame bindings did not install");
                }
            }
            if self.config.webassembly {
                if let Err(e) = bindings.enable_webassembly() {
                    warn!(error = %e, "WebAssembly did not install");
                }
            }
            if let Some(view) = self.views.get_mut(&id) {
                view.canvases = Some(bindings.canvas_source());
            }

            bindings
                .set_document(document.clone())
                .map_err(|e| EngineError::JsError(e.to_string()))?;

            bindings
                .set_location(&url)
                .map_err(|e| EngineError::JsError(e.to_string()))?;
            inspector_glue::attach(&bindings, &inspector, id.raw());
            self.attach_editing(id, &bindings);

            // `window.innerWidth/innerHeight` are this view's size, not the
            // bindings' 800x600 placeholder: pages pick layouts from them.
            if let Some((width, height)) = self.view_viewport(id) {
                bindings
                    .set_dimensions(width as f64, height as f64)
                    .map_err(|e| EngineError::JsError(e.to_string()))?;
                if let Some(view) = self.views.get_mut(&id) {
                    view.announced_viewport = Some((width as u32, height as u32));
                }
            }

            let view = self
                .views
                .get_mut(&id)
                .ok_or(EngineError::ViewNotFound(id))?;
            // The word was handed to this document at the commit above.
            bindings.set_view_control(Some(view.control.clone()));
            view.bindings = Some(bindings);
            // A fresh runtime: the document it runs is not the one a panic retired.
            view.doc.script_retired = false;
        }

        // Fonts the document declares inline (data:/file:/local paths) must
        // be in place BEFORE the first layout, or text is measured in the
        // fallback face and only repainted right on a later relayout.
        self.load_local_web_fonts(id);

        // Layout and render
        self.relayout_for(id, RelayoutCause::InitialLoad)?;

        // The document's inline scripts, then `DOMContentLoaded` and `load`,
        // as a URL load runs them. Script failures are the page's: they go
        // to the script log, not to this load's result.
        // A navigation away while they run: the rest of them and the
        // lifecycle events do not run, and this load fails as cancelled.
        if self.run_html_load_scripts(id, &watch) {
            self.load_cancelled(id, watch.nav_id);
            return Ok(());
        }
        self.flush_script_dom_writes(id, None)?;

        // A resize observation held for a frame gets that frame now: no turn may follow.
        if let Err(e) = self.run_held_observation_frame(id) {
            debug!(?id, ?e, "Held resize observation frame failed");
        }
        // Finish navigation
        let view = self
            .views
            .get_mut(&id)
            .ok_or(EngineError::ViewNotFound(id))?;
        view.navigation
            .finish_navigation()
            .map_err(|e| EngineError::NavigationError(e.to_string()))?;

        // Emit events
        if let Some(ref title) = title {
            let _ = self.event_tx.send(EngineEvent::TitleChanged {
                view_id: id,
                title: title.clone(),
            });
        }

        view.inspector.emit(InspectorEvent::LoadFinished {
            url: None,
            scripts_over_budget: view
                .script_log
                .iter()
                .filter(|r| r.outcome == ScriptOutcome::OverBudget)
                .count() as u32,
        });

        let _ = self.event_tx.send(EngineEvent::PageLoaded {
            view_id: id,
            url,
            title: view.title.clone(),
        });

        Ok(())
    }

    /// The script phase of [`Engine::load_html_as`]: the document's inline
    /// classic scripts in document order, then `DOMContentLoaded` and
    /// `load`, as [`Engine::run_page_scripts`] runs them for a URL load:
    /// the same `inline#n` names, script budget and script log. An inline
    /// HTML load has no network, so an external or module script is logged
    /// as skipped, and the page's timers are left to the live loop. Does
    /// nothing when JavaScript is off.
    fn run_html_load_scripts(&mut self, id: EngineViewId, watch: &NavWatch) -> bool {
        let (bindings, mut log, document, inspector) = match self.views.get_mut(&id) {
            Some(view) => match (view.bindings.take(), view.document.clone()) {
                (Some(bindings), Some(document)) => (
                    bindings,
                    std::mem::take(&mut view.script_log),
                    document,
                    view.inspector.clone(),
                ),
                (bindings, _) => {
                    view.bindings = bindings;
                    return false;
                }
            },
            None => return false,
        };
        let loop_limit = self.config.script_loop_iteration_limit;
        bindings.set_loop_iteration_limit(loop_limit);
        bindings.set_max_job_iterations(microtask_job_cap(&self.config));
        bindings.set_armed_max_job_iterations(armed_microtask_job_cap(&self.config));
        let budget = std::time::Duration::from_millis(self.config.script_budget_ms);
        let _js = install_load_script_js(&self.config, budget, id, true);
        charge_load_script_js_in_work(&self.config);

        // Counted as `fetch_page_scripts` counts them, so `inline#n` names
        // the same element on either path.
        let mut scripts: Vec<(String, usize, Result<String, ScriptOutcome>)> = Vec::new();
        let mut parser_sheets = rustkit_dom::ParserSheets::default();
        let mut index = 0usize;
        document.traverse(|node| {
            record_parser_sheet(&mut parser_sheets, node, scripts.len());
            if node.tag_name().map(|t| t.eq_ignore_ascii_case("script")) != Some(true) {
                return;
            }
            let Some(timing) = script_timing(node) else { return };
            index += 1;
            let external = node.get_attribute("src").is_some();
            let label = if external { format!("external#{index}") } else { format!("inline#{index}") };
            let body = match timing {
                Err(outcome) => Err(outcome),
                Ok(_) if external || is_module_script(node) => {
                    Err(ScriptOutcome::Skipped(HTML_LOAD_RUNS_INLINE_CLASSIC_ONLY))
                }
                Ok(_) => Ok(node.text_content()),
            };
            scripts.push((label, node.id.raw(), body));
        });

        let poisoned = Cell::new(false);
        let strip = |e: rustkit_bindings::BindingError| {
            let message = e.to_string();
            message
                .strip_prefix("JS error: Execution error: ")
                .map(str::to_string)
                .unwrap_or(message)
        };
        let run = |source: String, bytes: usize, f: &dyn Fn() -> Result<(), String>| {
            let started = std::time::Instant::now();
            let (caught, stopped) = with_script_js(&bindings, || {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    #[cfg(test)]
                    timer_turn_tests_hook::before_load_script();
                    f()
                }))
            });
            let elapsed_ms = started.elapsed().as_millis() as u64;
            let outcome = if stopped {
                log_script_stopped(&source, elapsed_ms, take_script_js_overrun());
                ScriptOutcome::OverBudget
            } else {
                match caught {
                    Ok(Ok(())) => ScriptOutcome::Ran,
                    Ok(Err(message)) => ScriptOutcome::Threw(message),
                    Err(_) => {
                        poisoned.set(true);
                        ScriptOutcome::EngineFailed(EngineFailure::Panic)
                    }
                }
            };
            ScriptRecord { source, bytes, elapsed_ms, outcome }
        };

        let _ = bindings.set_ready_state("loading");
        let mut carried: Vec<String> = Vec::new();
        let mut cancelled = false;
        let parser_sheets = Rc::new(parser_sheets);
        for (index, (label, node_id, body)) in scripts.into_iter().enumerate() {
            #[cfg(test)]
            load_phase(&format!("html-script:{index}"));
            if nav_cancel::cancelled(Some(watch)) {
                debug!(source = %label, "Navigation cancelled: the rest of its scripts do not run");
                cancelled = true;
                break;
            }
            let text = match body {
                Ok(text) => text,
                Err(outcome) => {
                    let record = ScriptRecord { source: label, bytes: 0, elapsed_ms: 0, outcome };
                    inspector_glue::log_script(&mut log, &inspector, record);
                    continue;
                }
            };
            if poisoned.get() || script_js_exhausted() || text.len() > MAX_PAGE_SCRIPT_BYTES {
                let outcome = if poisoned.get() {
                    ScriptOutcome::Skipped("JS engine panicked earlier on this page")
                } else if text.len() > MAX_PAGE_SCRIPT_BYTES {
                    ScriptOutcome::Skipped("too large to run inside the script budget")
                } else {
                    ScriptOutcome::OverBudget
                };
                log.push(ScriptRecord { source: label, bytes: text.len(), elapsed_ms: 0, outcome });
                continue;
            }
            info!(source = %label, bytes = text.len(), "Running inline script of an HTML load");
            let record = run(label.clone(), text.len(), &|| {
                let _ = bindings.set_current_script(Some(node_id));
                // An inline script of markup the host loaded: the page's own.
                bindings.register_script(&label, bindings.document_url().as_ref().map_or("", |url| url.as_str()), false);
                let result = bindings.with_parser_sheets(&document, &parser_sheets, index, || {
                    bindings.evaluate_named(&text, &label).map(|_| ()).map_err(strip)
                });
                let _ = bindings.set_current_script(None);
                result
            });
            inspector_glue::log_script(&mut log, &inspector, record);
            inspector_glue::drain_script_reports(&bindings, &inspector, &mut carried, &label);
        }

        let steps: [(&str, &dyn Fn() -> Result<(), String>); 2] = [
            ("event:DOMContentLoaded", &|| {
                if bindings.consume_stop() {
                    return Ok(());
                }
                bindings.set_ready_state("interactive").map_err(strip)?;
                bindings
                    .fire_lifecycle_event(rustkit_bindings::LifecycleTarget::Document, "DOMContentLoaded")
                    .map_err(strip)?;
                bindings
                    .fire_lifecycle_event(rustkit_bindings::LifecycleTarget::Window, "DOMContentLoaded")
                    .map_err(strip)
            }),
            ("event:load", &|| {
                if bindings.consume_stop() {
                    return Ok(());
                }
                bindings.set_ready_state("complete").map_err(strip)?;
                bindings
                    .fire_lifecycle_event(rustkit_bindings::LifecycleTarget::Window, "load")
                    .map_err(strip)
            }),
        ];
        for (source, step) in steps {
            if poisoned.get() || cancelled {
                break;
            }
            if nav_cancel::cancelled(Some(watch)) {
                cancelled = true;
                break;
            }
            // What the scripts wrote is laid out before the step, so its
            // listeners read fresh geometry.
            self.refresh_layout_for_script(id, &bindings);
            let record = run(source.to_string(), 0, step);
            if record.outcome != ScriptOutcome::Ran {
                inspector_glue::log_script(&mut log, &inspector, record);
            }
            for message in carried.drain(..) {
                log.push(ScriptRecord {
                    source: source.to_string(),
                    bytes: 0,
                    elapsed_ms: 0,
                    outcome: ScriptOutcome::Threw(message),
                });
            }
            inspector_glue::drain_reports(&bindings, &inspector, &mut log, source, 0);
        }

        if let Some(view) = self.views.get_mut(&id) {
            log.append(&mut view.script_log);
            view.script_log = log;
            view.bindings = Some(bindings);
            // A panic in a script of the load: no later turn runs script in that context.
            view.doc.script_retired |= poisoned.get();
        }
        cancelled
    }

    /// Record why the next relayout of `id` happens. Causes noted before one
    /// relayout accumulate: the first is kept, and each kind is counted.
    /// Diagnostics only: noting never lays anything out.
    pub fn note_relayout_cause(&mut self, id: EngineViewId, cause: RelayoutCause) {
        if let Some(view) = self.views.get_mut(&id) {
            view.relayout_pending.note(cause);
        }
    }

    /// [`Engine::relayout`] with its cause.
    pub fn relayout_for(
        &mut self,
        id: EngineViewId,
        cause: RelayoutCause,
    ) -> Result<(), EngineError> {
        self.note_relayout_cause(id, cause);
        self.relayout(id)
    }

    /// The view's relayouts since its current document was committed, by
    /// cause.
    pub fn relayout_stats(&self, id: EngineViewId) -> Option<&RelayoutStats> {
        self.views.get(&id).map(|v| &v.relayout_stats)
    }

    /// Re-layout a view.
    #[tracing::instrument(skip(self), fields(view_id = ?id))]
    /// Rebuild layout and repaint a view.
    ///
    /// Public so the shell can refresh after an edit changes a form
    /// control's value — the value lives in engine-side edit state, so
    /// nothing else would trigger a rebuild.
    ///
    /// Logs one `relayout cause=...` line with what was noted since the
    /// last relayout (see [`Engine::note_relayout_cause`]); nothing noted
    /// is `other(unattributed)`.
    pub fn relayout(&mut self, id: EngineViewId) -> Result<(), EngineError> {
        let _span = tracing::info_span!("relayout", ?id).entered();
        let _hold = wgate::hold("relayout");
        let started = std::time::Instant::now();

        // A pending pointer restyle is covered by this build, whoever asked.
        let mut pointer_restyle = None;
        let mut dirty = None;
        let mut identity = Vec::new();
        let mut causes = match self.views.get_mut(&id) {
            Some(view) => {
                view.restyle_only = view.pointer_restyle && view.relayout_pending.is_empty();
                pointer_restyle = view.pointer_restyle.then_some(view.restyle_only);
                dirty = view.pending_dirty.take();
                identity = std::mem::take(&mut view.pending_identity);
                if view.pointer_restyle {
                    view.relayout_pending.note(RelayoutCause::HoverOrFocus);
                }
                std::mem::take(&mut view.relayout_pending)
            }
            None => PendingCauses::default(),
        };
        if causes.is_empty() {
            causes.note(RelayoutCause::Other("unattributed"));
        }
        rustkit_flight::fr_event!(RelayoutStart, id.0, causes.counts.iter().count(), causes.counts.iter().next().map_or("", |(kind, _)| kind));
        let _flight_end = FlightEndOnDrop(rustkit_flight::Kind::RelayoutEnd, id.0, started);
        relayout_cause::set_last_build_reused_tree(false);
        relayout_cause::take_stage_ms();

        // Script's pause/play/cancel/finish of CSS animations are taken by
        // the build itself (`LayoutCtx::with_building`), so a forced
        // layout sees them too.

        // The builds' sheet and custom-property extraction (LAT1): outside
        // `build_ms`, so the line names it.
        let extract_before = SheetExtract::totals().extract_us;
        // INC5 stage 2: script writes whose dirty set restyles nothing and
        // changes no box (`data-*`/`aria-*` no selector reads) leave the box
        // tree as it was: the build may be skipped. Only for relayouts that
        // script writes alone asked for.
        if incremental_layout::mode() != incremental_layout::Mode::Off {
            let only_script = !causes.counts.is_empty()
                && causes
                    .counts
                    .iter()
                    .all(|(kind, _)| matches!(kind, "script_mutation" | "timer" | "scroll" | "observer_callback"));
            let nothing_dirty = dirty.as_ref().is_some_and(|d| d.full.is_none() && d.nodes.is_empty());
            if let Some(view) = self.views.get(&id) {
                view.lay
                    .incremental_skip_build
                    .set(only_script && nothing_dirty && pointer_restyle.is_none());
            }
        }
        // LPF1: script writes that marked their elements for a new style and paint only (no box,
        // no layout, no subtree or sibling restyle) may build those elements alone.
        let cooling = self.views.get(&id).is_some_and(|view| {
            let left = view.lay.script_cooldown.get();
            // The cooldown's last relayout keeps its tree, for the attempt after it (LPF3: a
            // `no kept tree` miss followed every cooldown).
            if left == 1 {
                view.lay.want_script_unlaid.set(true);
            }
            if left > 0 {
                view.lay.script_cooldown.set(left - 1);
            }
            left > 0
        });
        // The one trust check (R1): everything that happened in the task is in the set the short
        // path trusts. The set is from the log, so a mark with no log record made it full
        // (`unlogged_mark`); a scroll in the task is not in it; and every cause is a script one.
        let scrolled_in_task = self
            .views
            .get(&id)
            .is_some_and(|view| view.lay.scrolled_in_task.replace(false));
        // FORCED-LAYOUT-REUSE: only a relayout that a script's own writes asked for may paint the
        // tree the task's forced layout built. A native scroll is already applied
        // before listeners run. Any further scroll in the task still refuses reuse.
        if let Some(view) = self.views.get(&id) {
            if view.lay.forced_tree.borrow().is_some() {
                let script_only = !causes.counts.is_empty()
                    && causes
                        .counts
                        .iter()
                        .all(|(kind, _)| matches!(kind, "script_mutation" | "timer" | "observer_callback" | "input" | "scroll"));
                let refused = if pointer_restyle.is_some() {
                    Some("miss:pointer_restyle")
                } else if scrolled_in_task {
                    Some("miss:scrolled")
                } else if !script_only {
                    Some("miss:cause")
                } else {
                    None
                };
                if let Some(why) = refused {
                    view.lay.forced_tree.borrow_mut().take();
                    forced_reuse::note(why);
                }
            }
        }
        let mut script_note = "-".to_string();
        // REG-TRANS-FASTPATH: an animation frame whose registered custom property transitions
        // took no paint-only frame names the elements that animate; a relayout the animations
        // alone asked for restyles only those (and what is under them) on the same short path.
        let animation_roots = self
            .views
            .get(&id)
            .and_then(|view| view.lay.animation_roots.borrow_mut().take())
            .filter(|_| {
                !causes.counts.is_empty()
                    && causes.counts.iter().all(|(kind, _)| kind == "animation")
                    && causes.mutations.is_empty()
                    && dirty.as_ref().is_none_or(|d| d.full.is_none() && d.nodes.is_empty())
                    && !scrolled_in_task
            });
        if let (true, Some(roots)) =
            (script_restyle_enabled() && pointer_restyle.is_none() && !cooling, animation_roots)
        {
            if let Some(view) = self.views.get(&id) {
                view.lay.script_idle.set(0);
                *view.lay.script_roots.borrow_mut() = Some(roots);
            }
        } else if script_restyle_enabled() && pointer_restyle.is_none() && !cooling {
            match script_restyle_roots(&causes, dirty.as_ref(), scrolled_in_task) {
                Ok((roots, declared)) => {
                    if let Some(view) = self.views.get(&id) {
                        view.lay.script_idle.set(0);
                        view.lay.script_roots_declared.set(declared);
                        *view.lay.script_roots.borrow_mut() = Some(roots);
                    }
                }
                Err(why) => {
                    script_note = format!("refused:{why}");
                    // No script paint write in a row of relayouts: the kept tree is let go.
                    if let Some(view) = self.views.get(&id) {
                        // A measured edit still uses the same retained tree. Counting
                        // it as idle evicted that tree on every frame after the eighth.
                        let measured = view.lay.forced_tree.borrow().is_some()
                            && view.lay.forced_splice_stamp.borrow().is_some();
                        let idle = if measured { 0 } else { view.lay.script_idle.get().saturating_add(1) };
                        view.lay.script_idle.set(idle);
                        if idle >= SCRIPT_RESTYLE_IDLE {
                            view.lay.want_script_unlaid.set(false);
                            view.lay.script_unlaid.borrow_mut().take();
                            view.lay.forced_splice_stamp.borrow_mut().take();
                            // ... and the run of misses has ended (LPF3).
                            view.lay.script_last_cooldown.set(None);
                        }
                    }
                }
            }
        } else if cooling {
            script_note = "cooling".to_string();
        }
        let tried = self.views.get(&id).is_some_and(|view| {
            view.lay.script_roots.borrow().is_some() && view.lay.forced_tree.borrow().is_none()
        });
        let retained = self.enter_retained_styles(id, &causes, dirty.as_ref());
        // PR 3: a relayout whose styles were kept may splice what its writes built into the
        // kept box tree; every full build keeps its tree for the next.
        if let Some(view) = self.views.get(&id) {
            let boxes = retained_styles_mode().keeps_boxes();
            if boxes {
                view.lay.want_script_unlaid.set(true);
            }
            let trusted = retained && STYLE_MEMO.with(|m| m.borrow().as_ref().is_some_and(|memo| memo.key.is_some()));
            *view.lay.splice_roots.borrow_mut() = match (boxes && trusted, dirty.as_ref()) {
                (true, Some(dirty)) if !dirty.nodes.is_empty() => {
                    let mut roots: Vec<usize> = dirty.nodes.keys().copied().collect();
                    roots.sort_unstable();
                    Some(roots)
                }
                _ => None,
            };
            // MM-COUNT-CHANGE-FRAMES: with the retained styles off, writes that change style and
            // paint only (the ones the short path takes) may still build just the written elements
            // and splice them into the kept box tree, so a box that comes or goes (a tile shown
            // with `display`) does not restyle every element of the page.
            // A sheet that names `:indeterminate` or `:default` makes one control's write restyle
            // its radio group and form, which the written elements alone do not say.
            let form_state = view.lay.rule_reads.borrow().as_ref().is_some_and(|index| {
                let pseudos = &index.reads.invalidation.pseudos;
                pseudos.contains_key("indeterminate") || pseudos.contains_key("default")
            });
            if !boxes && !form_state && script_restyle_enabled() && script_splice_mode() != ScriptSplice::Off {
                if let Ok((roots, false)) = script_restyle_roots(&causes, dirty.as_ref(), scrolled_in_task) {
                    *view.lay.splice_roots.borrow_mut() = Some(roots);
                    view.lay.want_script_unlaid.set(true);
                    SCRIPT_SPLICE_ACTIVE.with(|a| a.set(true));
                }
            }
            *view.lay.splice_identity.borrow_mut() = std::mem::take(&mut identity);
        }
        let layout_skipped = self.relayout_uncounted(id);
        SCRIPT_SPLICE_ACTIVE.with(|a| a.set(false));
        if let Some(view) = self.views.get(&id) {
            view.lay.splice_roots.borrow_mut().take();
            view.lay.splice_identity.borrow_mut().clear();
        }
        self.leave_retained_styles(id, retained);
        let mut script_walked = None;
        if let Some(view) = self.views.get(&id) {
            view.lay.incremental_skip_build.set(false);
            view.lay.script_roots.borrow_mut().take();
            script_walked = view.lay.script_walked.take();
        }
        if tried {
            script_note = match script_walked {
                Some(walked) => format!("hit:walked={walked}"),
                None => format!("miss:{}", LAST_RESTYLE_MISS.with(|why| why.borrow().clone()).replace(' ', "_")),
            };
        }
        let layout_skipped = layout_skipped?;
        // A drop-down whose select left the document, lost the focus or
        // was disabled closes (Chrome).
        self.close_stale_select_popup(id);

        let took_ms = started.elapsed().as_secs_f64() * 1000.0;
        let extract_ms = SheetExtract::totals().extract_us.saturating_sub(extract_before) as f64 / 1000.0;
        let stages = relayout_cause::take_stage_ms();
        let tree_reused = relayout_cause::last_build_reused_tree();
        // What an incremental restyle would have done (PR 1: logged only).
        // No script-write set: an animation frame that needed a layout says
        // so (LAT14); anything else nobody computed a set for.
        let dirty = dirty.unwrap_or_else(|| {
            restyle_invalidation::DirtySet::full(if causes.counts.get("animation") > 0 {
                "animation"
            } else {
                "no_dom_record"
            })
        });
        let mut would = format!("dirty_nodes={} would_path={}", dirty.nodes.len(), dirty.would_path());
        if let Some(view) = self.views.get(&id) {
            if view.lay.background_patches.get() != view.relayout_stats.background_patches {
                would.push_str(" paint_patch=background");
            }
            if view.lay.block_resizes.get() != view.relayout_stats.block_resizes {
                would.push_str(" local_resize=true");
            }
        }
        // RETAINED-STYLES-SPLICE: what the kept-boxes splice did, in `boxes` modes.
        if retained_styles_mode().keeps_boxes() {
            let outcome = SPLICE_OUTCOME.with(|o| std::mem::take(&mut *o.borrow_mut()));
            would.push_str(&format!(" splice={}", if outcome.is_empty() { "-" } else { outcome.as_str() }));
        }
        if let Some(reason) = dirty.full {
            would.push_str(&format!(" full_reason={reason}"));
        }
        if let Some(write) = &dirty.root_write {
            would.push_str(&format!(" root_write={write}"));
            if let Some(path) = dirty.full_path {
                would.push_str(&format!(" full_path={path}"));
            }
        }
        // INC5: what the incremental layout path did with this relayout.
        if incremental_layout::mode() != incremental_layout::Mode::Off {
            if let Some(view) = self.views.get(&id) {
                would.push_str(&format!(" inc_layout={}", view.lay.incremental_stats.borrow().last));
            }
        }
        // Why a pending pointer restyle took the full path.
        match pointer_restyle {
            Some(true) if !layout_skipped => {
                let why = LAST_RESTYLE_MISS.with(|why| why.borrow().clone());
                would.push_str(&format!(" restyle_miss={why:?}"));
            }
            Some(false) => would.push_str(" restyle_miss=\"not tried\""),
            _ => {}
        }
        // LAT14: why an animation frame took the full path (the live log
        // runs at info; the frame's own line is debug).
        if causes.counts.get("animation") > 0 {
            let why = LAST_ANIMATION_MISS.with(|why| std::mem::take(&mut *why.borrow_mut()));
            if !why.is_empty() {
                would.push_str(&format!(" anim_miss={why:?}"));
            }
        }
        let kind = causes.first.as_ref().map_or("unknown", RelayoutCause::kind);
        let reuse = forced_reuse::take_last();
        wgate::note_relayout(wgate::RelayoutCost {
            cause: kind, ms: took_ms, dirty_nodes: dirty.nodes.len(),
            full_reason: dirty.full, skipped: layout_skipped, reuse,
        });
        let detail = if self.presenter.is_none() {
            self.views.get(&id).and_then(|v| {
                relayout_cause::detail(
                    &v.lay.relayout_log,
                    kind,
                    std::time::Instant::now(),
                    relayout_cause::is_slow(took_ms, stages.build),
                )
            })
        } else {
            Some(0)
        };
        if let Some(omitted) = detail {
            let cause = causes
                .first
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_default();
            info!(
                ?id,
                "relayout cause={} causes={} mutations={} tree_reused={} took_ms={:.1} {} svg_markups={} svg_keys={} extract_ms={:.1} layout_skipped={} {} script_restyle={} forced_reuse={} omitted={}",
                cause,
                causes.counts,
                causes.mutations,
                tree_reused,
                took_ms,
                stages,
                stages.svg_markups,
                stages.svg_keys,
                extract_ms,
                layout_skipped,
                would,
                script_note,
                reuse,
                omitted
            );
        }
        if let Some(view) = self.views.get_mut(&id) {
            view.last_dirty = Some(dirty);
            view.relayout_stats.record(&causes, tree_reused, took_ms);
            view.relayout_stats.last_build_ms = stages.build;
            view.relayout_stats.last_svg_ms = stages.svg;
            view.relayout_stats.last_svg_markups = stages.svg_markups;
            view.relayout_stats.last_svg_keys = stages.svg_keys;
            view.relayout_stats.last_layout_ms = stages.layout;
            view.relayout_stats.block_resizes = view.lay.block_resizes.get();
            view.relayout_stats.background_patches = view.lay.background_patches.get();
            view.inspector.relayout(causes.first.as_ref(), took_ms);
            if layout_skipped {
                view.relayout_stats.layouts_skipped =
                    view.relayout_stats.layouts_skipped.saturating_add(1);
            }
            if let Some(walked) = script_walked {
                view.relayout_stats.script_restyles = view.relayout_stats.script_restyles.saturating_add(1);
                view.relayout_stats.last_restyle_walked = walked;
            }
        }
        Ok(())
    }

    /// The relayout itself: build, lay out, paint. Returns whether the
    /// layout pass was skipped (the build changed only what is painted).
    /// TREE-REUSE (a): put the view's retained styles where this relayout's build replays them
    /// (`STYLE_MEMO`), with every element the script writes reached marked stale. They are kept
    /// only across a relayout that script writes alone asked for and whose writes the dirty set
    /// covers (`DirtySet::full` is none), with the same script-set control state; any other
    /// relayout starts them over (the build records). True when they were put in place, for
    /// [`Engine::leave_retained_styles`].
    fn enter_retained_styles(
        &mut self,
        id: EngineViewId,
        causes: &PendingCauses,
        dirty: Option<&restyle_invalidation::DirtySet>,
    ) -> bool {
        let mode = retained_styles_mode();
        let Some(view) = self.views.get_mut(&id) else {
            return false;
        };
        if mode == RetainedStyles::Off {
            view.retained_styles = None;
            return false;
        }
        // A load's memo span is armed: its builds use that memo.
        if STYLE_MEMO.with(|m| m.borrow().is_some()) {
            return false;
        }
        let controls = retained_controls_fingerprint(&view.lay);
        let mut memo = view
            .retained_styles
            .take()
            .unwrap_or_else(|| StyleMemo::retained(mode.verifies()));
        memo.verify = mode.verifies();
        let trusted = memo.key.is_some()
            && memo.controls == controls
            && dirty.is_some_and(|d| d.full.is_none())
            && !causes.counts.is_empty()
            && causes
                .counts
                .iter()
                .all(|(kind, _)| matches!(kind, "script_mutation" | "timer" | "observer_callback"));
        // A stretch with no script relayouts: let the styles go, and record none.
        memo.untrusted_run = if trusted { 0 } else { memo.untrusted_run + 1 };
        let script_caused = causes
            .counts
            .iter()
            .any(|(kind, _)| matches!(kind, "script_mutation" | "timer" | "observer_callback"));
        if memo.untrusted_run > RETAINED_IDLE && !script_caused {
            let run = memo.untrusted_run;
            let mut idle = StyleMemo::retained(memo.verify);
            idle.untrusted_run = run;
            view.retained_styles = Some(idle);
            return false;
        }
        match (trusted, dirty, view.document.clone()) {
            (true, Some(dirty), Some(document)) => {
                for (&raw, &bits) in &dirty.nodes {
                    let Some(node) = document.get_node(rustkit_dom::NodeId::new(raw)) else {
                        continue;
                    };
                    memo.stale.insert(node.id);
                    if bits & (restyle_invalidation::SUBTREE_STYLE | restyle_invalidation::BOX) != 0 {
                        let mut under = node.children();
                        while let Some(child) = under.pop() {
                            memo.stale.insert(child.id);
                            under.extend(child.children());
                        }
                    }
                }
            }
            _ => {
                memo.key = None;
                memo.styles.clear();
                memo.pseudos.clear();
                memo.stale.clear();
            }
        }
        memo.controls = controls;
        STYLE_MEMO.with(|m| *m.borrow_mut() = Some(memo));
        true
    }

    /// Keep the styles [`Engine::enter_retained_styles`] put in place for the view's next relayout.
    fn leave_retained_styles(&mut self, id: EngineViewId, entered: bool) {
        if !entered {
            return;
        }
        let Some(mut memo) = STYLE_MEMO.with(|m| m.borrow_mut().take()) else {
            return;
        };
        memo.in_build = None;
        if let Some(view) = self.views.get_mut(&id) {
            view.retained_styles = Some(memo);
        }
    }

    fn relayout_uncounted(&mut self, id: EngineViewId) -> Result<bool, EngineError> {
        // This build reads the hovered and pressed chains as they are now.
        let mut restyle_only = false;
        // FORCED-LAYOUT-REUSE: the task's forced layout's tree is this relayout's to take or drop.
        let mut forced = None;
        // Any intervening publication (including a short path) retires
        // the references to the previous frame's styles.
        let mut root_styles = None;
        if let Some(view) = self.views.get_mut(&id) {
            root_styles = view.lay.root_styles.borrow_mut().take();
            view.pointer_restyle = false;
            restyle_only = std::mem::take(&mut view.restyle_only);
            forced = view.lay.forced_tree.borrow_mut().take();
            if forced.is_some() {
                forced_reuse::note("miss:short_path");
            }
        }
        let view = self.views.get(&id).ok_or(EngineError::ViewNotFound(id))?;

        // Text measurement below resolves family names; make THIS view's
        // declared faces the ones that resolve.
        self.install_web_fonts(id);

        let document = view
            .document
            .as_ref()
            .ok_or(EngineError::RenderError("No document".into()))?
            .clone();

        // Get view bounds (from headless_bounds if headless, otherwise from viewhost)
        let bounds = if let Some(headless_bounds) = view.headless_bounds {
            headless_bounds
        } else {
            self.presenter
                .as_mut()
                .unwrap()
                .host_bounds(view.viewhost_id)?
        };

        debug!(
            ?id,
            width = bounds.width,
            height = bounds.height,
            "Performing layout"
        );

        // Inline <svg> subtrees parse into svg_cache before the tree build,
        // which only looks the documents up; the author paint declarations
        // go first, since they are part of the markup that is parsed.
        {
            let _svg = relayout_cause::time_stage(relayout_cause::Stage::Svg);
            self.cache_svg_paint_styles(&document, id, Some((bounds.width as f32, bounds.height as f32)));
            self.lctx.cache_inline_svgs(&document, self.views.get(&id).map(|v| &*v.lay));
        }

        // Get external stylesheets from view state
        let external_stylesheets = self
            .views
            .get(&id)
            .map(|v| v.external_stylesheets.clone())
            .unwrap_or_default();

        // A pointer restyle that changed only what is painted keeps the
        // laid-out tree, and builds no more of the page than the elements
        // that gained or lost the pseudo-class.
        if restyle_only
            && self.repaint_restyled(id, &document, &external_stylesheets, (bounds.width, bounds.height))?
        {
            return Ok(true);
        }
        // LPF1: script writes that change only paint build only the written elements.
        let script_roots = self.views.get(&id).and_then(|view| view.lay.script_roots.borrow_mut().take());
        let root_styles = root_styles.filter(|_| script_roots.as_deref().is_some_and(|roots| {
            self.views.get(&id).is_some_and(|v| v.lay.script_roots_declared.get())
                && document.document_element().is_some_and(|html| roots == [html.id.raw()])
        }));
        // A synchronous read already built the mutated document. A
        // speculative paint build here would overwrite last_build_elements
        // with a partial count and prevent the next measured edit from
        // retaining a large tree. Validate the forced tree first instead.
        if let Some(written) = script_roots.filter(|_| forced.is_none()) {
            if self.repaint_script_restyled(id, &document, &external_stylesheets, (bounds.width, bounds.height), written)? {
                return Ok(true);
            }
        }

        let javascript_enabled = self.config.javascript_enabled;
        // INC5 stage 2: the incremental path takes the published tree back
        // without a copy when nothing else holds it; the view's own handle
        // goes first (the bindings hold theirs weakly).
        if incremental_layout::mode() != incremental_layout::Mode::Off {
            if let Some(view) = self.views.get_mut(&id) {
                view.layout = None;
            }
        }
        // FORCED-LAYOUT-REUSE: the tree the task's last forced layout built, when nothing that
        // build read has changed since (`forced_reuse`).
        let reuse = forced.and_then(|forced| {
            let building = self.build_view(id);
            let view = self.views.get(&id)?;
            let outcome = forced.reuse_outcome(&self.lctx, &view.lay, &document, &building, (bounds.width, bounds.height));
            forced_reuse::note(outcome);
            (outcome == "hit").then_some(forced)
        });
        let mut repainted = false;
        let mut measured_scroll = None;
        let mut retained_list = None;
        let root_box: Rc<LayoutBox> = match reuse {
            Some(forced) if !forced_reuse::verifies() => {
                if let Some(view) = self.views.get(&id) {
                    if forced.unchanged_paint && background_patch::eligible(view) {
                        retained_list = view.display_list.as_ref().filter(|list| list.patchable_paint()).cloned();
                    }
                    view.lay.forced_reuses.set(view.lay.forced_reuses.get() + 1);
                    // As the build this stands for would have (`LayoutCtx::with_building`): the
                    // clock it was built at. Nothing animates, so nothing was captured.
                    let mut anims = view.lay.animations.borrow_mut();
                    anims.last_build_clock = Some(anims.clock_ms);
                }
                // The geometry read already stamped the element offsets and sticky
                // constraints and measured the document. The stamp covers the viewport
                // and element scroll generation. Window scroll can still have changed.
                measured_scroll = Some(forced.max_scroll_y);
                forced.tree
            }
            reuse => {
                // LPF1: this build is the one the view publishes, so it is the one kept for script
                // paint writes (when they asked for it). The guard clears the flag after the
                // build, also if the build unwinds.
                let retaining = self.views.get(&id).map(|view| view.lay.clone());
                let retain = retaining.as_ref().map(|lay| FlagGuard::set(&lay.retain_script_unlaid_now));
                // A whole-page paint miss already saves a pre-layout tree.
                // Record its inputs and element spans so the next geometry
                // read can use it without another snapshot of the page.
                let building = self.build_view(id);
                let tracking = retaining.as_ref().filter(|lay| {
                    lay.want_script_unlaid.get() && lay.last_build_elements.get() >= 1024
                        && forced_reuse::keeps_trees() && !document.has_shadow_roots()
                        && forced_reuse::animations_refuse(lay).is_none()
                });
                let before = tracking.map(|lay| {
                    *lay.forced_numbering.borrow_mut() = Some(Default::default());
                    (lay.container_unsettled.get(), lay.scrollbars_unsettled.get())
                });
                let styles = root_restyle::Publication::begin(
                    &self.lctx, &building, &document, (bounds.width, bounds.height), root_styles,
                );
                let prior = styles.as_ref().filter(|p| p.can_repaint()).and_then(|_| {
                    let layout = self.views.get_mut(&id)?.layout.take()?;
                    Rc::try_unwrap(layout).ok()
                });
                let built = self.lctx.lay_out_document(
                    building.clone(),
                    prior,
                    &document,
                    &external_stylesheets,
                    javascript_enabled,
                    (bounds.width, bounds.height),
                );
                repainted = retaining.as_ref().is_some_and(|lay| lay.script_walked.get().is_some());
                drop(styles);
                let built = Rc::new(built);
                if let Some(lay) = tracking {
                    let numbers = lay.forced_numbering.borrow_mut().take();
                    if before == Some((lay.container_unsettled.get(), lay.scrollbars_unsettled.get()))
                        && forced_reuse::animations_refuse(lay).is_none() && lay.script_unlaid.borrow().is_some()
                    {
                        let stamp = forced_reuse::Stamp::take(&self.lctx, lay, &document, &building, (bounds.width, bounds.height));
                        *lay.forced_splice_stamp.borrow_mut() = numbers.map(|n| forced_reuse::SpliceBase {
                            stamp, spans: n.current, layout: Rc::downgrade(&built),
                        });
                    }
                }
                drop(retain);
                // Verify: the tree that would have been painted, against the full build.
                if let (Some(kept), Some(view)) = (reuse, self.views.get(&id)) {
                    stamp_element_scrolls(&built, &view.lay.element_scrolls);
                    built.stamp_sticky((bounds.width as f32, bounds.height as f32));
                    match first_box_difference(&kept.tree, &built, &mut Vec::new()) {
                        None => forced_reuse::note("verify:same"),
                        Some(difference) => {
                            forced_reuse::note("verify:differs");
                            forced_reuse::note_difference();
                            tracing::error!(%difference, "Forced layout reuse: the forced tree differs from a full build");
                            #[cfg(test)]
                            if incremental_layout::panic_on_mismatch() {
                                panic!("forced layout reuse verify: {difference}");
                            }
                        }
                    }
                }
                built
            }
        };

        // Debug: log the layout box tree AFTER layout
        fn debug_layout_box(box_: &LayoutBox, depth: usize) {
            if depth > 5 {
                return;
            } // Limit depth
            let indent = "  ".repeat(depth);
            let bg = box_.style.background_color;
            let dims = &box_.dimensions;
            tracing::debug!(
                "{}[{:?}] bg=rgba({},{},{},{:.1}) dims=({:.0}x{:.0} @ {:.0},{:.0}) children={}",
                indent,
                box_.box_type,
                bg.r,
                bg.g,
                bg.b,
                bg.a,
                dims.content.width,
                dims.content.height,
                dims.content.x,
                dims.content.y,
                box_.children.len()
            );
            for child in &box_.children {
                debug_layout_box(child, depth + 1);
            }
        }
        if tracing::enabled!(tracing::Level::DEBUG) {
            debug_layout_box(&root_box, 0);
        }

        // Element scroll offsets carry over to the new boxes, clamped to them.
        if let Some(view) = self.views.get(&id) {
            if measured_scroll.is_none() {
                stamp_element_scrolls(&root_box, &view.lay.element_scrolls);
                root_box.stamp_sticky((bounds.width as f32, bounds.height as f32));
            }
            root_box.stamp_sticky_shifts(view.scroll_offset);
        }

        // Which boxes hold something outside their own box is found again
        // at the next hit test (`LayoutBox::forget_hit_overflow`). Before the
        // display list: the paint orders it keeps for the hit test belong to
        // the generation this starts.
        root_box.forget_hit_overflow();

        // A geometry-only change still publishes a new hit-test tree.
        // An empty block that painted nothing before or after needs no new commands.
        let reused_list = retained_list.is_some();
        let display_list = retained_list.unwrap_or_else(|| Arc::new(self.display_list_for(id, &root_box, ListBuild::Layout)));

        debug!(
            ?id,
            num_commands = display_list.commands.len(),
            "Generated display list"
        );

        // Debug: log first 10 display commands
        for (i, cmd) in display_list.commands.iter().take(10).enumerate() {
            trace!("DisplayCmd[{}]: {:?}", i, cmd);
        }

        // Update max scroll offset based on content size
        let max_scroll_y = measured_scroll.unwrap_or_else(|| {
            let html_clips = self.views.get(&id).is_some_and(|v| v.lay.html_clips.get());
            (scrollable_bottom(&root_box, html_clips) - bounds.height as f32).max(0.0)
        });

        // Store
        let view = self
            .views
            .get_mut(&id)
            .ok_or(EngineError::ViewNotFound(id))?;
        view.held_fixed = Some(root_box.held_fixed_paths());
        view.layout = Some(root_box);
        if let Some(layout) = view.layout.as_ref() {
            incremental_layout::adopt(&view.lay, layout);
        }
        view.doc.laid_with = Some(LaidWith {
            hover: view.doc.lay.hover_chain.borrow().clone(),
            active: view.doc.lay.active_chain.borrow().clone(),
            focused: view.doc.lay.focused_node.get().map(|node| node.raw()),
            focus_chain: view.doc.lay.focus_chain.borrow().clone(),
            focus_visible: view.doc.lay.focus_visible.get(),
            size: (bounds.width, bounds.height),
        });
        // Script reads of geometry (getBoundingClientRect, offsetWidth, ...)
        // answer from this layout, measured on the first read.
        if let (Some(bindings), Some(layout)) = (view.live_bindings(), view.layout.as_ref()) {
            let _snapshot_time = time_stage(Stage::Snapshot);
            publish_geometry(bindings, layout, root_element_id(view), view.lay.clone());
        }
        view.display_list = Some(display_list);
        if reused_list {
            view.relayout_stats.lists_reused += 1;
            view.lay.spare_paint.borrow_mut().take();
        }
        view.animation_list_behind = false;
        view.frame_generation += 1;
        view.max_scroll_offset = (0.0, max_scroll_y); // Update max scroll
        // Re-clamp: a relayout can shrink the document (or a navigation can
        // replace it) while the user is scrolled past the new maximum, which
        // would render a translate into empty space.
        view.scroll_offset = (
            view.scroll_offset.0.min(view.max_scroll_offset.0),
            view.scroll_offset.1.min(max_scroll_y),
        );
        // window.scrollX/scrollY and the clamp on scrollTo read these.
        if let Some(bindings) = view.live_bindings() {
            bindings.set_scroll_state(view.scroll_offset, view.max_scroll_offset);
        }
        view.inspector.laid_out();
        if let Some(bindings) = self.views.get(&id).and_then(|v| v.live_bindings()) {
            bindings.set_forced_layout(self.forced_layout_for(id));
        }

        // Render
        self.render(id)?;

        Ok(repainted)
    }

    /// The display list of a laid-out tree, as the renderer takes it.
    fn display_list_for(&mut self, id: EngineViewId, root_box: &LayoutBox, source: ListBuild) -> DisplayList {
        wgate::note_list_build(source);
        let _display_list_span = tracing::info_span!("build_display_list").entered();
        let _display_list_time = time_stage(Stage::DisplayList);
        // The list shapes every line of text, and shaping resolves family
        // names: THIS view's declared faces must be the ones that resolve.
        // A relayout installed them when it started; the frames that build
        // a list over the boxes already laid out (a paint-only animation
        // frame, an element scroll) come here with whatever the last view
        // to paint left installed, and shaped the page's text in the
        // fallback font when that was another view (E52).
        self.install_web_fonts(id);
        let selected = self.selection_paint(id, root_box);
        let caret = self.caret_paint(id, root_box);
        let text_caret = match caret {
            Some(selection::CaretPaint::Text(node, offset)) => Some((node, offset)),
            _ => None,
        };
        // Any full paint ends the sequence of command patches.
        if let Some(view) = self.views.get(&id) {
            view.lay.spare_paint.borrow_mut().take();
        }
        // PASS-MEMO (TEXT-RELAYOUT): lines painted as in this view's last list are not shaped again.
        rustkit_layout::begin_paint_pass(id.0);
        let previous = self.views.get(&id).and_then(|v| v.display_list.clone());
        let mut dl = DisplayList::build_replacing(root_box, selected, text_caret, previous);
        // A host with no text where the caret is: the caret at the start of
        // its content box.
        if let Some(selection::CaretPaint::Box(host)) = caret {
            if let Some(b) = box_of_node(root_box, host) {
                let size = match b.style.font_size {
                    rustkit_css::Length::Px(px) => px,
                    _ => 16.0,
                };
                dl.commands.push(rustkit_layout::DisplayCommand::Caret {
                    x: b.dimensions.content.x,
                    y: b.dimensions.content.y,
                    height: size * 1.2,
                    color: b.style.color,
                });
            }
        }
        self.expand_resources(id, &mut dl);
        // An open `<select>` drop-down paints over the page.
        self.append_select_popup(id, &mut dl);
        work_counters::count(|c| {
            c.display_lists += 1;
            c.display_items += dl.commands.len() as u64;
        });
        dl
    }

    fn expand_resources(&mut self, id: EngineViewId, dl: &mut DisplayList) {
        use rustkit_layout::DisplayCommand;
        // Keep the original command buffer and text slots for HTML-only pages.
        if !dl.commands.iter().any(|c| matches!(c,
            DisplayCommand::Image { .. } | DisplayCommand::BackgroundImage { .. } | DisplayCommand::MaskedColor { .. }
        )) {
            if let Some(v) = self.views.get_mut(&id) {
                v.canvas_paints.clear();
            }
            return;
        }
        // Splice cached SVG documents in place of their Image commands.
        // Done once per layout (not per frame): the renderer only speaks
        // raster textures, so vector images become their own command
        // runs positioned in the image's dest_rect.
        // Normalize resource URLs to absolute, then splice SVGs.
        //
        // CSS `url(...)` is parsed without a base (the parser is a free
        // function with no document in scope), and `<img>` boxes carry
        // whatever the build produced. The loader caches under ABSOLUTE
        // urls, so any relative key here misses the cache and then fails
        // to parse in the paint path — `Invalid URL for image`, once per
        // image per frame. Rewriting here means the renderer only ever
        // sees keys that match what the loader stored.
        let mut expanded = Vec::with_capacity(dl.commands.len());
        // The canvases' paints from the last list; what this list does not
        // reuse or repaint is dropped with it.
        let (canvas_source, mut last_paints) = match self.views.get_mut(&id) {
            Some(v) => (v.canvases.clone(), std::mem::take(&mut v.canvas_paints)),
            None => (None, HashMap::new()),
        };
        let mut canvas_paints = HashMap::new();
        let commands = std::mem::take(&mut dl.commands);
        let mut relocate = dl.text_relocations();
        for (index, mut cmd) in commands.into_iter().enumerate() {
            relocate(index, expanded.len());
            // A canvas paints what script drew on it (canvas_paint), again
            // only when its recording or its box changed.
            if let rustkit_layout::DisplayCommand::Image { url, content_box: dest_rect, .. } = &cmd {
                if let Some(node) = frame_node(url) {
                    // A frame paints its own display list, clipped to the
                    // iframe's content box and moved to it.
                    let frame_list = self
                        .views
                        .get(&id)
                        .and_then(|v| v.frames.get(&node))
                        .and_then(|f| self.views.get(&f.view))
                        .and_then(|frame| frame.doc.display_list.clone().map(|list| (list, frame.doc.scroll_offset)));
                    let frame = self.views.get_mut(&id).and_then(|v| v.frames.get_mut(&node));
                    if let (Some((list, scroll)), Some(frame)) = (frame_list, frame) {
                        let parts = frame.scroll_index.visible(&list, scroll.1, dest_rect.height);
                        expanded.push(rustkit_layout::DisplayCommand::PushClip(*dest_rect));
                        expanded.push(rustkit_layout::DisplayCommand::PushTransform {
                            matrix: [1.0, 0.0, 0.0, 1.0, dest_rect.x, dest_rect.y],
                            origin: (0.0, 0.0),
                        });
                        append_scrolled(&mut expanded, parts.into_iter().flatten(), scroll);
                        expanded.push(rustkit_layout::DisplayCommand::PopTransform);
                        expanded.push(rustkit_layout::DisplayCommand::PopClip);
                    }
                    continue;
                }
            }
            // MEDIA-AVF M1.1: a media element's box with no metadata paints nothing. A
            // video's (`rustkit-video:`) paints its newest frame once the presenter has
            // one (step 3); until then the renderer finds no texture and skips it.
            if let rustkit_layout::DisplayCommand::Image { url, .. } = &cmd {
                if rustkit_layout::key_has_no_ratio(url) {
                    continue;
                }
            }
            if let rustkit_layout::DisplayCommand::Image { url, .. } = &cmd {
                if let Some(node) = canvas_paint::canvas_node(url) {
                    if let Some(source) = &canvas_source {
                        let paint = canvas_paint::CanvasPaint::reuse_or_paint(
                            last_paints.remove(&node),
                            source,
                            node,
                            &cmd,
                        );
                        if let Some(paint) = paint {
                            expanded.extend(paint.commands.iter().cloned());
                            canvas_paints.insert(node, paint);
                        }
                    }
                    continue;
                }
            }
            match &mut cmd {
                rustkit_layout::DisplayCommand::Image { url, .. }
                | rustkit_layout::DisplayCommand::BackgroundImage { url, .. }
                | rustkit_layout::DisplayCommand::MaskedColor { url, .. } => {
                    if let Some(abs) = self.resolve_resource_url_in(id, url) {
                        *url = abs.to_string();
                    }
                    self.cache_data_svg(url);
                }
                _ => {}
            }
            match &cmd {
                rustkit_layout::DisplayCommand::Image {
                    url,
                    dest_rect,
                    current_color,
                    ..
                } => {
                    if let Some(svg) = self.lctx.svg_cache.borrow().get(url) {
                        // The box's CSS color is what `currentColor`
                        // resolves to inside an inline <svg>; an <img>'s
                        // color is the initial black either way, so the
                        // raster lane is unaffected by passing it through.
                        append_svg_paint(&mut expanded, svg.render_with_color(
                            dest_rect.x,
                            dest_rect.y,
                            dest_rect.width,
                            dest_rect.height,
                            *current_color,
                        ));
                        continue;
                    }
                }
                rustkit_layout::DisplayCommand::BackgroundImage {
                    url,
                    rect,
                    size,
                    position,
                    offset,
                    repeat,
                } => {
                    if let Some(svg) = self.lctx.svg_cache.borrow().get(url) {
                        expanded.extend(svg_background_commands(svg, *rect, size, *position, *offset, *repeat));
                        continue;
                    }
                }
                // A vector mask is spliced like a vector background,
                // its paint recoloured to the masked colour with its
                // alpha kept (`mask-mode: alpha`). A raster mask stays
                // a `MaskedColor` for the renderer.
                rustkit_layout::DisplayCommand::MaskedColor {
                    color,
                    url,
                    rect,
                    size,
                    position,
                    offset,
                    repeat,
                } => {
                    if let Some(svg) = self.lctx.svg_cache.borrow().get(url) {
                        let mut cmds =
                            svg_background_commands(svg, *rect, size, *position, *offset, *repeat);
                        rustkit_layout::tint_mask_commands(&mut cmds, *color);
                        expanded.extend(cmds);
                        continue;
                    }
                }
                _ => {}
            }
            expanded.push(cmd);
        }
        drop(relocate);
        dl.commands = expanded.into();
        if let Some(v) = self.views.get_mut(&id) {
            v.canvas_paints = canvas_paints;
        }
    }

    /// LPF1: a relayout asked for by script writes that marked their elements for a new style
    /// and paint only (`written`, from the frame's `DirtySet`). As the pointer restyle does, it
    /// builds no more of the page than those elements, and, when their boxes come out as they were
    /// built last time but for what is painted, copies the paint onto the laid-out tree and paints
    /// it again: no full build and no layout. "As they were built last time" is the last full
    /// build kept before layout (`ViewLayout::script_unlaid`, patched here too): the document no
    /// longer has the old state to build. Anything else is a miss, named on the relayout line, and
    /// the full build that follows keeps its tree for the next frame.
    fn repaint_script_restyled(
        &mut self,
        id: EngineViewId,
        document: &Document,
        external_stylesheets: &[Stylesheet],
        size: (u32, u32),
        written: Vec<usize>,
    ) -> Result<bool, EngineError> {
        let miss = |why: &str| {
            debug!(?id, why, "Script restyle needs a full build");
            LAST_RESTYLE_MISS.with(|last| *last.borrow_mut() = format!("script: {why}"));
            Ok(false)
        };
        let Some(view) = self.views.get(&id) else {
            return Ok(false);
        };
        // The full build this relayout falls back to keeps its tree for the next one.
        view.lay.want_script_unlaid.set(true);
        let (Some(with), Some(_)) = (view.laid_with.as_ref(), view.layout.as_ref()) else {
            return miss("no layout");
        };
        if with.size != size {
            return miss("resized");
        }
        // C2X-ROOT-CLASS-PAINT: the sheets say these writes change only paint. With the root
        // element or body written (they have no box of their own to patch), the whole page is
        // built, compared with the kept tree, and its paint copied. #1825 R1: only against the
        // tree the published layout was built from; without one, the layout runs.
        if view.lay.script_roots_declared.replace(false) {
            let top = |raw: &usize| {
                document
                    .get_node(rustkit_dom::NodeId::new(*raw))
                    .is_some_and(|n| matches!(n.tag_name(), Some("html" | "body")))
            };
            if written.iter().any(top) {
                // The first such write in a document lays out; its build is kept
                // (`want_script_unlaid`, set above) for the next one. Keeping a tree from the
                // load on was a second box tree on every page with a `.dark .x { color }` rule
                // (#1825 R2 note).
                if view.lay.script_unlaid.borrow().is_none() || view.lay.script_unlaid_unpublished.get() {
                    return miss("no published kept tree for the whole-page paint");
                }
                return self.repaint_declared_paint(id, document, external_stylesheets);
            }
        }
        // A single background edit can be checked against the actual
        // published box, even before a second pre-layout tree exists.
        let mut unlaid = view.lay.script_unlaid.borrow_mut().take();
        if unlaid.is_none() && (written.len() != 1 || !background_patch::eligible(view)
            || document.has_shadow_roots() || view.lay.hidden_styles.wanted.get()
            || !view.lay.hidden_styles.svg_wanted.borrow().is_empty())
        {
            return miss("no kept tree");
        }
        // A forced read's tree is not the published one this path patches (TREE-REUSE step (1)).
        if view.lay.script_unlaid_unpublished.get() {
            *view.lay.script_unlaid.borrow_mut() = unlaid;
            return miss("the kept tree is a forced read's");
        }
        // The topmost written elements, and the elements above them: the build walks down those
        // and builds only what is under a root.
        // A miss before the patch below leaves the kept tree as it was: put it back, for a build
        // that splices into it (PR 3, `RUSTKIT_RETAINED_STYLES=boxes`). A full build replaces it.
        let RestylePlan { roots, path, pending } = match restyle_plan(document, &written) {
            Ok(plan) => plan,
            Err(why) => {
                *view.lay.script_unlaid.borrow_mut() = unlaid;
                return miss(why);
            }
        };
        let started = std::time::Instant::now();
        let (found, walked) = {
            let _build_time = time_stage(Stage::Build);
            RESTYLE_BUILD.with(|build| {
                *build.borrow_mut() = Some(RestyleBuild {
                    path,
                    roots: roots.iter().copied().collect(),
                    pending,
                    found: HashMap::new(),
                    dropped: Default::default(),
                    refused: None,
                    walked: 0,
                    reached: Default::default(),
                })
            });
            self.build_layout_for_view(id, document, external_stylesheets);
            let build = RESTYLE_BUILD.with(|build| build.borrow_mut().take());
            match build {
                Some(build) => (build.found, build.walked),
                None => (HashMap::new(), 0),
            }
        };
        // A build numbers its elements in the order it reaches them (`element_id`): the build of
        // a few elements numbers them from the start. They take the numbers the full build gave
        // them, which the laid-out boxes keep.
        let mut found = found;
        let baseline = unlaid.as_ref().unwrap_or_else(|| view.layout.as_deref().unwrap());
        // MM-STYLE-WRITE-NO-MOVE: one walk of each tree finds every root's box, not one walk per
        // root and use (200 writes on 11k boxes was 5 x 200 walks of the tree).
        let wanted: HashSet<usize> = roots.iter().copied().collect();
        let baseline_paths = box_paths(baseline, &wanted);
        for root in &roots {
            if let (Some(fresh), Some(path)) = (found.get_mut(root), baseline_paths.get(root)) {
                adopt_build_ids(fresh, box_at(baseline, path));
            }
        }
        // Each root as built now against its box as built last time, and its laid-out box.
        let Some(view) = self.views.get_mut(&id) else {
            return Ok(false);
        };
        let Some(mut laid) = view.layout.take() else {
            *view.lay.script_unlaid.borrow_mut() = unlaid;
            return miss("no layout");
        };
        let mut colors = Vec::new();
        let mut boxed = Vec::with_capacity(roots.len());
        let mut why = None;
        let laid_paths = box_paths(&laid, &wanted);
        let unlaid_paths = unlaid.as_ref().map(|tree| box_paths(tree, &wanted));
        for root in &roots {
            let Some(fresh) = found.get(root) else {
                why = Some("a written element was not reached".to_string());
                break;
            };
            let kept_box = match (&unlaid, &unlaid_paths) {
                (Some(tree), Some(paths)) => paths.get(root).map(|path| box_at(tree, path)),
                _ => laid_paths.get(root).map(|path| box_at(&laid, path)),
            };
            match (kept_box, fresh.node_id.is_some()) {
                // No box before or now (`display: none`): nothing is painted.
                (None, false) => continue,
                (None, true) | (Some(_), false) => {
                    why = Some("a box came or went".to_string());
                    break;
                }
                (Some(kept), true) => {
                    if let Some(needs) = script_restyle_needs_layout(kept, fresh) {
                        why = Some(needs);
                        break;
                    }
                    let old = laid_paths.get(root).map(|path| box_at(&laid, path));
                    let Some(old) = old.filter(|old| same_shape(old, fresh)) else {
                        why = Some("layout moved boxes".to_string());
                        break;
                    };
                    if background_patch::color_only(old, fresh) {
                        colors.push((*root, old.style.background_color, fresh.style.background_color));
                    }
                    boxed.push(*root);
                }
            }
        }
        if unlaid.is_none() && (why.is_some() || colors.len() != 1 || !background_patch::eligible(view)) {
            view.layout = Some(laid);
            return miss("no kept tree");
        }
        if let Some(why) = why {
            view.layout = Some(laid);
            *view.lay.script_unlaid.borrow_mut() = unlaid;
            // More than paint changed. A one-off miss sits out nothing: the full build that follows
            // keeps its tree, and the next paint-only write takes the short path again (LPF3: a
            // tile coming or going on the Mac's MotionMark cost 60 full-build relayouts and a
            // `no kept tree` miss after them). Misses in a row sit out 1, 2, 4, ... relayouts, up to
            // the cap and then at it, keeping no tree until the last of them, so a page whose
            // writes keep changing layout pays neither an attempt nor a kept copy every frame. A
            // miss is in a row when no hit (and no idle stretch or navigation) came since the last
            // one; relayouts the path refused between them do not end the run (R1).
            let cooldown = view
                .lay
                .script_last_cooldown
                .get()
                .map_or(0, |last| (last * 2).clamp(1, SCRIPT_RESTYLE_COOLDOWN));
            view.lay.script_last_cooldown.set(Some(cooldown));
            view.lay.script_cooldown.set(cooldown);
            // With the box tree kept (`boxes`), the full build after this miss keeps its tree for
            // the next relayout's splice whatever the cooldown: letting it go left that splice
            // `no kept tree`, a full build of the page (BOXES-DIFF).
            view.lay
                .want_script_unlaid
                .set(cooldown == 0 || retained_styles_mode().keeps_boxes());
            return miss(&why);
        }
        {
            let laid = Rc::make_mut(&mut laid);
            for root in &boxed {
                // Moved, not copied: `found` is done with after this (RESTYLE-CHECK-CLONES).
                let Some(fresh) = found.remove(root) else {
                    continue;
                };
                if let Some(path) = laid_paths.get(root) {
                    let laid = box_at_mut(laid, path);
                    copy_all_paint(laid, &fresh);
                    copy_transform_and_opacity(laid, &fresh);
                }
                // The roots are the topmost written elements: replacing one box moves no other.
                if let (Some(tree), Some(path)) = (unlaid.as_mut(), unlaid_paths.as_ref().and_then(|p| p.get(root))) {
                    *box_at_mut(tree, path) = fresh;
                }
            }
        }
        *view.lay.script_unlaid.borrow_mut() = unlaid;
        view.lay.script_last_cooldown.set(None);
        let patched = if colors.len() == boxed.len() {
            background_patch::patch(view, &colors)
        } else {
            None
        };
        let display_list = patched.unwrap_or_else(|| {
            laid.forget_hit_overflow();
            Arc::new(self.display_list_for(id, &laid, ListBuild::Script))
        });
        let view = self.views.get_mut(&id).ok_or(EngineError::ViewNotFound(id))?;
        view.layout = Some(laid);
        // Script reads of computed style answer from the restyled boxes.
        if let (Some(bindings), Some(layout)) = (view.live_bindings(), view.layout.as_ref()) {
            let _snapshot_time = time_stage(Stage::Snapshot);
            publish_geometry(bindings, layout, root_element_id(view), view.lay.clone());
        }
        view.display_list = Some(display_list);
        view.animation_list_behind = false;
        view.frame_generation += 1;
        view.lay.script_walked.set(Some(walked));
        if let Some(bindings) = self.views.get(&id).and_then(|v| v.live_bindings()) {
            bindings.set_forced_layout(self.forced_layout_for(id));
        }
        self.render(id)?;
        debug!(?id, roots = roots.len(), walked, ms = started.elapsed().as_secs_f64() * 1000.0, "Script restyle without layout");
        Ok(true)
    }

    /// C2X-ROOT-CLASS-PAINT: the script short path for writes the sheets say change only paint
    /// (`PAINT_DECLARED`: a class all of whose rules declare paint properties) on the root element
    /// or body. The whole page is built for its new styles; when every box of it differs from the
    /// kept tree (the published layout's build) in paint only, and the built tree has the laid-out
    /// tree's shape, every box's paint is copied onto the laid-out boxes and the view is painted
    /// without a layout. The tree
    /// as built is kept for the next script paint write, as a full build keeps it (its styles are
    /// the new ones). `false`: lay out in full.
    fn repaint_declared_paint(
        &mut self,
        id: EngineViewId,
        document: &Document,
        external_stylesheets: &[Stylesheet],
    ) -> Result<bool, EngineError> {
        let miss = |why: &str| {
            debug!(?id, why, "Declared paint restyle needs a full build");
            LAST_RESTYLE_MISS.with(|last| *last.borrow_mut() = format!("script: {why}"));
            Ok(false)
        };
        let Some(view) = self.views.get(&id) else {
            return Ok(false);
        };
        {
            let anims = view.lay.animations.borrow();
            if anims.running() || anims.svg_moving() {
                return miss("animations run");
            }
        }
        let started = std::time::Instant::now();
        let fresh = {
            let _build_time = time_stage(Stage::Build);
            self.build_layout_for_view(id, document, external_stylesheets)
        };
        let images = self.lctx.image_generation();
        let Some(view) = self.views.get_mut(&id) else {
            return Ok(false);
        };
        let kept = view.lay.script_unlaid.borrow_mut().take();
        view.lay.forced_splice_stamp.borrow_mut().take();
        let published = !view.lay.script_unlaid_unpublished.replace(false);
        // #1825 R1: the styles, not only the shape: every box of the new build may differ from the
        // tree the published layout was built from in paint only (what the LPF1 path compares).
        let Some(kept) = kept.filter(|_| published) else {
            return miss("no published kept tree");
        };
        let compare_started = std::time::Instant::now();
        let differs = declared_restyle_needs_layout(&kept, &fresh);
        let compare_ms = compare_started.elapsed().as_secs_f64() * 1000.0;
        crate::frame_stages::add_paint_compare(compare_ms);
        {
            fn boxes(b: &LayoutBox) -> usize {
                1 + b.children.iter().map(boxes).sum::<usize>()
            }
            let n = boxes(&kept);
            // Boxes and their styles only; text, images and the other heap parts are not counted.
            let bytes = n * (std::mem::size_of::<LayoutBox>() + std::mem::size_of::<ComputedStyle>());
            info!(?id, boxes = n, approx_mb = bytes as f64 / 1048576.0, compare_ms, "Declared paint compare");
        }
        // The kept tree is let go before anything else is built or kept (#1825 R1: two whole
        // trees alive at once on top of the laid-out one).
        drop(kept);
        if let Some(why) = differs {
            return miss(&format!("more than paint changed: {why}"));
        }
        let Some(mut laid) = view.layout.take() else {
            return miss("no layout");
        };
        if !same_shape(&laid, &fresh) {
            view.layout = Some(laid);
            return miss("layout moved boxes");
        }
        copy_all_paint(Rc::make_mut(&mut laid), &fresh);
        // Kept as `lay_out_document` keeps a build's tree: nothing animates (checked above).
        if view.lay.want_script_unlaid.get() {
            view.lay.script_unlaid_animated.set(false);
            view.lay.script_unlaid_generation.set(view.lay.animated.borrow().generation);
            view.lay.script_unlaid_images.set(images);
            *view.lay.script_unlaid.borrow_mut() = Some(fresh);
        }
        laid.forget_hit_overflow();
        let display_list = self.display_list_for(id, &laid, ListBuild::RootClass);
        let view = self.views.get_mut(&id).ok_or(EngineError::ViewNotFound(id))?;
        view.layout = Some(laid);
        if let (Some(bindings), Some(layout)) = (view.live_bindings(), view.layout.as_ref()) {
            let _snapshot_time = time_stage(Stage::Snapshot);
            publish_geometry(bindings, layout, root_element_id(view), view.lay.clone());
        }
        view.display_list = Some(Arc::new(display_list));
        view.animation_list_behind = false;
        view.frame_generation += 1;
        view.lay.script_walked.set(Some(0));
        if let Some(bindings) = self.views.get(&id).and_then(|v| v.live_bindings()) {
            bindings.set_forced_layout(self.forced_layout_for(id));
        }
        self.render(id)?;
        debug!(?id, ms = started.elapsed().as_secs_f64() * 1000.0, "Declared paint restyle without layout");
        Ok(true)
    }

    /// The short path of a pointer restyle: `true` when the view was
    /// repainted without a layout, `false` when it has to be laid out.
    ///
    /// Only the elements that gained or lost `:hover` or `:active` since
    /// the last layout, what is under them, and the later siblings a rule
    /// with a sibling combinator right of the pseudo-class reaches
    /// (`PointerCompound::reach`) can be styled differently (a sheet that
    /// reads the pseudo-class where the index cannot place it takes the
    /// full path). Those subtrees are built twice, with the chains the
    /// layout was built with and with the chains as they are now; nothing
    /// else of the page is built. When the
    /// two differ only in paint properties (`ComputedStyle::copy_paint_only`)
    /// layout would give every box the size and place it already has: the
    /// properties are copied onto the laid-out boxes, the display list is
    /// built from them and the view is painted.
    fn repaint_restyled(
        &mut self,
        id: EngineViewId,
        document: &Document,
        external_stylesheets: &[Stylesheet],
        size: (u32, u32),
    ) -> Result<bool, EngineError> {
        let miss = |why: &str| {
            debug!(?id, why, "Pointer restyle needs a layout");
            LAST_RESTYLE_MISS.with(|last| *last.borrow_mut() = why.to_string());
            Ok(false)
        };
        let Some(view) = self.views.get(&id) else {
            return Ok(false);
        };
        let (Some(with), Some(_)) = (view.laid_with.as_ref(), view.layout.as_ref()) else {
            return miss("no layout");
        };
        if with.size != size {
            return miss("resized");
        }
        // CH2.E22: the focus moved since the page was painted. The builds
        // below read it as it was and as it is (the control that has the
        // keys, the chain the focus pseudo-classes match), and the old and
        // the new focused control are built again: their caret is drawn
        // from the patched boxes (`copy_changed_paint`).
        let focus_before = Focused {
            control: with.focused,
            chain: with.focus_chain.clone(),
            visible: with.focus_visible,
        };
        let focus_now = Focused {
            control: view.lay.focused_node.get().map(|node| node.raw()),
            chain: view.lay.focus_chain.borrow().clone(),
            visible: view.lay.focus_visible.get(),
        };
        let index = view.lay.rule_reads.borrow();
        let Some(reads) = index.as_ref().map(|index| &index.reads) else {
            return miss("no rule index");
        };
        if reads.hover.anywhere || reads.active.anywhere {
            // LAT20: with the shape of the selector, so a hand-test log says
            // which form to place next.
            let shape = reads.hover.anywhere_shape.or(reads.active.anywhere_shape).unwrap_or("unplaced");
            return miss(&format!("a rule reads the pseudo-class where no compound shows it ({shape})"));
        }
        let focus_moved = focus_before != focus_now;
        if focus_moved && (reads.focus.anywhere || reads.focus_within.anywhere || reads.focus_visible.anywhere) {
            return miss("a rule reads a focus pseudo-class where no compound shows it");
        }
        let before = (with.hover.clone(), with.active.clone());
        let now = (view.lay.hover_chain.borrow().clone(), view.lay.active_chain.borrow().clone());
        // Of the elements in one chain only, the ones a compound with the
        // pseudo-class can match, each with how many later siblings a rule
        // can style from it: no rule sees the others change.
        let mut changed: Vec<(usize, usize)> = Self::in_one_chain(&before.0, &now.0)
            .into_iter()
            .flat_map(|raw| Self::pointer_changes(view, &reads.hover, raw))
            .collect();
        changed.extend(
            Self::in_one_chain(&before.1, &now.1)
                .into_iter()
                .flat_map(|raw| Self::pointer_changes(view, &reads.active, raw)),
        );
        if focus_moved {
            changed.extend(Self::focus_changes(
                view,
                reads,
                (&focus_before.chain, focus_before.visible),
                (&focus_now.chain, focus_now.visible),
            ));
            if focus_before.control != focus_now.control {
                changed.extend([focus_before.control, focus_now.control].into_iter().flatten().map(|raw| (raw, 0)));
            }
        }
        drop(index);
        changed.sort_unstable();
        changed.dedup_by(|later, kept| {
            let same = later.0 == kept.0;
            if same {
                kept.1 = kept.1.max(later.1);
            }
            same
        });
        if changed.is_empty() {
            // The pointer went and came back between two layouts (or the
            // focus moved where no rule sees it, and no control's caret).
            if let Some(with) = self.views.get_mut(&id).and_then(|view| view.laid_with.as_mut()) {
                (with.hover, with.active) = now;
                focus_now.store(with);
            }
            return Ok(true);
        }

        // The elements to build again: each changed element, and the later
        // siblings a rule with a sibling combinator right of the
        // pseudo-class can style from it (`.a:hover + .b`, S22).
        let mut restyled: Vec<usize> = Vec::with_capacity(changed.len());
        for (raw, reach) in &changed {
            restyled.push(*raw);
            if *reach == 0 {
                continue;
            }
            let Some(node) = document.get_node(rustkit_dom::NodeId::new(*raw)) else {
                return miss("a changed element left the document");
            };
            let mut left = *reach;
            let mut next = node.next_sibling();
            while let Some(sibling) = next.filter(|_| left > 0) {
                if sibling.is_element() {
                    restyled.push(sibling.id.raw());
                    left -= 1;
                }
                next = sibling.next_sibling();
            }
        }
        restyled.sort_unstable();
        restyled.dedup();

        // The topmost restyled elements, and the elements above them: the
        // build walks down those and builds only what is under a root.
        let body = document.body().map(|body| body.id.raw());
        let mut above: HashMap<usize, Vec<usize>> = HashMap::new();
        for raw in &restyled {
            let Some(node) = document.get_node(rustkit_dom::NodeId::new(*raw)) else {
                return miss("a changed element left the document");
            };
            let mut chain = Vec::new();
            let mut parent = node.parent();
            while let Some(p) = parent {
                chain.push(p.id.raw());
                parent = p.parent();
            }
            above.insert(*raw, chain);
        }
        let roots: Vec<usize> = restyled
            .iter()
            .copied()
            .filter(|raw| !above[raw].iter().any(|up| restyled.contains(up)))
            .collect();
        let mut path = std::collections::HashSet::new();
        for root in &roots {
            // The root element and body have no box of their own to patch.
            if !body.is_some_and(|body| above[root].contains(&body)) {
                return miss("the root element or body changed");
            }
            path.extend(above[root].iter().copied());
        }
        // Each element on the path, with how many of its children lead to a
        // root (or are one); `above[root]` runs from the root's parent up.
        let mut pending: HashMap<usize, usize> = HashMap::new();
        let mut steps = std::collections::HashSet::new();
        for root in &roots {
            let mut child = *root;
            for parent in &above[root] {
                if steps.insert((*parent, child)) {
                    *pending.entry(*parent).or_insert(0) += 1;
                }
                child = *parent;
            }
        }
        let started = std::time::Instant::now();
        let mut built = Vec::with_capacity(2);
        let mut walked = 0;
        for (chains, focus) in [(before, &focus_before), (now.clone(), &focus_now)] {
            let _build_time = time_stage(Stage::Build);
            if let Some(view) = self.views.get_mut(&id) {
                (*view.lay.hover_chain.borrow_mut(), *view.lay.active_chain.borrow_mut()) = chains;
                view.lay.focused_node.set(focus.control.map(rustkit_dom::NodeId::new));
                *view.lay.focus_chain.borrow_mut() = focus.chain.clone();
                view.lay.focus_visible.set(focus.visible);
            }
            // CH2.E19: the inline svgs' author paint follows the chains
            // (`button:hover svg path`): the map and the parsed icons of
            // this build's chains, kept by the pre-pass when unchanged.
            self.cache_svg_paint_styles(document, id, Some((size.0 as f32, size.1 as f32)));
            self.lctx.cache_inline_svgs(document, self.views.get(&id).map(|v| &*v.lay));
            RESTYLE_BUILD.with(|build| {
                *build.borrow_mut() = Some(RestyleBuild {
                    path: path.clone(),
                    roots: roots.iter().copied().collect(),
                    pending: pending.clone(),
                    found: HashMap::new(),
                    dropped: Default::default(),
                    refused: None,
                    walked: 0,
                    reached: Default::default(),
                })
            });
            self.build_layout_for_view(id, document, external_stylesheets);
            let build = RESTYLE_BUILD.with(|build| build.borrow_mut().take());
            walked += build.as_ref().map_or(0, |build| build.walked);
            built.push(build.map(|build| build.found).unwrap_or_default());
        }
        LAST_RESTYLE_WALKED.with(|last| last.set(walked));
        // The loop's last state is `now`: the chains are as they were.
        let (was, is) = (&built[0], &built[1]);
        for root in &roots {
            let (Some(was), Some(is)) = (was.get(root), is.get(root)) else {
                return miss("a changed element was not reached");
            };
            if pointer_restyle_needs_layout(was, is) {
                return miss(&restyle_needs_layout(was, is).unwrap_or_else(|| "style".to_string()));
            }
        }

        let Some(view) = self.views.get_mut(&id) else {
            return Ok(false);
        };
        let Some(mut laid) = view.layout.take() else {
            return Ok(false);
        };
        // A root with no box of its own in either build (`display: none`,
        // a sibling the reach took in) has nothing laid out to patch.
        let boxed: Vec<usize> = roots
            .iter()
            .copied()
            .filter(|root| is[root].node_id.is_some() || was[root].node_id.is_some())
            .collect();
        let placed = boxed
            .iter()
            .all(|root| box_of_node(&laid, *root).is_some_and(|laid| same_shape(laid, &is[root])));
        if !placed {
            view.layout = Some(laid);
            return miss("layout moved boxes");
        }
        for root in &boxed {
            if let Some(laid) = box_of_node_mut(Rc::make_mut(&mut laid), *root) {
                copy_changed_paint(laid, &was[root], &is[root]);
                copy_transform_and_opacity(laid, &is[root]);
            }
        }
        let patched = started.elapsed();
        laid.forget_hit_overflow();
        let display_list = self.display_list_for(id, &laid, ListBuild::Interaction);
        let listed = started.elapsed();
        let view = self.views.get_mut(&id).ok_or(EngineError::ViewNotFound(id))?;
        view.layout = Some(laid);
        if let Some(with) = view.laid_with.as_mut() {
            (with.hover, with.active) = now;
            focus_now.store(with);
        }
        // Script reads of computed style answer from the restyled boxes.
        if let (Some(bindings), Some(layout)) = (view.live_bindings(), view.layout.as_ref()) {
            let _snapshot_time = time_stage(Stage::Snapshot);
            publish_geometry(bindings, layout, root_element_id(view), view.lay.clone());
        }
        view.display_list = Some(Arc::new(display_list));
        view.animation_list_behind = false;
        view.frame_generation += 1;
        if let Some(bindings) = self.views.get(&id).and_then(|v| v.live_bindings()) {
            bindings.set_forced_layout(self.forced_layout_for(id));
        }
        let snapshot = started.elapsed();
        self.render(id)?;
        let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
        let split = [
            ms(patched),
            ms(listed - patched),
            ms(snapshot - listed),
            ms(started.elapsed() - snapshot),
        ];
        debug!(
            ?id,
            builds_ms = split[0],
            display_list_ms = split[1],
            snapshot_ms = split[2],
            render_ms = split[3],
            "Pointer restyle without layout"
        );
        LAST_RESTYLE_SPLIT.with(|last| last.set(split));
        Ok(true)
    }


    /// Build a layout tree FOR A SPECIFIC VIEW.
    ///
    /// Owns the `building` scoping so no caller can
    /// forget it: without them the view-agnostic recursive builder cannot
    /// find live edit state and SILENTLY falls back to the frozen DOM
    /// attribute — typed text vanishes with no error. Every layout build
    /// goes through here.
    fn build_layout_for_view(
        &self,
        id: EngineViewId,
        document: &Document,
        external_stylesheets: &[Stylesheet],
    ) -> LayoutBox {
        self.lctx.with_building(self.build_view(id), || {
            self.lctx.build_layout_from_document(
                document,
                external_stylesheets,
                self.config.javascript_enabled,
            )
        })
    }

    /// What a build of view `id` reads of it, as it is now.
    /// A frame of the view's transitions (css-transitions-1 §3): lay the
    /// view out at the animation clock unless this turn already did, fire
    /// the transition events the builds queued (cancelling first those of
    /// elements no longer in the document), and lay out again for what
    /// their listeners wrote. Returns whether the view was laid out.
    fn settle_animations(&mut self, id: EngineViewId) -> Result<bool, EngineError> {
        let Some(view) = self.views.get(&id) else {
            return Ok(false);
        };
        let needs_frame = {
            let anims = view.lay.animations.borrow();
            anims.active() && anims.last_build_clock != Some(anims.clock_ms)
        };
        let mut laid = false;
        // LAT2: a frame that moves only paint keeps the laid-out boxes.
        if needs_frame && !self.paint_animation_frame(id)? {
            self.relayout_for(id, RelayoutCause::Animation)?;
            laid = true;
        }
        let Some(view) = self.views.get(&id) else {
            return Ok(laid);
        };
        let (events, unsupported) = {
            let document = view.document.clone();
            let mut anims = view.lay.animations.borrow_mut();
            anims.prune(|raw| {
                document
                    .as_ref()
                    .is_some_and(|document| Self::node_connected(document, raw))
            });
            (anims.take_events(), anims.take_unsupported())
        };
        // A `transition` naming a property the engine does not run is a
        // gap the Inspector lists (`CSSTransition.<property>`).
        for property in unsupported {
            view.inspector.unsupported_api("CSSTransition", &property, 1, None);
        }
        if events.is_empty() {
            return Ok(laid);
        }
        let Some(bindings) = view.live_bindings() else {
            return Ok(laid);
        };
        for event in &events {
            // A pseudo-element's events go to its element (CH2.E16).
            let (node, pseudo) = animations::split_key(event.node);
            let fired = if event.kind.starts_with("animation") {
                bindings.fire_animation_event(node, pseudo, event.kind, &event.name, event.elapsed_s)
            } else {
                bindings.fire_transition_event(node, pseudo, event.kind, &event.property, event.elapsed_s)
            };
            if let Err(e) = fired {
                debug!(?id, error = %e, kind = event.kind, "animation event failed");
            }
        }
        inspector_glue::drain_errors(bindings, &view.inspector, "timers");
        laid |= self.flush_script_dom_writes(id, Some(RelayoutCause::Animation))?;
        Ok(laid)
    }

    /// LAT2: one frame of the view's animations, transitions and Web
    /// Animations without a build or a layout. The animated elements are
    /// restyled from the style they cascaded to at the last build
    /// (`LayoutCtx::animation_frame`); when every value that moved is
    /// paint (`animations::is_paint_prop`), the new values are copied onto
    /// the laid-out boxes (and `color` onto the text runs that inherit
    /// it), the display list is built from them and the view is painted.
    /// `false` when the frame needs a relayout: a layout property moved,
    /// an element has no captured style, the boxes do not show the last
    /// frame, or anything else is pending for the view.
    fn paint_animation_frame(&mut self, id: EngineViewId) -> Result<bool, EngineError> {
        let miss = |why: &str| {
            debug!(?id, why, "Animation frame needs a layout");
            LAST_ANIMATION_MISS.with(|last| *last.borrow_mut() = why.to_string());
            Ok(false)
        };
        let Some(view) = self.views.get(&id) else {
            return Ok(false);
        };
        let (Some(with), Some(_), Some(_), Some(document)) =
            (view.laid_with.as_ref(), view.layout.as_ref(), view.display_list.as_ref(), view.document.clone())
        else {
            return miss("no layout");
        };
        if !view.relayout_pending.is_empty() || view.pending_dirty.is_some() || view.pointer_restyle {
            return miss("a relayout is pending");
        }
        // A2.2: an svg paint transition re-rasterises its svg, which only a
        // build does (no frame change carries an svg's raster yet).
        if view.lay.animations.borrow().svg_moving() {
            return miss("an svg paint transition runs");
        }
        let size = match view.headless_bounds {
            Some(b) => (b.width, b.height),
            None => match self.presenter.as_mut().map(|p| p.host_bounds(view.viewhost_id)) {
                Some(Ok(b)) => (b.width, b.height),
                _ => return miss("no bounds"),
            },
        };
        let view = &self.views[&id];
        if with.size != size {
            return miss("resized");
        }
        let started = std::time::Instant::now();
        let mut out_of_view = false;
        let changes = match self.lctx.animation_frame(self.build_view(id)) {
            Ok(changes) => changes,
            Err(why) => return miss(&why),
        };
        if !changes.is_empty() {
            let by_node: HashMap<usize, &layout_ctx::FrameChange> =
                changes.iter().map(|c| (c.node, c)).collect();
            let layout = view.layout.as_ref().expect("checked above");
            if let Err(why) = check_frame_over(layout, &document, &changes, &by_node) {
                return miss(&why);
            }
            // A parent paints its child frame's list directly into its own list.
            let top_level = !self.is_frame_view(id);
            let view = self.views.get_mut(&id).ok_or(EngineError::ViewNotFound(id))?;
            let Some(mut laid) = view.layout.take() else {
                return Ok(false);
            };
            // IDLE-RELAYOUT F1: where the changed boxes painted last frame
            // and where they paint now; out of view both times, nothing
            // on screen changes.
            let viewport = (view.scroll_offset.0, view.scroll_offset.1, size.0 as f32, size.1 as f32);
            let was_out = top_level && frame_out_of_view(&laid, &by_node, viewport);
            apply_animation_frame(Rc::make_mut(&mut laid), &by_node);
            // A frame can move a box (a transform) with no layout.
            laid.forget_hit_overflow();
            apply_pseudo_frame(&view.lay, &changes);
            // Colour and opacity alone cannot move the bounds.
            let moves = changes.iter().any(|change| change.props.iter().any(|(index, _, _)| {
                matches!(animations::prop_name(*index), "transform" | "translate" | "rotate" | "scale")
            }));
            out_of_view = was_out && (!moves || frame_out_of_view(&laid, &by_node, viewport));
            if out_of_view {
                view.layout = Some(laid);
                view.animation_list_behind = true;
            } else {
                let display_list = self.display_list_for(id, &laid, ListBuild::Animation);
                let view = self.views.get_mut(&id).ok_or(EngineError::ViewNotFound(id))?;
                view.layout = Some(laid);
                view.display_list = Some(Arc::new(display_list));
                view.animation_list_behind = false;
                // The images a frame paints are the ones laid out.
                let planned = view.images_planned_for == view.frame_generation;
                view.frame_generation += 1;
                if planned {
                    view.images_planned_for = view.frame_generation;
                }
            }
        }
        let view = self.views.get_mut(&id).ok_or(EngineError::ViewNotFound(id))?;
        // Script reads of computed style and `getAnimations()` answer from
        // the frame.
        // LAT8: a frame that changed nothing keeps the geometry and styles
        // script already read (the animations' state is still renewed).
        if let (Some(bindings), Some(layout)) = (view.live_bindings(), view.layout.as_ref()) {
            if changes.is_empty() {
                publish_animations(bindings, &view.lay);
            } else {
                publish_geometry(bindings, layout, root_element_id(view), view.lay.clone());
            }
        }
        if !changes.is_empty() {
            if let Some(bindings) = self.views.get(&id).and_then(|v| v.live_bindings()) {
                bindings.set_forced_layout(self.forced_layout_for(id));
            }
        }
        // The frame's own cost: restyle, patch, display list. The commit
        // below is the presenter's (on the window thread in the app).
        let took_ms = started.elapsed().as_secs_f64() * 1000.0;
        if !changes.is_empty() && !out_of_view {
            self.render(id)?;
        }
        if let Some(view) = self.views.get_mut(&id) {
            let stats = &mut view.relayout_stats;
            // Consume the presample-painted mark on the first empty-change post-rAF
            // flush for this exact view so hidden/detached WAAPI writes do not
            // double-count the frame presampling already painted.
            let already_counted_presample =
                changes.is_empty() && PRESAMPLED_PAINTED.with(|s| s.borrow_mut().remove(&id));
            if !already_counted_presample {
                stats.layouts_skipped = stats.layouts_skipped.saturating_add(1);
                stats.animation_frames_painted = stats.animation_frames_painted.saturating_add(1);
            }
            stats.animation_paint_ms += took_ms;
        }
        debug!(?id, elements = changes.len(), took_ms, "Animation frame painted without layout");
        Ok(true)
    }

    /// Whether the node of raw id `raw` is in `document`'s tree.
    fn node_connected(document: &Document, raw: usize) -> bool {
        let Some(mut node) = document.get_node(rustkit_dom::NodeId::new(raw)) else {
            return false;
        };
        loop {
            match node.parent() {
                Some(parent) => node = parent,
                None => return matches!(node.node_type, NodeType::Document),
            }
        }
    }

    fn build_view(&self, id: EngineViewId) -> layout_ctx::BuildView {
        let view = self.views.get(&id);
        if let Some(view) = view {
            view.lay.animations.borrow_mut().disabled = self.config.disable_animations;
        }
        layout_ctx::BuildView {
            id,
            lay: view.map(|v| v.lay.clone()),
            url: view.and_then(|v| v.url.clone()),
            base_url: view.and_then(|v| v.base_url()),
            viewport: self.view_viewport(id),
            dpr: self.config.device_pixel_ratio,
            focus: view.and_then(|v| v.lay.focused_node.get()),
            external_sheets: view.map(|v| v.external_stylesheets.clone()).unwrap_or_default(),
            external_sheet_owners: view.map(|v| v.external_sheet_owners.clone()).unwrap_or_default(),
        }
    }

    /// Drop rules, layer statements and keyframes outside the viewport's
    /// media conditions. Without a viewport, keep only unconditional ones.
    fn keep_rules_for_viewport(stylesheets: &mut [Stylesheet], viewport: Option<(f32, f32)>) {
        for sheet in stylesheets.iter_mut() {
            // Both running animations and static captures use the last
            // applicable definition of a name. Preserve their source order.
            sheet.keyframes.retain(|frames| {
                frames.media.is_empty()
                    || viewport.is_some_and(|(w, h)| {
                        frames.media.iter().all(|m| rustkit_css::media_query_list_matches(m, w, h))
                    })
            });
            // A layer named inside an `@media` block that doesn't apply is
            // not declared, so its statement goes too. A statement's position
            // counts the rules before it, so re-count over the rules kept.
            if !sheet.layer_statements.is_empty() {
                let mut kept_before = Vec::with_capacity(sheet.rules.len() + 1);
                let mut kept = 0usize;
                for rule in &sheet.rules {
                    kept_before.push(kept);
                    if rule.media.is_empty()
                        || viewport.is_some_and(|(w, h)| rule.applies_at(w, h))
                    {
                        kept += 1;
                    }
                }
                kept_before.push(kept);
                sheet.layer_statements.retain_mut(|s| {
                    s.position = kept_before[s.position.min(kept_before.len() - 1)];
                    s.media.is_empty() || viewport.is_some_and(|(w, h)| s.applies_at(w, h))
                });
            }
            sheet.rules.retain(|rule| {
                rule.media.is_empty()
                    || viewport.is_some_and(|(w, h)| rule.applies_at(w, h))
            });
        }
    }

}



impl Engine {

    /// Stop the in-flight navigation for a view.
    ///
    /// Returns `true` if the view exists. Safe and idempotent when nothing is
    /// loading: stopping an idle view cancels nothing and only drops the
    /// image decodes it has out. A load in progress is cancelled through
    /// the view's [`NavCanceller`], as the window thread does from M4.
    ///
    /// WHAT THIS DOES AND DOES NOT DO, because the distinction is the whole
    /// honesty of the feature:
    ///  - DOES: guarantee the engine will not apply the result of the
    ///    abandoned load. No document swap, no layout, no paint, no
    ///    NavigationCompleted event, no history entry.
    ///  - DOES NOT: abort the underlying socket. `rustkit-net`'s `fetch` has
    ///    no cancellation surface today, so the request completes in the
    ///    background and its bytes are dropped. That is a separate unit
    ///    (thread a cancel token through the loader) and is NOT claimed here.
    ///
    /// This is deliberately NOT the `DownloadManager` cancel path in
    /// rustkit-net — that one cancels FILE DOWNLOADS and has nothing to do
    /// with page loads. Conflating them was the first wrong turn on this unit.
    /// After a Stop (LAT15 R1): the document left on screen reads
    /// `complete`, as Chrome's does, once its interrupt word is lowered.
    pub(crate) fn settle_ready_state(&self, id: EngineViewId) {
        settle_ready_state(self.views.get(&id).and_then(|view| view.live_bindings()));
    }

    pub fn stop(&mut self, id: EngineViewId) -> bool {
        match self.views.get_mut(&id) {
            Some(view) => {
                // A submission that was waiting for its navigation is abandoned with the rest.
                view.armed_post.borrow_mut().take();
                // A load in progress is cancelled: its running script is
                // interrupted and none of its later scripts or subresources
                // reach the document (M3b).
                if view.control.loading_nav() != 0 {
                    NavCanceller::new(view.control.clone(), view.nav_signal.clone())
                        .cancel_nav(view.nav_id);
                }
                // A yielded load parked on this view: its queued scripts are
                // dropped and `load` never fires (#727 R1 H2).
                if let Some(nav_id) = view.load_tail.take() {
                    if view.nav_id == nav_id {
                        view.live_inserted.abandon();
                    }
                    view.control.end_load(nav_id);
                }
                // Decodes out for this document are dropped either way (D1).
                view.decode_epoch = view.decode_epoch.wrapping_add(1);
                // So are the scripts it inserted that have not run, as a
                // browser's Stop cancels the fetches still out: none of them
                // runs or hears an event afterwards.
                view.live_inserted.abandon();
                if let Some(bindings) = view.live_bindings() {
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| bindings.take_inserted_scripts()));
                }
                self.lctx.image_manager.begin_navigation(id.0, view.decode_epoch);
                // Only a load that was actually in flight has anything to
                // report: the state machine must leave Provisional/Committed
                // (or `is_loading` stays true until the next start), and UI
                // listeners must not see "stopped" spam from a Stop mash on
                // an idle view.
                if view.navigation.is_loading() {
                    info!(?id, "Navigation stopped");
                    view.inspector.emit_with(|inspector| InspectorEvent::LoadEndedEarly {
                        url: view.url.as_ref().map(|u| inspector.url(u)),
                        reason: EndReason::NavigatedAway,
                        detail: "stopped".into(),
                    });
                    let _ = view.navigation.fail_navigation("stopped".to_string());
                    let _ = self.event_tx.send(EngineEvent::NavigationFailed {
                        view_id: id,
                        url: view.url.clone().unwrap_or_else(|| {
                            Url::parse("about:blank").expect("about:blank parses")
                        }),
                        error: "stopped".to_string(),
                    });
                } else {
                    trace!(
                        ?id,
                        "Stop on an idle view: decodes dropped, nothing to cancel"
                    );
                }
                true
            }
            None => false,
        }
    }

    /// A handle that cancels this view's navigations from any thread
    /// (threads plan M3b): the window thread's Stop and a new navigation
    /// requested while the page thread is still loading the last one.
    pub fn nav_canceller(&self, id: EngineViewId) -> Option<NavCanceller> {
        let view = self.views.get(&id)?;
        Some(NavCanceller::new(
            view.control.clone(),
            view.nav_signal.clone(),
        ))
    }

    /// The view's control block. A [`PageHandle`] holds one so a later
    /// content thread can cancel and interrupt without owning the engine.
    pub fn view_control(&self, id: EngineViewId) -> Option<Arc<rustkit_js::ViewControl>> {
        self.views.get(&id).map(|view| Arc::clone(&view.control))
    }

    /// Whether a yielded load is parked on the view: it has returned to
    /// the event loop, and a live turn will fire its `load`. A Stop then
    /// goes to [`Engine::stop`].
    pub fn load_tail_open(&self, id: EngineViewId) -> bool {
        self.views.get(&id).is_some_and(|view| view.load_tail.is_some())
    }

    /// The view's newest navigation id; 0 before its first navigation.
    pub fn nav_id(&self, id: EngineViewId) -> Option<u64> {
        self.views.get(&id).map(|view| view.nav_id)
    }

    /// Cancel navigation `nav_id` of the view and every earlier one, as
    /// [`NavCanceller::cancel_nav`] does from another thread. Whether a
    /// load in progress was cancelled.
    pub fn cancel_nav(&self, id: EngineViewId, nav_id: u64) -> bool {
        self.nav_canceller(id)
            .is_some_and(|canceller| canceller.cancel_nav(nav_id))
    }

    /// Start the view's next navigation: a new `nav_id`, which cancels a
    /// load of an earlier one still marked in progress (its future was
    /// dropped), and a new decode epoch.
    fn begin_nav(&mut self, id: EngineViewId) -> Result<NavWatch, EngineError> {
        let nav_id = self.nav_seq.fetch_add(1, Ordering::AcqRel) + 1;
        self.begin_nav_as(id, nav_id)
    }

    /// Install navigation `nav_id` when it is still the newest one on
    /// [`Engine::nav_seq`]. A stale id does not cancel the navigation that
    /// replaced it and does not become the view's id.
    fn begin_nav_as(&mut self, id: EngineViewId, nav_id: u64) -> Result<NavWatch, EngineError> {
        let view = self
            .views
            .get_mut(&id)
            .ok_or(EngineError::ViewNotFound(id))?;
        let canceller = NavCanceller::new(view.control.clone(), view.nav_signal.clone());
        let newest = self.nav_seq.load(Ordering::Acquire);
        // `newest > nav_id` means a later navigation was already allocated.
        // A preset id that is still the newest, or ahead of the counter,
        // becomes the view's id and pulls the counter forward.
        let stale = nav_id == 0 || nav_id < view.nav_id || newest > nav_id;
        if stale {
            return Ok(NavWatch { canceller, nav_id });
        }
        self.nav_seq.fetch_max(nav_id, Ordering::AcqRel);
        canceller.cancel_nav(view.control.loading_nav());
        view.nav_id = nav_id;
        view.navs_begun += 1;
        // The Inspector's outline names a node of the document going away;
        // node ids do not survive a navigation (#785 R1).
        view.devtools_highlight = None;
        view.control.begin_nav(view.nav_id);
        view.decode_epoch = view.decode_epoch.wrapping_add(1);
        self.lctx.image_manager.begin_navigation(id.0, view.decode_epoch);
        Ok(NavWatch {
            canceller,
            nav_id: view.nav_id,
        })
    }

    /// The page thread has seen that navigation `nav_id`'s load was
    /// cancelled: no more of its script runs (the live loop included), its
    /// decodes still out are dropped, and the navigation fails as
    /// "cancelled" if Stop has not already failed it. Nothing for a load
    /// superseded by a newer navigation, which owns the view now.
    fn load_cancelled(&mut self, id: EngineViewId, nav_id: u64) {
        let _turn = rustkit_js::DiagTurn::enter("navigation-teardown");
        rustkit_js::set_diag_nav(nav_id);
        // The stylesheet links the stopped load held, so the live loop does
        // not request them as links a script inserted (CH2.E20): a cancel
        // drops the load's fetches, and a sheet that lands after Stop must
        // not restyle the page or start its images.
        let held_links = self
            .views
            .get(&id)
            .and_then(|v| v.document.as_ref().map(|d| (v, d)))
            .map(|(v, d)| self.discover_external_stylesheets(d.as_ref(), v.base_url().as_ref()))
            .unwrap_or_default();
        let Some(view) = self.views.get_mut(&id) else {
            return;
        };
        if view.nav_id != nav_id || !view.control.nav_cancelled(nav_id) {
            return;
        }
        view.sheet_urls_seen.extend(held_links);
        // Before the commit the word is the shown page's, whose script
        // keeps running: the cancel is of the load, not of that page.
        let committed = view.control.nav_committed(nav_id);
        console_log::doc("navigation-teardown", &format!("committed={committed}"));
        if committed {
            view.control.stop_cancelled();
        }
        // The document this load committed stays on screen. It read
        // `loading` from the commit (LAT15); stopped, it reads `complete`.
        if committed {
            settle_ready_state(view.live_bindings());
        }
        // A cancel during a render-blocking sheet (or before the first
        // layout) leaves the committed document never laid out: lay it out
        // as it is, unstyled as Chrome shows a stopped one, so the frame and
        // hit-testing are not the previous page's.
        let unlaid = committed && std::mem::take(&mut view.initial_layout_deferred);
        view.decode_epoch = view.decode_epoch.wrapping_add(1);
        self.lctx.image_manager.begin_navigation(id.0, view.decode_epoch);
        if view.navigation.is_loading() {
            info!(?id, nav_id, "Navigation cancelled");
            view.inspector
                .emit_with(|inspector| InspectorEvent::LoadEndedEarly {
                    url: view.url.as_ref().map(|u| inspector.url(u)),
                    reason: EndReason::NavigatedAway,
                    detail: "cancelled".into(),
                });
            let _ = view.navigation.fail_navigation("cancelled".to_string());
            let _ = self.event_tx.send(EngineEvent::NavigationFailed {
                view_id: id,
                url: view
                    .url
                    .clone()
                    .unwrap_or_else(|| Url::parse("about:blank").expect("about:blank parses")),
                error: "cancelled".to_string(),
            });
        }
        if unlaid {
            if let Err(e) = self.relayout_for(id, RelayoutCause::InitialLoad) {
                warn!(?e, "Failed to lay out a cancelled load's document");
            }
        }
    }

    /// Has this navigation been superseded by a newer one, or cancelled
    /// (Stop, [`NavCanceller`])?
    ///
    /// A view that vanished mid-load counts as superseded — the alternative is
    /// writing into a view that no longer exists.
    fn nav_superseded(&self, id: EngineViewId, nav_id: u64) -> bool {
        match self.views.get(&id) {
            Some(view) => view.nav_id != nav_id || view.control.nav_cancelled(nav_id),
            None => true,
        }
    }

    /// The decode epoch an image decode started now belongs to. A decode
    /// that comes back after the view's epoch moved on (a newer load, Stop,
    /// a cancel) is dropped by the image manager.
    fn decode_nav(&self, id: EngineViewId) -> rustkit_image::DecodeNav {
        rustkit_image::DecodeNav {
            view: id.0,
            nav_id: self.views.get(&id).map_or(0, |view| view.decode_epoch),
        }
    }

    /// Go back one entry in the view's session history and load it.
    ///
    /// Returns `Ok(false)` when there is nowhere to go — pressing Back on the
    /// first page is a no-op, not an error. The cursor moves FIRST, then the
    /// landed-on entry is loaded as a REPLACE against itself, so the traversal
    /// neither pushes a duplicate nor truncates the forward stack the user is
    /// walking, and the entry's pushState state survives.
    ///
    /// This is the capability the hybrid shell rents from Chromium as
    /// `evaluate_script("history.back()")`. Here it is ours: SessionHistory
    /// cursor + our own loader, no JavaScript, no WebView2.
    pub async fn go_back(&mut self, id: EngineViewId) -> Result<bool, EngineError> {
        let target = {
            let view = self.views.get_mut(&id).ok_or(EngineError::ViewNotFound(id))?;
            view.navigation.go_back().cloned()
        };
        match target {
            Some(url) => {
                self.load_url_with_disposition(id, url, true, false, None, None)
                    .await?;
                Ok(true)
            }
            None => Ok(false),
        }
    }

    /// Go forward one entry. Mirror of [`Engine::go_back`] in every respect.
    pub async fn go_forward(&mut self, id: EngineViewId) -> Result<bool, EngineError> {
        let target = {
            let view = self.views.get_mut(&id).ok_or(EngineError::ViewNotFound(id))?;
            view.navigation.go_forward().cloned()
        };
        match target {
            Some(url) => {
                self.load_url_with_disposition(id, url, true, false, None, None)
                    .await?;
                Ok(true)
            }
            None => Ok(false),
        }
    }

    /// Re-load the current history entry. `Ok(false)` if the view has never
    /// finished a navigation (nothing to reload). A reload is a REPLACE — it
    /// must not push a duplicate of the page onto its own back stack.
    pub async fn reload(&mut self, id: EngineViewId) -> Result<bool, EngineError> {
        let target = {
            let view = self.views.get(&id).ok_or(EngineError::ViewNotFound(id))?;
            view.navigation.current_url().cloned()
        };
        match target {
            Some(url) => {
                self.load_url_with_disposition(id, url, true, false, None, None)
                    .await?;
                Ok(true)
            }
            None => Ok(false),
        }
    }

    /// Test hook: start a navigation and return its id, exactly as
    /// `load_url` does before its first await; the load stays in progress.
    ///
    /// Exists so the stop CONTRACT can be tested without standing up a network
    /// fetch. Kept `cfg(test)` so it cannot become a production back door.
    #[cfg(test)]
    fn bump_nav_generation_for_test(&mut self, id: EngineViewId) -> u64 {
        self.begin_nav(id).expect("view exists").nav_id
    }

    /// Whether a `<style>` or `<link>` found in the tree is one the page
    /// has. With scripting on, the contents of `<noscript>` are text (HTML
    /// 13.2.6.4.4, 13.2.6.4.7) and so hold no sheet; our parser builds the
    /// elements regardless, so the collectors leave them out here. Google's
    /// results page hides everything from such a sheet.
    fn sheet_element_counts(&self, element: &Rc<Node>) -> bool {
        sheet_element_counts(self.config.javascript_enabled, element)
    }

    /// The document's `<style>` sheets for `view` (see the ctx's).
    fn inline_sheets(&self, document: &Document, view: Option<EngineViewId>) -> Vec<Rc<Stylesheet>> {
        let lay = view.and_then(|id| self.views.get(&id)).map(|v| &*v.lay);
        self.lctx
            .inline_sheets(document, lay, self.config.javascript_enabled)
            .into_iter()
            .map(|(_, sheet)| sheet)
            .collect()
    }

    /// The document's `<style>` sheets, as copies a test may change. The
    /// engine itself goes through `inline_sheets`.
    #[cfg(test)]
    fn extract_stylesheets(&self, document: &Document) -> Vec<Stylesheet> {
        self.inline_sheets(document, self.lctx.building_id())
            .into_iter()
            .map(Rc::unwrap_or_clone)
            .collect()
    }

}

impl layout_ctx::LayoutCtx {
    /// The parsed sheet of each `<style>` element the document has, with
    /// the element, in tree order, less those script disabled. Parsing is a
    /// function of the text alone (no base URL; a `media` attribute is
    /// folded into the text by `style_sheet_text`), so a sheet whose
    /// text `view`'s cache has seen is taken from it instead of parsed
    /// again (`RUSTKIT_SHEET_CACHE`). A cached sheet is shared with the
    /// cache: callers that change it take a copy (`Rc::unwrap_or_clone`).
    fn inline_sheets(
        &self,
        document: &Document,
        lay: Option<&layout_ctx::ViewLayout>,
        javascript_enabled: bool,
    ) -> Vec<(NodeId, Rc<Stylesheet>)> {
        let mut texts = Vec::new();
        for style_el in document.get_elements_by_tag_name("style") {
            if !sheet_element_counts(javascript_enabled, &style_el) || !style_el.has_css_type() {
                continue;
            }
            // `sheet.disabled = true` from script (CH2.E17).
            if document.sheet_waits_for_parser(style_el.id) || document.style_sheet_disabled(&style_el) {
                continue;
            }
            let css_text = rustkit_dom::style_element_text(&style_el);
            if !css_text.is_empty() {
                texts.push((style_el.id, style_sheet_text(&style_el, css_text)));
            }
        }

        if !sheet_cache_enabled() {
            return texts
                .iter()
                .filter_map(|(owner, text)| parse_style_sheet(text).map(|sheet| (*owner, Rc::new(sheet))))
                .collect();
        }
        let lookup = |cache: &mut SheetCache| {
            let sheets = texts
                .into_iter()
                .filter_map(|(owner, text)| cache.get_or_parse(text).map(|sheet| (owner, sheet)))
                .collect();
            cache.end_lookup();
            sheets
        };
        match lay {
            Some(lay) => lookup(&mut lay.sheet_cache.borrow_mut()),
            None => ADHOC_SHEET_CACHE.with(|cache| lookup(&mut cache.borrow_mut())),
        }
    }

    /// The `<style>` sheets the building view's sheet cache (or the ad-hoc
    /// one) parsed since the last build asked.
    fn take_sheets_parsed(&self) -> usize {
        self.with_building_lay(|lay| lay.sheet_cache.borrow_mut().take_parsed())
            .unwrap_or_else(|| ADHOC_SHEET_CACHE.with(|cache| cache.borrow_mut().take_parsed()))
    }
}

/// The CSS text a `<style>` element contributes: `css_text`, inside
/// `@media <list> { ... }` when the element has a `media` attribute
/// (HTML 4.2.6: the sheet applies only where the list matches). The list is
/// serialized first, so a query Chrome rejects (`foo bar`) becomes
/// `not all` and matches nothing; an empty list applies everywhere. The
/// engine has no `@import`, so wrapping the text changes nothing else, and
/// the wrapped rules carry the list as their outermost `@media` condition,
/// which the cascade re-evaluates on every resize.
pub(crate) fn style_sheet_text(element: &Node, css_text: String) -> String {
    let media = match &element.node_type {
        NodeType::Element { attributes, .. } => attributes.get("media"),
        _ => None,
    };
    let list = media.map(|m| rustkit_css::media_query_list_serialize(m)).unwrap_or_default();
    if list.is_empty() {
        css_text
    } else {
        let css_text = drop_brace_broken_statements(&css_text);
        format!("@media {list} {{\n{css_text}\n}}")
    }
}

/// `css_text` less each top-level statement whose prelude holds a stray
/// `}`. At the top level of a sheet that `}` is part of the statement's
/// prelude, which then fails, so dropping the statement changes nothing
/// there (CSS Syntax 3 "consume a qualified rule" / "consume an at-rule";
/// Chromium drops it). Inside `@media <list> { ... }` the same `}` would
/// close the wrapper and every rule after it would apply wherever the list
/// does not match, so [`style_sheet_text`] drops the statement before
/// wrapping. A qualified rule runs to the end of its `{}` block, an at-rule
/// to its `;` or block; comments, strings, escapes and `()`/`[]` blocks are
/// skipped, as the tokenizer does. Only ASCII bytes are compared, so every
/// cut is on a char boundary.
fn drop_brace_broken_statements(css_text: &str) -> std::borrow::Cow<'_, str> {
    let b = css_text.as_bytes();
    let mut cuts: Vec<(usize, usize)> = Vec::new();
    let mut closers: Vec<u8> = Vec::new();
    // The current top-level statement: where it starts, whether it is an
    // at-rule, and whether its prelude met a stray `}`.
    let mut start: Option<usize> = None;
    let mut at_rule = false;
    let mut broken = false;
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == b'/' && b.get(i + 1) == Some(&b'*') {
            i = css_text[i + 2..].find("*/").map_or(b.len(), |n| i + 2 + n + 2);
            continue;
        }
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if closers.is_empty() && start.is_none() {
            start = Some(i);
            at_rule = c == b'@';
            broken = false;
        }
        let mut end = None;
        match c {
            b'\\' => {
                i += 2;
                continue;
            }
            b'"' | b'\'' => {
                i += 1;
                while i < b.len() && b[i] != c && b[i] != b'\n' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                i += 1;
                continue;
            }
            b'{' => closers.push(b'}'),
            b'(' => closers.push(b')'),
            b'[' => closers.push(b']'),
            _ if closers.last() == Some(&c) => {
                closers.pop();
                if c == b'}' && closers.is_empty() {
                    end = Some(i + 1);
                }
            }
            b'}' if closers.is_empty() => broken = true,
            b';' if closers.is_empty() && at_rule => end = Some(i + 1),
            _ => {}
        }
        if let Some(end) = end {
            if broken {
                cuts.push((start.unwrap_or(end), end));
            }
            start = None;
        }
        i += 1;
    }
    if broken {
        if let Some(start) = start {
            cuts.push((start, b.len()));
        }
    }
    if cuts.is_empty() {
        return std::borrow::Cow::Borrowed(css_text);
    }
    let mut out = String::with_capacity(css_text.len());
    let mut at = 0;
    for (from, to) in cuts {
        out.push_str(&css_text[at..from]);
        at = to;
    }
    out.push_str(&css_text[at..]);
    std::borrow::Cow::Owned(out)
}

/// [`Engine::sheet_element_counts`] for a given scripting setting.
fn sheet_element_counts(javascript_enabled: bool, element: &Rc<Node>) -> bool {
    if !javascript_enabled {
        return true;
    }
    let mut ancestor = element.parent();
    while let Some(node) = ancestor {
        if node.tag_name().is_some_and(|tag| tag.eq_ignore_ascii_case("noscript")) {
            return false;
        }
        ancestor = node.parent();
    }
    true
}

/// Track markup sheets during the existing script traversal. Script
/// positions are the original feed indices, before defer/async scheduling.
fn record_parser_sheet(order: &mut rustkit_dom::ParserSheets, node: &Node, scripts_before: usize) {
    if scripts_before == 0 {
        return;
    }
    let Some(tag) = node.tag_name() else { return };
    // Even a disabled or alternate link can appear in the CSSOM.
    if tag.eq_ignore_ascii_case("style")
        || (tag.eq_ignore_ascii_case("link")
            && node.get_attribute("rel").is_some_and(|rel| {
                rel.split_ascii_whitespace().any(|token| token.eq_ignore_ascii_case("stylesheet"))
            }))
    {
        order.record(node.id, scripts_before);
    }
}

/// Use the same eligibility test at discovery and at a synchronous layout
/// read. The latter can happen before the next live turn updates sheet_links.
/// Alternate style sets are not selected by default.
fn stylesheet_href(link: &Node) -> Option<&str> {
    let mut stylesheet = false;
    for token in link.get_attribute("rel")?.split_ascii_whitespace() {
        if token.eq_ignore_ascii_case("alternate") {
            return None;
        }
        stylesheet |= token.eq_ignore_ascii_case("stylesheet");
    }
    if !stylesheet || link.get_attribute("disabled").is_some() {
        return None;
    }
    link.get_attribute("href").filter(|href| !href.trim().is_empty())
}

/// The style preloads whose fetches also deliver link events.
fn style_preload_href(link: &Node) -> Option<&str> {
    let preload = link.get_attribute("rel")?.split_ascii_whitespace().any(|t| t.eq_ignore_ascii_case("preload"));
    if !preload || !link.get_attribute("as")?.trim().eq_ignore_ascii_case("style") {
        return None;
    }
    link.get_attribute("href")
}

impl Engine {

    /// The URLs of the document's stylesheet links, in document order.
    fn discover_external_stylesheets(
        &self,
        document: &Document,
        base_url: Option<&Url>,
    ) -> Vec<Url> {
        self.discover_stylesheet_links(document, base_url)
            .into_iter()
            .map(|link| link.url)
            .collect()
    }

    /// YAHOO-Y1: the document's `<link rel=preload as=style href>` elements
    /// (React 19 and Next.js preload a route's CSS and wait for its `load`).
    /// Other `as` values are not fetched here: their loaders keep their own
    /// caches, and a fetch only for the event would download twice.
    fn discover_style_preloads(&self, document: &Document, base_url: Option<&Url>) -> Vec<SheetLink> {
        let mut links = Vec::new();
        for link_el in document.get_elements_by_tag_name("link") {
            if !self.sheet_element_counts(&link_el) {
                continue;
            }
            let Some(href) = style_preload_href(&link_el) else { continue };
            let resolved = match base_url {
                Some(base) => base.join(href).ok(),
                None => Url::parse(href).ok(),
            };
            if let Some(url) = resolved {
                links.push(SheetLink { owner: link_el.id, url });
            }
        }
        links
    }

    /// The document's `<link rel=stylesheet href>` elements in document
    /// order, each with its resolved URL and serialized `media` list. A
    /// link with a `disabled` attribute is left out: HTML does not obtain
    /// its resource, and Chromium neither fetches nor applies it.
    fn discover_stylesheet_links(&self, document: &Document, base_url: Option<&Url>) -> Vec<SheetLink> {
        let mut links = Vec::new();

        for link_el in document.get_elements_by_tag_name("link") {
            if !self.sheet_element_counts(&link_el) {
                continue;
            }
            let Some(href) = stylesheet_href(&link_el) else { continue };
            let resolved = match base_url {
                Some(base) => base.join(href).ok(),
                None => Url::parse(href).ok(),
            };
            if let Some(url) = resolved {
                debug!(url = %url_for_log(&url), "Discovered external stylesheet");
                links.push(SheetLink { owner: link_el.id, url });
            }
        }

        links
    }

    /// Discover images from <img> elements.
    /// The image an `<img>` loads and its density (E54b): its `<picture>` sources, `srcset`,
    /// `sizes`, then `src`, as `image_source::select_source` decides for this viewport and DPR.
    fn pick_image_source(
        node: &Node,
        attributes: &rustkit_dom::AttrMap,
        env: &image_source::Env,
    ) -> Option<image_source::Pick> {
        // The `<source>` elements before the `<img>` in its `<picture>`.
        let mut owned: Vec<(Option<String>, Option<String>, Option<String>, Option<String>)> = Vec::new();
        if let Some(parent) = node.parent() {
            if parent.tag_name().is_some_and(|t| t.eq_ignore_ascii_case("picture")) {
                for child in parent.children() {
                    if child.id.raw() == node.id.raw() {
                        break;
                    }
                    if child.tag_name().is_some_and(|t| t.eq_ignore_ascii_case("source")) {
                        owned.push((
                            child.get_attribute("srcset").map(str::to_string),
                            child.get_attribute("sizes").map(str::to_string),
                            child.get_attribute("media").map(str::to_string),
                            child.get_attribute("type").map(str::to_string),
                        ));
                    }
                }
            }
        }
        let sources: Vec<image_source::SourceAttrs<'_>> = owned
            .iter()
            .map(|(srcset, sizes, media, mime)| image_source::SourceAttrs {
                srcset: srcset.as_deref(),
                sizes: sizes.as_deref(),
                media: media.as_deref(),
                mime: mime.as_deref(),
                src: None,
            })
            .collect();
        let img = image_source::SourceAttrs {
            srcset: attributes.get("srcset").map(String::as_str),
            sizes: attributes.get("sizes").map(String::as_str),
            media: None,
            mime: None,
            src: attributes.get("src").map(String::as_str),
        };
        image_source::select_source(&img, &sources, env)
    }

    /// The viewport and DPR an image source is selected for in `view`.
    fn image_env(&self, viewport: Option<(f32, f32)>) -> image_source::Env {
        image_env_of(&self.config, viewport)
    }

}

impl Engine {

    fn discover_images(&self, document: &Document, base_url: Option<&Url>) -> Vec<(String, Url)> {
        Self::img_elements(document, base_url, &self.image_env(None))
            .into_iter()
            .map(|(_, src, url)| (src, url))
            .collect()
    }

    /// The `poster` of every `<video>` that names one: a video with no media is sized by it.
    fn video_posters(document: &Document, base_url: Option<&Url>) -> Vec<(String, Url)> {
        let mut posters = Vec::new();
        for video in document.get_elements_by_tag_name_shadow_including("video") {
            let NodeType::Element { attributes, .. } = &video.node_type else { continue };
            posters.extend(Self::video_poster_target(attributes, base_url));
        }
        posters
    }

    /// The poster a `<video>` names, as written and resolved against `base`: the one resolver the fetch
    /// ([`Self::video_posters`]) and the layout of the box share, so they cannot look up different URLs.
    fn video_poster_target(attributes: &rustkit_dom::AttrMap, base: Option<&Url>) -> Option<(String, Url)> {
        let src = attributes.get("poster").map(|p| p.trim()).filter(|p| !p.is_empty())?;
        let resolved = match base {
            Some(base) => base.join(src).ok(),
            None => Url::parse(src).ok(),
        };
        resolved.map(|url| (src.to_string(), url))
    }

    /// Every `<img>` that names an image: its raw NodeId, the source as
    /// written, and that resolved.
    fn img_elements(document: &Document, base_url: Option<&Url>, env: &image_source::Env) -> Vec<(usize, String, Url)> {
        let mut images = Vec::new();

        // Find all <img> elements, shadow trees included
        let img_elements = document.get_elements_by_tag_name_shadow_including("img");

        for img_el in img_elements {
            if let NodeType::Element { attributes, .. } = &img_el.node_type {
                // srcset wins when present (that is the point of it); src is
                // the fallback and is often a placeholder on srcset pages.
                let chosen = Self::pick_image_source(&img_el, attributes, env).map(|p| p.url);

                if let Some(src) = chosen {
                    // Resolve relative URL
                    let resolved = if let Some(base) = base_url {
                        base.join(&src).ok()
                    } else {
                        Url::parse(&src).ok()
                    };

                    if let Some(url) = resolved {
                        images.push((img_el.id.raw(), src.clone(), url));
                    }
                }
            }
        }

        images
    }

    /// Load external stylesheets asynchronously.
    pub async fn load_external_stylesheets(
        &mut self,
        id: EngineViewId,
    ) -> Result<Vec<Stylesheet>, EngineError> {
        let (links, fetched, _late) = self.load_external_stylesheets_slotted(id).await?;
        Ok(link_sheets(&links, &fetched).1)
    }

    /// The document's stylesheet links, the sheets that arrived within the
    /// subresource budget (by URL: a URL two links name is fetched once),
    /// and the fetches still out at the budget, which keep going (Z row S6:
    /// they used to be dropped, and a page whose sheets came late stayed
    /// unstyled).
    async fn load_external_stylesheets_slotted(
        &mut self,
        id: EngineViewId,
    ) -> Result<LoadedSheets, EngineError> {
        let view = self.views.get(&id).ok_or(EngineError::ViewNotFound(id))?;

        let Some(document) = &view.document else {
            return Ok((Vec::new(), std::collections::HashMap::new(), Vec::new()));
        };

        let base_url = view.base_url();
        let base_url = base_url.as_ref();
        let links = self.discover_stylesheet_links(document.as_ref(), base_url);
        let mut seen: std::collections::HashSet<Url> = std::collections::HashSet::new();
        let urls: Vec<Url> = links
            .iter()
            .filter(|link| seen.insert(link.url.clone()))
            .map(|link| link.url.clone())
            .collect();

        // link_sheets reconstructs the cascade from the links in document order.
        // Refill a network slot as soon as any sheet completes.
        use futures::stream::StreamExt;
        const MAX_CONCURRENT_CSS_LOADS: usize = 6;

        let deadline = self.subresource_deadline();
        let referrer = self.subresource_referrer(id);
        let fetches = urls
            .into_iter()
            .map(|url| {
                let mut fetch: script_net::LiveFuture<Option<Stylesheet>> = Box::pin(Self::fetch_stylesheet(
                    self.loader.clone(),
                    view.inspector.clone(),
                    referrer.get_for(url.clone(), RequestDestination::Style),
                    url.clone(),
                    deadline,
                    base_url.cloned(),
                ));
                async move {
                    match tokio::time::timeout_at(deadline, &mut fetch).await {
                        Ok(sheet) => (url, Ok(sheet)),
                        Err(_) => {
                            warn!(url = %url_for_log(&url), "Stylesheet over the subresource budget; it is applied when it arrives");
                            (url, Err(fetch))
                        }
                    }
                }
            });
        let fetched: Vec<_> = futures::stream::iter(fetches)
            .buffer_unordered(MAX_CONCURRENT_CSS_LOADS)
            .collect()
            .await;
        let mut sheets = std::collections::HashMap::new();
        let mut late = Vec::new();
        for (url, outcome) in fetched {
            match outcome {
                Ok(sheet) => {
                    sheets.insert(url, sheet);
                }
                Err(fetch) => late.push(Box::pin(async move { (url, fetch.await) })
                    as script_net::LiveFuture<(Url, Option<Stylesheet>)>),
            }
        }
        // What the live loop must not request again (CH2.E20).
        if let Some(view) = self.views.get_mut(&id) {
            view.sheet_urls_seen = seen;
        }
        Ok((links, sheets, late))
    }

    /// YAHOO-Y1: fire `load` or `error` at every stylesheet link of view
    /// `id` whose URL has an outcome in `fetched_sheets` and that has not
    /// fired for that URL: a sheet that arrived, one the document already
    /// had (another link's, or the load's), or a fetch that failed. The
    /// listeners are the turn's script, as image listeners are. Returns
    /// whether what they wrote was laid out.
    ///
    /// Declared divergence: a link the markup had fires on the first live
    /// turn, after the window's `load`; Chrome fires it before.
    fn fire_sheet_link_events(&mut self, id: EngineViewId) -> bool {
        let Some(view) = self.views.get_mut(&id) else { return false };
        let due: Vec<(NodeId, Url, bool)> = view
            .sheet_links
            .iter()
            .chain(view.style_preloads.iter())
            .filter(|link| view.sheet_link_events.get(&link.owner) != Some(&link.url))
            .filter_map(|link| {
                let outcome = view.fetched_sheets.get(&link.url)?;
                Some((link.owner, link.url.clone(), outcome.is_some()))
            })
            .collect();
        if due.is_empty() {
            return false;
        }
        let (Some(bindings), Some(document)) = (view.doc.bindings.as_ref().filter(|_| !view.doc.script_retired), view.doc.document.as_ref()) else {
            return false;
        };
        // A link counts as fired once its event went out, so one is never
        // marked without an event: a listener turn that panics ends this
        // turn's events (as for images), and the links after it fire on the
        // next turn. Marking them all first left those links silent for
        // good, the hang this exists to end (#1661 R1 hazard 1).
        let mut fired = 0;
        for (owner, url, loaded) in &due {
            // A preceding listener can detach or repoint this link, or change
            // the document's base URL. Only dispatch the resource it still
            // names. A link that is also a preload occurs twice in `due`.
            if view.doc.sheet_link_events.get(owner) == Some(url) || !Self::node_connected(document, owner.raw()) {
                continue;
            }
            let Some(link) = document.get_node(*owner) else { continue };
            if !sheet_element_counts(self.config.javascript_enabled, &link) {
                continue;
            }
            let Some(href) = stylesheet_href(&link).or_else(|| style_preload_href(&link)) else { continue };
            let current = match view.base_url() {
                Some(base) => base.join(href).ok(),
                None => Url::parse(href).ok(),
            };
            if current.as_ref() != Some(url) {
                continue;
            }
            let event = if *loaded { "load" } else { "error" };
            let (caught, _) = with_script_js(bindings, || {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let sent = bindings.fire_script_event(owner.raw(), event);
                    #[cfg(test)]
                    link_event_tests_hook::after_dispatch();
                    sent
                }))
            });
            view.doc.sheet_link_events.insert(*owner, url.clone());
            fired += 1;
            if caught.is_err() {
                warn!(?id, "A stylesheet link listener's turn panicked; the view's script is retired");
                view.doc.script_retired = true;
                break;
            }
        }
        debug!(?id, count = fired, skipped = due.len() - fired, "Fired load/error at stylesheet links");
        match self.flush_script_dom_writes(id, Some(RelayoutCause::Other("link_event"))) {
            Ok(wrote) => wrote,
            Err(e) => {
                debug!(?id, error = %e, "relayout after stylesheet link listeners failed");
                false
            }
        }
    }

    /// Bring `sheet_links` up to date with the document's stylesheet links
    /// (CH2.E20): the links its scripts inserted, moved, re-pointed or
    /// removed since the load looked (until this row a lazily added `<link
    /// rel=stylesheet>` was never requested and its rules never applied).
    /// A URL this document has not requested is fetched and lands through
    /// `live_sheets`, like a late load sheet (S6); a URL it has is reused,
    /// so a second link to a sheet costs no fetch. Returns whether the
    /// sheets the cascade sees changed (a link with a fetched sheet moved,
    /// went, or came back), in which case `external_stylesheets` is rebuilt
    /// in document order and the caller restyles.
    fn sync_stylesheet_links(&mut self, id: EngineViewId) -> bool {
        let deadline = self.subresource_deadline();
        let referrer = self.subresource_referrer(id);
        let loader = self.loader.clone();
        let Some(view) = self.views.get(&id) else {
            return false;
        };
        let generation = view.frame_generation;
        let links = match &view.document {
            Some(document) => self.discover_stylesheet_links(document.as_ref(), view.base_url().as_ref()),
            None => Vec::new(),
        };
        let preloads = match &view.document {
            Some(document) => self.discover_style_preloads(document.as_ref(), view.base_url().as_ref()),
            None => Vec::new(),
        };
        let inspector = view.inspector.clone();
        let page = view.url.clone();
        let Some(view) = self.views.get_mut(&id) else {
            return false;
        };
        view.sheets_checked_for = Some(generation);
        for link in links.iter().chain(preloads.iter()) {
            let url = &link.url;
            if !view.sheet_urls_seen.insert(url.clone()) {
                continue;
            }
            info!(url = %url_for_log(url), "Fetching a stylesheet a script inserted");
            let fetch = Self::fetch_stylesheet(
                loader.clone(),
                inspector.clone(),
                referrer.get_for(url.clone(), RequestDestination::Style),
                url.clone(),
                deadline,
                page.clone(),
            );
            let url = url.clone();
            view.live_sheets.push(Box::pin(async move { (url, fetch.await) }));
        }
        view.style_preloads = preloads;
        // A move past an inline sheet (or a remove and reinsert) can
        // keep the same link list but still needs a fresh association.
        let reconnect = view.document.as_ref().is_some_and(|doc| {
            links.iter().any(|link| doc.get_node(link.owner).is_some_and(|node| doc.link_sheet_needs_refresh(&node)))
        });
        if !reconnect && links == view.sheet_links {
            return false;
        }
        // New links restyle when their sheets land. Media changes already
        // took effect in the build triggered by the DOM change itself.
        let effective = |links: &[SheetLink], fetched: &std::collections::HashMap<Url, Option<Stylesheet>>| {
            links
                .iter()
                .filter(|link| fetched.get(&link.url).is_some_and(Option::is_some))
                .cloned()
                .collect::<Vec<SheetLink>>()
        };
        let before = effective(&view.sheet_links, &view.fetched_sheets);
        view.sheet_links = links;
        if !reconnect && effective(&view.sheet_links, &view.fetched_sheets) == before {
            return false;
        }
        view.rebuild_link_sheets();
        true
    }

    /// Fetch and parse one external stylesheet. Owns what it uses, so a
    /// fetch still out at the load's budget can finish on a live turn.
    /// `page`: the document's URL. A sheet that came from its origin, every
    /// redirect hop included, or from a `data:` URL, keeps its text for the CSSOM
    /// (`Stylesheet::cssom_text`); another origin's does not, as no CORS
    /// request is made for it (CSSOM §6.1 origin-clean flag).
    async fn fetch_stylesheet(
        loader: Arc<ResourceLoader>,
        inspector: Arc<Inspector>,
        request: Request,
        url: Url,
        deadline: tokio::time::Instant,
        page: Option<Url>,
    ) -> Option<Stylesheet> {
        info!(url = %url_for_log(&url), "Loading external stylesheet");
        // A sheet still loading at the deadline is recorded over budget.
        let guard = inspector
            .begin_request(&url, "GET", ResourceType::Stylesheet, Some("parser"))
            .map(|g| g.over_budget_at(deadline, "subresource budget spent"));
        match loader.fetch(request).await {
            Ok(response) => {
                let received = guard.map(|g| g.received(&response));
                let same_origin = |u: &Url| page.as_ref().is_some_and(|p| p.origin() == u.origin());
                // A `data:` fetch with no redirect is a basic response, so
                // origin-clean though its origin is opaque (#1687 R1 nit 1).
                let data = response.url.scheme() == "data" && response.redirect_chain.is_empty();
                let origin_clean = data
                    || (same_origin(&response.url) && response.redirect_chain.iter().all(|(hop, _)| same_origin(hop)));
                if response.ok() {
                    let text = response.text().await;
                    if let Some(received) = received {
                        match &text {
                            Ok(css_text) => received.read(css_text.len()),
                            Err(_) => received.fail(FailureStage::Decode, "body is not UTF-8"),
                        }
                    }
                    match text {
                        Ok(css_text) => match {
                            let _style = wgate::bucket(wgate::HoldBucket::Style);
                            Stylesheet::parse(&absolutize_css_urls(&css_text, &url))
                        } {
                            Ok(mut stylesheet) => {
                                debug!(rules = stylesheet.rules.len(), url = %url_for_log(&url), "Parsed external stylesheet");
                                if origin_clean {
                                    stylesheet.cssom_text = Some(Arc::from(css_text.as_str()));
                                }
                                Some(stylesheet)
                            }
                            Err(e) => {
                                warn!(?e, url = %url_for_log(&url), "Failed to parse external stylesheet");
                                None
                            }
                        },
                        Err(e) => {
                            warn!(?e, url = %url_for_log(&url), "Failed to read stylesheet body");
                            None
                        }
                    }
                } else {
                    if let Some(received) = received {
                        received.unread();
                    }
                    warn!(status = %response.status, url = %url_for_log(&url), "Failed to fetch stylesheet");
                    None
                }
            }
            Err(e) => {
                inspector::fail_net(guard, &e);
                warn!(?e, url = %url_for_log(&url), "Failed to fetch stylesheet");
                None
            }
        }
    }

    /// The http(s) `url()` background images the view's display list paints.
    ///
    /// Only `<img>` was ever fetched: a CSS background image reached the
    /// display list and waited for a cache entry that nothing made (a
    /// `data:` url is decoded at upload, so those did paint). The display
    /// list is the right place to look: its urls are already absolute, and
    /// a box that is not rendered (`display: none`) has no command, as
    /// Chrome fetches no background for it. An SVG one is fetched into the
    /// SVG cache like an `<img>` and painted by [`svg_background_commands`].
    fn discover_background_images(display_list: Option<&DisplayList>) -> Vec<(String, Url)> {
        let mut seen = std::collections::HashSet::new();
        let mut images = Vec::new();
        for cmd in display_list.into_iter().flat_map(|dl| dl.commands.walk()) {
            // A mask image (`MaskedColor`) is fetched like a background.
            let (rustkit_layout::DisplayCommand::BackgroundImage { url, .. }
            | rustkit_layout::DisplayCommand::MaskedColor { url, .. }) = cmd
            else {
                continue;
            };
            if !seen.insert(url.as_str()) {
                continue;
            }
            let Ok(parsed) = Url::parse(url) else {
                continue;
            };
            if !matches!(parsed.scheme(), "http" | "https") {
                continue;
            }
            debug!(url = %parsed, "Discovered background image");
            images.push((url.clone(), parsed));
        }
        images
    }

    /// Load images asynchronously and store in cache.
    pub async fn load_images(&mut self, id: EngineViewId) -> Result<usize, EngineError> {
        self.load_images_pass(id, false).await
    }

    /// The image pass after page scripts: fetch what the scripts added (an
    /// appended `<img>`, a background a class change turned on) and nothing
    /// else. A full `load_images` here would count every cached image as
    /// loaded, so every scripted page would lay out once more, and would
    /// give each image that already failed or timed out a second budget.
    /// Returns how many new images arrived.
    async fn load_images_added_by_scripts(&mut self, id: EngineViewId) -> Result<usize, EngineError> {
        self.load_images_pass(id, true).await
    }

    /// The load's image pass with safe point (b) (LAT15): while the images
    /// arrive the engine is lent to `serve` once a frame. The fetch is one
    /// future, pinned for the whole wait, raced with each frame's tick; a
    /// tick never starts it again. `None`: the navigation was cancelled.
    async fn load_images_serving(
        &mut self,
        id: EngineViewId,
        watch: &NavWatch,
        serve: &mut Option<&mut ServeFn<'_>>,
    ) -> Option<Result<usize, EngineError>> {
        let plan = match self.plan_image_loads(id, false) {
            Ok(Some(plan)) => plan,
            Ok(None) => return Some(Ok(0)),
            Err(e) => return Some(Err(e)),
        };
        let until = plan.wait_until;
        let mut fetch = std::pin::pin!(Self::collect_images_until(Self::start_planned_images(plan), until));
        loop {
            let tick = std::pin::pin!(tokio::time::sleep(std::time::Duration::from_millis(LIVE_FRAME_MS)));
            let raced = futures::future::select(fetch.as_mut(), tick);
            match nav_cancel::unless_cancelled(Some(watch), raced).await? {
                futures::future::Either::Left(((fetched, late), _)) => {
                    self.keep_late_images(id, late);
                    return Some(Ok(self.keep_fetched_images(id, fetched)));
                }
                futures::future::Either::Right(((), _)) => self.safe_point(id, watch, serve).await,
            }
        }
    }

    async fn load_images_pass(&mut self, id: EngineViewId, only_new: bool) -> Result<usize, EngineError> {
        let Some(plan) = self.plan_image_loads(id, only_new)? else {
            return Ok(0);
        };
        let until = plan.wait_until;
        let (fetched, late) = Self::collect_images_until(Self::start_planned_images(plan), until).await;
        self.keep_late_images(id, late);
        Ok(self.keep_fetched_images(id, fetched))
    }

    /// The first part of an image pass, which waits for nothing: find the
    /// images the document shows, record them as attempted, and sort out
    /// what there is to fetch. `None`: the view has no document.
    fn plan_image_loads(&mut self, id: EngineViewId, only_new: bool) -> Result<Option<ImagePlan>, EngineError> {
        let view = self.views.get(&id).ok_or(EngineError::ViewNotFound(id))?;

        let Some(document) = &view.document else {
            return Ok(None);
        };

        let base_url = view.base_url();
        let base_url = base_url.as_ref();
        let env = image_env_of(&self.config, self.view_viewport(id));
        let mut elements = Self::img_elements(document.as_ref(), base_url, &env);
        // The URLs the document itself shows, when an `<img>` outside it
        // asks for one too (E54): what only such an element asks for is
        // fetched, and no layout follows its arrival.
        let detached = Self::detached_img_elements(document.as_ref(), base_url, &view.lay.loaded_images.borrow().detached, &elements, &env);
        let shown: std::collections::HashSet<Url> = match detached.is_empty() {
            true => Default::default(),
            false => elements.iter().map(|(_, _, url)| url.clone()).collect(),
        };
        let mut offscreen: std::collections::HashSet<Url> =
            detached.iter().map(|(_, _, url)| url.clone()).filter(|url| !shown.contains(url)).collect();
        elements.extend(detached);
        if !view.stopped_images.is_empty() {
            elements.retain(|(node, _, _)| !view.stopped_images.contains(node));
        }
        // An `<img>` showing a loaded image it has not heard `load` for
        // (E54): events are due. One that has heard costs a map lookup.
        {
            let mut loaded = view.lay.loaded_images.borrow_mut();
            if !loaded.due {
                let failed = view.lay.failed_images.borrow();
                loaded.due = elements.iter().any(|(node, _, url)| {
                    loaded.heard.get(node) != Some(&layout_ctx::LoadedImages::key(url.as_str()))
                        && !failed.urls.contains(url.as_str())
                        && (self.lctx.image_manager.is_cached(url) || self.lctx.svg_cache.borrow().contains_key(url.as_str()))
                });
            }
        }
        // IMG-EMPTY-SRC: an `<img>` whose `src` names nothing and has not
        // heard `error` for it: events are due.
        {
            let nothing = Self::img_naming_nothing(document.as_ref(), base_url, &view.lay.loaded_images.borrow().detached, &env);
            let mut failed = view.lay.failed_images.borrow_mut();
            if nothing.iter().any(|node| !failed.nothing_heard.contains(node)) {
                failed.due = true;
            }
        }
        // The `<img>` elements asking for a URL that has failed: who is
        // owed an `error` (LAT9-r1). Nothing is collected on a page with
        // no failed image.
        let wants_failed: Vec<(usize, String)> = {
            let failed = view.lay.failed_images.borrow();
            match failed.urls.is_empty() {
                true => Vec::new(),
                false => elements
                    .iter()
                    .filter(|(_, _, url)| failed.urls.contains(url.as_str()))
                    .map(|(node, _, url)| (*node, url.to_string()))
                    .collect(),
            }
        };
        let mut images: Vec<(String, Url)> = elements
            .into_iter()
            .map(|(_, src, url)| {
                debug!(%url, "Discovered image");
                (src, url)
            })
            .collect();
        let backgrounds = Self::discover_background_images(view.display_list.as_deref());
        let css_urls = match view.inspector.is_active() {
            true => backgrounds.iter().map(|(_, url)| url.clone()).collect(),
            false => std::collections::HashSet::new(),
        };
        let inspector = view.inspector.clone();
        for (_, url) in &backgrounds {
            offscreen.remove(url);
        }
        images.extend(backgrounds);
        images.extend(Self::video_posters(document.as_ref(), base_url));
        if only_new {
            images.retain(|(_, url)| !view.images_attempted.contains(url));
        }
        let discovered: Vec<Url> = images.iter().map(|(_, url)| url.clone()).collect();
        if let Some(view) = self.views.get_mut(&id) {
            // A full pass starts the record over: it is the first thing a
            // navigation's subresource load does with the new document.
            if !only_new {
                view.images_attempted.clear();
            }
            view.images_attempted.extend(discovered);
        }

        let image_manager = self.lctx.image_manager.clone();

        let mut pending = Vec::new();
        let mut svg_urls = Vec::new();
        let mut loaded = 0;
        let mut requested = std::collections::HashSet::new();
        for (_src, url) in images {
            if image_manager.is_cached(&url) || self.lctx.svg_cache.borrow().contains_key(url.as_str()) {
                debug!(%url, "Image already cached");
                // The layout that found a script-added image already drew
                // it from the cache; it is not a reason to lay out again.
                loaded += usize::from(!only_new);
                continue;
            }
            // One request per URL, however many elements show it.
            if !requested.insert(url.clone()) {
                continue;
            }
            // SVG is vector content: ImageManager's raster decode rejects it
            // ("Unknown image format", every Wikipedia logo in the live
            // session). Routed by URL extension here; SVG served from an
            // extensionless URL goes to the raster lane, which hands it
            // back by its `image/svg+xml` type (ImageError::Svg).
            if url.path().to_ascii_lowercase().ends_with(".svg") {
                svg_urls.push(url);
            } else {
                pending.push(url);
            }
        }
        if let Some(view) = self.views.get(&id) {
            // Nor given up on: its elements hear what this request brings.
            let mut loaded = view.lay.loaded_images.borrow_mut();
            if !loaded.gave_up.is_empty() {
                for url in pending.iter().chain(&svg_urls) {
                    loaded.gave_up.remove(url.as_str());
                }
            }
        }
        if let Some(view) = self.views.get(&id) {
            let mut failed = view.lay.failed_images.borrow_mut();
            if !failed.urls.is_empty() {
                // A URL asked for again is in flight again, not failed.
                // If it fails again, its elements hear so again.
                let mut again = false;
                for url in pending.iter().chain(&svg_urls) {
                    again |= failed.urls.remove(url.as_str());
                }
                if again {
                    let layout_ctx::FailedImages { urls, heard, .. } = &mut *failed;
                    heard.retain(|_, url| urls.contains(url));
                }
                // An `<img>` may have been pointed at a URL that already
                // failed, or away from one. Events are due only then: a
                // page that lays out every turn while it holds failed
                // images walks nothing more for them.
                let owed = wants_failed
                    .iter()
                    .filter(|(_, url)| failed.urls.contains(url))
                    .collect::<Vec<_>>();
                if owed.len() != failed.heard.len() || owed.iter().any(|(node, url)| failed.heard.get(node) != Some(url)) {
                    failed.due = true;
                }
            }
        }

        let budget = std::time::Duration::from_millis(self.config.subresource_budget_ms);
        let now = tokio::time::Instant::now();
        Ok(Some(ImagePlan {
            pending,
            svg_urls,
            already_loaded: loaded,
            offscreen,
            budget,
            wait_until: now + budget,
            start_by: now + budget * IMAGE_PASS_START_BUDGETS,
            referrer: self.subresource_referrer(id),
            loader: self.loader.clone(),
            image_manager,
            nav: self.decode_nav(id),
            inspector,
            initiator: if only_new { "script" } else { "parser" },
            css_urls,
        }))
    }

    /// The second part: start every image the plan lists, each its own
    /// future, so a live turn puts in each image as it arrives. It borrows
    /// nothing from the engine.
    ///
    /// LAT9 (a real-window session, 2026-11-09): the pass had one deadline,
    /// set when it was planned, and ran its SVG images before any raster.
    /// One slow SVG spent the clock, and 78 rasters queued behind it failed
    /// on their first poll without a request. Now SVG and raster images
    /// share [`MAX_CONCURRENT_IMAGE_LOADS`] slots, each image's budget
    /// starts when it takes a slot, and the fetch and decode run on the
    /// network runtime, so live turns that hold the page thread for seconds
    /// (the session's ran 1.5 to 4.7 s, with 2 ms of image polling each)
    /// no longer starve them. A `data:` image decodes on the page, as
    /// before; so does every image when the network runtime is off.
    /// MEDIA-AVF M1.2: one live turn of view `id`'s media elements (media.rs): sync
    /// them with the document after a layout or a `load()`, start the fetches that
    /// asks for, take the fetches that landed, poll the AVFoundation probes, and fire
    /// the events that queued, each with the element's state as of it. Step 3: drain
    /// the players' snapshots and pull the videos' frames (`MediaElements::tick_host`).
    /// Returns whether a video's size came in (its box is laid out again) and whether a
    /// video has a new frame (presented with no build).
    /// MSE-M2: each element attached to a MediaSource takes its state (web_mse.js
    /// `__rk.mseStatus`). Returns whether a video's size came.
    fn poll_mse(media: &mut media::MediaElements, bindings: &DomBindings) -> bool {
        let mut resized = false;
        for (node, source, now) in media.mse_attached() {
            // A `load()` script called is ahead of what the MediaSource has still to tell
            // the element (Chrome 148, media_mse_cft148 close: no metadata before `abort`).
            if bindings.media_load_pending(node) {
                continue;
            }
            let status = bindings.mse_status(source, now).ok().flatten();
            resized |= media.mse_status(node, status.as_deref());
        }
        resized
    }

    /// MSE-M2: each attached video shows the frame at its position (decoded, posted for
    /// the next present: [`media::MediaElements::take_mse_posted`]); a MediaSource whose
    /// video failed to decode is told, so it takes no more appends.
    fn show_mse(media: &mut media::MediaElements, bindings: &DomBindings) {
        media.show_mse_frames(|source, t, f| {
            bindings.with_mse_video(source, t, |codec, run, pts| f(codec, run, pts));
        });
        for source in media.take_mse_decode_errors() {
            if let Err(e) = bindings.mse_decode_error(source) {
                debug!(source, error = %e, "MSE decode error not told");
            }
        }
    }

    /// Fire the media events that queued, each with its element's state as of it; a
    /// [`media::MSE_DETACH`] runs its MediaSource's detach in that place instead.
    fn fire_media_events(media: &mut media::MediaElements, bindings: &DomBindings, id: EngineViewId) -> usize {
        let events = media.take_events();
        let mut detaches = media.take_detaches();
        for event in &events {
            if event.kind == media::MSE_DETACH {
                if let Some(source) = detaches.pop_front() {
                    if let Err(e) = bindings.mse_detach(source) {
                        debug!(?id, error = %e, "MediaSource detach failed");
                    }
                }
                continue;
            }
            // MEDIA trace (RUST_LOG=media_trace=debug): every element event with its state.
            debug!(target: "media_trace", node = event.node, kind = event.kind, state = %event.state, "media event");
            if let Err(e) = bindings.fire_media_event(event.node, Some(event.kind), Some(&event.state)) {
                debug!(?id, error = %e, kind = event.kind, "media event failed");
            }
        }
        events.len()
    }

    async fn settle_media(&mut self, id: EngineViewId) -> media::HostTick {
        let none = media::HostTick::default();
        let Some(view) = self.views.get(&id) else { return none };
        let (Some(document), Some(bindings)) = (view.document.clone(), view.live_bindings()) else {
            return none;
        };
        let reload = bindings.take_media_loads();
        // M1.4: script's play / pause / seek / volume / rate calls run first: a play()
        // made before the element's load starts fires `play` before `loadstart`.
        let calls = bindings.take_media_calls();
        let activated = bindings.media_activated();
        let generation = view.frame_generation;
        let clock = self.media_backend.clone();
        let view = self.views.get_mut(&id).expect("checked");
        view.media.set_clock(clock);
        if !calls.is_empty() {
            view.media.apply_calls(calls, activated);
        }
        let Some(view) = self.views.get(&id) else { return none };
        if !reload.is_empty() || view.media.synced_for != Some(generation) {
            // `sync` resolves URLs through the engine: the elements are taken out and put back.
            let mut media = std::mem::take(&mut self.views.get_mut(&id).expect("checked").media);
            // MSE-M2: a blob: URL may name a MediaSource (the bindings keep them).
            let attach = |url: &str| {
                let bindings = self.views.get(&id).and_then(|v| v.live_bindings());
                match bindings.map(|b| b.mse_attach(url)) {
                    Some(Ok(Some(Some(source)))) => media::MseAttach::Attached(source),
                    Some(Ok(Some(None))) => media::MseAttach::Refused,
                    _ => media::MseAttach::NotMse,
                }
            };
            media.sync(
                &document,
                &reload,
                &|raw| self.resolve_resource_url_in(id, raw),
                &media::can_play_type,
                &attach,
            );
            media.synced_for = Some(generation);
            let view = self.views.get_mut(&id).expect("checked");
            view.media = media;
            // A removed element's, or an earlier resource's, requests are dropped (cancelled).
            let mut live = std::mem::take(&mut view.live_media);
            live.retain(|(node, serial, _)| view.media.wants_fetch(*node, *serial));
            view.live_media = live;
            // MEDIA-AVF M1 step 5: a media element with `controls` gets its controls, a
            // user-agent shadow tree (web_media_controls.js), once. The box builder lays
            // it out while the element has the attribute.
            let wanting: Vec<usize> = ["video", "audio"]
                .iter()
                .flat_map(|tag| document.get_elements_by_tag_name(tag))
                .filter(|n| n.get_attribute("controls").is_some() && n.shadow_root().is_none())
                .map(|n| n.id.raw())
                .collect();
            if let Some(bindings) = self.views.get(&id).and_then(|v| v.live_bindings()) {
                for node in wanting {
                    if let Err(e) = bindings.build_media_controls(node) {
                        debug!(?id, error = %e, "media controls build failed");
                    }
                }
            }
        }
        // What the probes wait on, by range.
        let fetches = self.views.get_mut(&id).expect("checked").media.take_fetches();
        if !fetches.is_empty() {
            let referrer = self.subresource_referrer(id);
            let loader = self.loader.clone();
            let cap = media::whole_cap() as usize;
            let started: Vec<(usize, u64, script_net::LiveFuture<media::MediaFetched>)> = fetches
                .into_iter()
                .map(|f| {
                    let range = format!("bytes={}-{}", f.start, f.end - 1);
                    let destination = if f.video {
                        RequestDestination::Video
                    } else {
                        RequestDestination::Audio
                    };
                    let request = referrer.get_for(f.url, destination).header(
                        http::header::RANGE,
                        http::HeaderValue::from_str(&range).expect("ascii"),
                    );
                    let loader = loader.clone();
                    let (node, serial, start) = (f.node, f.serial, f.start);
                    let future = Box::pin(async move {
                        let span = match loader.fetch_capped(request, cap).await {
                            Ok(response) => media::read_span(response, start).await,
                            Err(rustkit_net::NetError::HttpError(rustkit_http::HttpError::BodyTooLarge(_))) => {
                                Err(media::FetchFailed::TooLarge)
                            }
                            Err(_) => Err(media::FetchFailed::NotSupported),
                        };
                        media::MediaFetched { node, serial, span }
                    }) as script_net::LiveFuture<media::MediaFetched>;
                    (node, serial, future)
                })
                .collect();
            if let Some(view) = self.views.get_mut(&id) {
                view.live_media.extend(started);
            }
        }
        let landed = match self.views.get_mut(&id) {
            Some(view) => media::settle_keyed(&mut view.live_media, LIVE_NETWORK_SLICE).await,
            None => return none,
        };
        let backend = self.media_backend.clone();
        let Some(view) = self.views.get_mut(&id) else { return none };
        for fetched in landed {
            view.media.fetched(fetched);
        }
        let mut tick = view.media.tick_host();
        tick.resized |= view.media.poll(backend.as_ref());
        if let Some(bindings) = view.doc.bindings.as_ref().filter(|_| !view.doc.script_retired) {
            tick.resized |= Self::poll_mse(&mut view.doc.media, bindings);
            view.doc.media.play_mse(|| bindings.clock_now_ms() / 1000.0);
            view.doc.media.feed_mse_audio(|id, from, to, f| {
                bindings.with_mse_audio(id, from, to, |codec, frames| f(codec, frames));
            });
            Self::show_mse(&mut view.doc.media, bindings);
        }
        tick.resized |= view.media.take_mse_resized();
        tick.new_frames |= view.media.take_mse_posted();
        if tick.resized {
            *view.lay.media_sizes.borrow_mut() = view.media.video_sizes();
        }
        // A playing element's position moved with no event: pushed so its getters read
        // it (taken before the events, which carry their own state).
        let quiet = view.media.take_quiet_states();
        if let Some(bindings) = view.doc.bindings.as_ref().filter(|_| !view.doc.script_retired) {
            let fired = Self::fire_media_events(&mut view.doc.media, bindings, id);
            for (node, state) in quiet {
                if let Err(e) = bindings.fire_media_event(node, None, Some(&state)) {
                    debug!(?id, error = %e, "media state failed");
                }
            }
            if fired > 0 {
                inspector_glue::drain_errors(bindings, &view.inspector, "media");
            }
        }
        tick
    }

    /// MEDIA-AVF §3.3: present view `id` again for a new video frame. The display list
    /// is the one already built (the frame's key is stable): its generation moves so the
    /// presenter takes it as a new frame, and the presenter uploads the frame under its
    /// key. No build, no layout.
    fn present_video_frame(&mut self, id: EngineViewId) -> Result<(), EngineError> {
        let Some(view) = self.views.get_mut(&id) else { return Ok(()) };
        if view.display_list.is_none() {
            return Ok(());
        }
        // What was done for this frame's boxes holds for the next generation too.
        let generation = view.frame_generation;
        view.frame_generation += 1;
        if view.images_planned_for == generation {
            view.images_planned_for = view.frame_generation;
        }
        if view.sheets_checked_for == Some(generation) {
            view.sheets_checked_for = Some(view.frame_generation);
        }
        if view.media.synced_for == Some(generation) {
            view.media.synced_for = Some(view.frame_generation);
        }
        view.relayout_stats.video_frames_presented = view.relayout_stats.video_frames_presented.saturating_add(1);
        self.render(id)
    }

    /// MEDIA-AVF step 3: the main-thread host whose players media elements use
    /// (`docs/design/MEDIA_AVF.md` §3.2), or `None` for none (metadata only).
    pub fn set_media_backend(&mut self, backend: Option<Arc<dyn rustkit_media::host::MediaBackend>>) {
        self.media_backend = backend;
    }

    fn start_planned_images(plan: ImagePlan) -> Vec<script_net::LiveFuture<FetchedImages>> {
        let ImagePlan {
            pending,
            svg_urls,
            already_loaded,
            offscreen,
            budget,
            wait_until: _,
            start_by,
            referrer,
            loader,
            image_manager,
            nav,
            inspector,
            initiator,
            css_urls,
        } = plan;
        let slots = Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_IMAGE_LOADS));
        let referrer = Arc::new(referrer);
        let mut started: Vec<script_net::LiveFuture<FetchedImages>> = Vec::new();
        if already_loaded > 0 {
            started.push(Box::pin(std::future::ready(FetchedImages::loaded(already_loaded, Vec::new()))));
        }
        let svgs = svg_urls.into_iter().map(|url| (url, true));
        let rasters = pending.into_iter().map(|url| (url, false));
        for (url, svg) in svgs.chain(rasters) {
            let job = ImageJob {
                initiator: if css_urls.contains(&url) { "css" } else { initiator },
                url,
                svg,
                slots: slots.clone(),
                start_by,
                budget,
                referrer: referrer.clone(),
                loader: loader.clone(),
                image_manager: image_manager.clone(),
                nav,
                inspector: inspector.clone(),
            };
            let on_page = job.url.scheme() == "data";
            let url = job.url.clone();
            let unshown = offscreen.contains(&url);
            let work = async move {
                let mut fetched = Self::fetch_one_image(job).await;
                if unshown {
                    fetched.offscreen += std::mem::take(&mut fetched.loaded);
                }
                fetched
            };
            let fetch: script_net::LiveFuture<FetchedImages> = if on_page {
                Box::pin(work)
            } else {
                match script_net::spawn_on_net(work) {
                    Ok(on_net) => Box::pin(async move {
                        // No outcome: the task panicked. The image is not coming.
                        on_net.await.unwrap_or_else(|| FetchedImages::failed(&url))
                    }),
                    Err(work) => Box::pin(work),
                }
            };
            started.push(fetch);
        }
        started
    }

    /// One image: wait for a slot (until the pass's `start_by`), then fetch
    /// and decode it within its own budget.
    async fn fetch_one_image(job: ImageJob) -> FetchedImages {
        let failed = FetchedImages::failed(&job.url);
        let ImageJob {
            url,
            svg,
            slots,
            start_by,
            budget,
            referrer,
            loader,
            image_manager,
            nav,
            inspector,
            initiator,
        } = job;
        let Ok(Ok(_slot)) = tokio::time::timeout_at(start_by, slots.acquire_owned()).await else {
            warn!(url = %url_for_log(&url), "Image not started within its image pass's cap; rendering without it");
            return FetchedImages::gave_up(&url);
        };
        let deadline = tokio::time::Instant::now() + budget;
        let inspector = &inspector;
        let referrer = &*referrer;
        if svg {
            info!(url = %url_for_log(&url), "Loading SVG image");
            let guard = inspector.begin_request(&url, "GET", ResourceType::Image, Some(initiator));
            let fetched = match tokio::time::timeout_at(
                deadline,
                loader.fetch(referrer.get_for(url.clone(), RequestDestination::Image)),
            )
            .await
            {
                Ok(fetched) => fetched,
                Err(_) => {
                    if let Some(guard) = guard {
                        guard.fail(FailureStage::OverBudget, "subresource budget spent");
                    }
                    warn!(url = %url_for_log(&url), "Failed to fetch SVG image: over the subresource budget");
                    return FetchedImages::gave_up(&url);
                }
            };
            return match fetched {
                Ok(response) if response.ok() => {
                    // Where the response came from, for a canvas's origin checks.
                    image_manager.record_response_urls(
                        &url,
                        response.redirect_chain.iter().map(|(u, _)| u.clone()).chain([response.url.clone()]),
                    );
                    let received = guard.map(|g| g.received(&response));
                    match response.text().await {
                        Ok(xml) => match rustkit_svg::SvgDocument::parse(&xml) {
                            Ok(doc) => {
                                if let Some(received) = received {
                                    received.read(xml.len());
                                }
                                FetchedImages::loaded(1, vec![(url.to_string(), image_svg(doc))])
                            }
                            Err(e) => {
                                if let Some(received) = received {
                                    received.fail(FailureStage::Decode, "SVG did not parse");
                                }
                                warn!(?e, url = %url_for_log(&url), "Failed to parse SVG image");
                                failed
                            }
                        },
                        Err(e) => {
                            if let Some(received) = received {
                                received.fail(FailureStage::Decode, "body is not UTF-8");
                            }
                            warn!(?e, url = %url_for_log(&url), "Failed to read SVG body");
                            failed
                        }
                    }
                }
                Ok(response) => {
                    if let Some(guard) = guard {
                        guard.received(&response).unread();
                    }
                    warn!(status = %response.status, url = %url_for_log(&url), "Failed to fetch SVG image");
                    failed
                }
                Err(e) => {
                    inspector::fail_net(guard, &e);
                    warn!(?e, url = %url_for_log(&url), "Failed to fetch SVG image");
                    failed
                }
            };
        }

        info!(url = %url_for_log(&url), "Loading image");
        let load = fetch_raster_image(
            &loader,
            &image_manager,
            referrer,
            url.clone(),
            nav,
            Some((inspector, initiator, deadline)),
        );
        let Ok(loaded) = tokio::time::timeout_at(deadline, load).await else {
            warn!(url = %url_for_log(&url), "Image over the subresource budget; rendering without it");
            return FetchedImages::gave_up(&url);
        };
        match loaded {
            Ok(image) => {
                debug!(
                    %url,
                    width = image.natural_width,
                    height = image.natural_height,
                    "Image loaded and cached"
                );
                FetchedImages::loaded(1, Vec::new())
            }
            Err(rustkit_image::ImageError::Svg(xml)) => match rustkit_svg::SvgDocument::parse(&xml) {
                Ok(doc) => {
                    info!(url = %url_for_log(&url), "Image served as image/svg+xml; using the SVG lane");
                    FetchedImages::loaded(1, vec![(url.to_string(), image_svg(doc))])
                }
                Err(e) => {
                    warn!(?e, url = %url_for_log(&url), "Failed to parse SVG image");
                    failed
                }
            },
            Err(rustkit_image::ImageError::Superseded) => {
                debug!(%url, "Image decoded for a superseded navigation; dropped");
                FetchedImages::gave_up(&url)
            }
            Err(e) => {
                warn!(?e, url = %url_for_log(&url), "Failed to load image");
                failed
            }
        }
    }

    /// What a load waits for of a pass: every image that arrives by
    /// `until`, summed. What is still out then is returned, for the live
    /// loop to put in when it arrives (as a late stylesheet is, S6).
    async fn collect_images_until(
        started: Vec<script_net::LiveFuture<FetchedImages>>,
        until: tokio::time::Instant,
    ) -> (FetchedImages, Vec<script_net::LiveFuture<FetchedImages>>) {
        use futures::stream::StreamExt;
        let mut out = FetchedImages::loaded(0, Vec::new());
        let mut pending: futures::stream::FuturesUnordered<_> = started.into_iter().collect();
        let stop = tokio::time::sleep_until(until);
        tokio::pin!(stop);
        loop {
            tokio::select! {
                next = pending.next() => match next {
                    Some(fetched) => {
                        out.loaded += fetched.loaded;
                        out.offscreen += fetched.offscreen;
                        out.svgs.extend(fetched.svgs);
                        out.failed.extend(fetched.failed);
                        out.gave_up.extend(fetched.gave_up);
                    }
                    None => break,
                },
                () = &mut stop => break,
            }
        }
        (out, pending.into_iter().collect())
    }

    /// Hand the fetches a load stopped waiting for to the live loop.
    fn keep_late_images(&mut self, id: EngineViewId, late: Vec<script_net::LiveFuture<FetchedImages>>) {
        if late.is_empty() {
            return;
        }
        info!(count = late.len(), "Images still loading at the budget; they are shown when they arrive");
        if let Some(view) = self.views.get_mut(&id) {
            view.live_images.extend(late);
        }
    }

    /// The last part: keep what a fetch brought. Returns how many images
    /// the pass loaded.
    fn keep_fetched_images(&mut self, id: EngineViewId, fetched: FetchedImages) -> usize {
        if fetched.loaded + fetched.offscreen > 0 || !fetched.svgs.is_empty() {
            // Their elements hear `load` (E54).
            if let Some(view) = self.views.get(&id) {
                view.lay.loaded_images.borrow_mut().due = true;
            }
        }
        if let Ok(mut svgs) = self.lctx.canvas_svgs.lock() {
            svgs.extend(fetched.svgs.iter().map(|(k, v)| (k.clone(), std::sync::Arc::new(v.clone()))));
        }
        if !fetched.svgs.is_empty() {
            self.lctx.svg_images.set(self.lctx.svg_images.get() + 1);
        }
        self.lctx.svg_cache.borrow_mut().extend(fetched.svgs);
        if !fetched.gave_up.is_empty() {
            // Not failures: the elements keep what they paint and hear no
            // event; only a `decode()` waiting on them is settled (E54 R1).
            debug!(count = fetched.gave_up.len(), "Images given up on (budget or pass cap)");
            if let Some(view) = self.views.get(&id) {
                let mut loaded = view.lay.loaded_images.borrow_mut();
                loaded.gave_up.extend(fetched.gave_up);
                loaded.due = true;
            }
        }
        if !fetched.failed.is_empty() {
            if let Some(view) = self.views.get(&id) {
                let mut failed = view.lay.failed_images.borrow_mut();
                failed.urls.extend(fetched.failed);
                failed.due = true;
            }
        }
        fetched.loaded
    }

    /// The `<img>` elements script gave a `src` outside the document
    /// (`detached`, raw NodeIds) that still are outside it and name an
    /// image, as [`Self::img_elements`] lists those inside. One that is in
    /// `listed` (it has been inserted since, or sits in a shadow tree) is
    /// left to that list.
    fn detached_img_elements(
        document: &Document,
        base_url: Option<&Url>,
        detached: &[usize],
        listed: &[(usize, String, Url)],
        env: &image_source::Env,
    ) -> Vec<(usize, String, Url)> {
        if detached.is_empty() {
            return Vec::new();
        }
        let listed: std::collections::HashSet<usize> = listed.iter().map(|(node, _, _)| *node).collect();
        detached
            .iter()
            .filter(|node| !listed.contains(node))
            .filter_map(|&raw| {
                let node = document.get_node(rustkit_dom::NodeId::new(raw))?;
                let NodeType::Element { attributes, .. } = &node.node_type else {
                    return None;
                };
                // The same selection rule as the document's own images (E54b).
                let src = Self::pick_image_source(&node, attributes, env)?.url;
                let url = match base_url {
                    Some(base) => base.join(&src).ok()?,
                    None => Url::parse(&src).ok()?,
                };
                Some((raw, src, url))
            })
            .collect()
    }

    /// Whether `node` is in the document's own tree, a shadow tree's host
    /// standing for it (as `img_elements` lists shadow-including).
    fn in_document_tree(document: &Document, node: &Rc<Node>) -> bool {
        let mut top = node.clone();
        while let Some(up) = top.parent().or_else(|| top.shadow_host()) {
            top = up;
        }
        Rc::ptr_eq(&top, document.root())
    }

    /// IMG-EMPTY-SRC: the `<img>` elements, in the document (shadow trees
    /// included) and outside it (`detached`), whose `src` names nothing and
    /// that nothing else gives a source: `src` is there but empty, only
    /// spaces, or no URL, and no `srcset` or `<picture>` source is picked.
    /// HTML's "update the image data" fires `error` at them (Chrome for
    /// Testing 148.0.7778.216 does, for each of these). An `<img>` with no
    /// `src` at all is not one: it hears nothing.
    fn img_naming_nothing(document: &Document, base_url: Option<&Url>, detached: &[usize], env: &image_source::Env) -> Vec<usize> {
        let names_nothing = |node: &Rc<Node>| {
            let NodeType::Element { attributes, .. } = &node.node_type else {
                return false;
            };
            if !attributes.contains_key("src") {
                return false;
            }
            match Self::pick_image_source(node, attributes, env) {
                None => true,
                Some(pick) => match base_url {
                    Some(base) => base.join(&pick.url).is_err(),
                    None => Url::parse(&pick.url).is_err(),
                },
            }
        };
        let mut nodes: Vec<usize> = document
            .get_elements_by_tag_name_shadow_including("img")
            .iter()
            .filter(|node| names_nothing(node))
            .map(|node| node.id.raw())
            .collect();
        for &raw in detached {
            if nodes.contains(&raw) {
                continue;
            }
            let Some(node) = document.get_node(rustkit_dom::NodeId::new(raw)) else {
                continue;
            };
            let is_img = node.tag_name().is_some_and(|t| t.eq_ignore_ascii_case("img"));
            if is_img && !Self::in_document_tree(document, &node) && names_nothing(&node) {
                nodes.push(raw);
            }
        }
        nodes
    }

    /// E54: script wrote these `<img>` elements' `src` or `srcset`
    /// (`DomBindings::take_image_writes`). Each one's load starts over: it
    /// hears `load` or `error` again for what it names now, also when the
    /// value is the one it had (Chrome fires `load` again). One that is in
    /// no document tree is remembered, so that its image is fetched.
    /// Returns whether there was a write.
    fn note_image_writes_of(&mut self, id: EngineViewId, bindings: &DomBindings) -> bool {
        let released = self.release_stopped_images(id, bindings.take_stopped_image_writes());
        self.note_image_writes_list(id, bindings.take_image_writes()) || released
    }

    /// The `<img>` elements a `window.stop()` let go of (those script had written the `src` of
    /// when it was called): they load nothing and hear no event from here on, unless script
    /// writes them again. Whatever called `stop()` (a parser script, a handler, a timer), this is
    /// the one place that takes them, before the same turn's later writes are noted.
    fn release_stopped_images(&mut self, id: EngineViewId, writes: Vec<usize>) -> bool {
        if writes.is_empty() {
            return false;
        }
        self.note_image_writes_list(id, writes.clone());
        if let Some(view) = self.views.get_mut(&id) {
            view.stopped_images.extend(writes);
        }
        true
    }

    /// [`Self::note_image_writes_of`] with the view's own bindings.
    fn note_image_writes(&mut self, id: EngineViewId) -> bool {
        let (stopped, writes) = self
            .views
            .get(&id)
            .and_then(|view| view.live_bindings())
            .map(|bindings| (bindings.take_stopped_image_writes(), bindings.take_image_writes()))
            .unwrap_or_default();
        let released = self.release_stopped_images(id, stopped);
        self.note_image_writes_list(id, writes) || released
    }

    fn note_image_writes_list(&mut self, id: EngineViewId, writes: Vec<usize>) -> bool {
        if writes.is_empty() {
            return false;
        }
        // An element written again after a `stop()` loads what it names now.
        if let Some(view) = self.views.get_mut(&id) {
            if !view.stopped_images.is_empty() {
                for raw in &writes {
                    view.stopped_images.remove(raw);
                }
            }
        }
        let Some(view) = self.views.get(&id) else {
            return false;
        };
        let Some(document) = view.document.as_ref() else {
            return false;
        };
        let mut loaded = view.lay.loaded_images.borrow_mut();
        let mut failed = view.lay.failed_images.borrow_mut();
        for raw in writes {
            loaded.heard.remove(&raw);
            loaded.gave_up_heard.remove(&raw);
            failed.heard.remove(&raw);
            failed.nothing_heard.remove(&raw);
            let outside = document
                .get_node(rustkit_dom::NodeId::new(raw))
                .is_some_and(|node| !Self::in_document_tree(document.as_ref(), &node));
            if outside && !loaded.detached.contains(&raw) {
                loaded.detached.push(raw);
            }
        }
        loaded.due = true;
        failed.due = true;
        true
    }

    /// An image's own size once it is in: the decoded raster, or an SVG's
    /// width and height. `None` while it is not loaded.
    fn loaded_image_size(&self, url: &Url) -> Option<(u32, u32)> {
        if let Some(image) = self.lctx.image_manager.get_cached(url) {
            return Some((image.natural_width as u32, image.natural_height as u32));
        }
        if let Some(svg) = self.lctx.svg_cache.borrow().get(url.as_str()) {
            let (width, height) = svg.get_size(300.0, 150.0);
            return Some((width.round() as u32, height.round() as u32));
        }
        if url.scheme() == "data" {
            let image = self.lctx.image_manager.load_blocking(url.clone()).ok()?;
            return Some((image.natural_width as u32, image.natural_height as u32));
        }
        None
    }

    /// E54, LAT9-r1: the events the document's images are owed, once a
    /// load has settled. Each `<img>` whose image is in is owed `load`,
    /// once for that image (Chrome for Testing 148.0.7778.216: `load` once
    /// per successful load, at the element; inside it `complete` is true
    /// and `naturalWidth` the image's own). Each whose image failed is owed
    /// `error`, once for that `src` (after a failed swap the old image is
    /// gone, `complete` is true, `naturalWidth` 0); with `relayout`, an
    /// `<img>` still painting its previous image for a `src` that has now
    /// failed is laid out again first, as the broken image a failed first
    /// load gives. An image the engine gave up on is owed nothing. The
    /// list is made before any listener runs: a listener may write the
    /// DOM, and what it wrote is the next round's. Returns whether it laid
    /// out, and the events in document order.
    fn image_events_due(&mut self, id: EngineViewId, relayout: bool) -> (bool, Vec<ImageEvent>) {
        let Some(view) = self.views.get(&id) else {
            return (false, Vec::new());
        };
        {
            let mut failed = view.lay.failed_images.borrow_mut();
            let mut loaded = view.lay.loaded_images.borrow_mut();
            if !failed.due && !loaded.due {
                return (false, Vec::new());
            }
            failed.due = false;
            loaded.due = false;
        }
        let stale = relayout && {
            let failed = view.lay.failed_images.borrow();
            view.lay.shown_images.borrow().values().any(|image| {
                image.shown.as_ref().is_some_and(|shown| *shown != image.wanted) && failed.urls.contains(&image.wanted)
            })
        };
        let mut relaid_out = false;
        if stale {
            match self.relayout_for(id, RelayoutCause::Other("image_failed")) {
                Ok(()) => relaid_out = true,
                Err(e) => debug!(?id, error = %e, "relayout after a failed image failed"),
            }
        }
        let Some(view) = self.views.get(&id) else {
            return (relaid_out, Vec::new());
        };
        let Some(document) = view.document.as_ref() else {
            return (relaid_out, Vec::new());
        };
        let env = image_env_of(&self.config, self.view_viewport(id));
        let mut events = Vec::new();
        let mut failed = view.lay.failed_images.borrow_mut();
        let mut loaded = view.lay.loaded_images.borrow_mut();
        let base_url = view.base_url();
        let mut elements = Self::img_elements(document.as_ref(), base_url.as_ref(), &env);
        let detached = Self::detached_img_elements(document.as_ref(), base_url.as_ref(), &loaded.detached, &elements, &env);
        elements.extend(detached);
        // An image a `stop()` let go of hears nothing, whatever a fetch still in flight brings.
        if !view.stopped_images.is_empty() {
            elements.retain(|(node, _, _)| !view.stopped_images.contains(node));
        }
        // The images with something to load now; a detached one not among them (its `src`
        // cleared, empty or no URL) has no load out.
        let active: std::collections::HashSet<usize> = elements.iter().map(|(node, _, _)| *node).collect();
        let mut still_failed = std::collections::HashSet::new();
        let mut still_loaded = std::collections::HashSet::new();
        let mut still_gave_up = std::collections::HashSet::new();
        for (node, _, url) in elements {
            let name = url.to_string();
            if loaded.gave_up.contains(&name) {
                still_gave_up.insert(node);
                let key = layout_ctx::LoadedImages::key(&name);
                if loaded.gave_up_heard.get(&node) != Some(&key) {
                    loaded.gave_up_heard.insert(node, key);
                    events.push(ImageEvent::GaveUp { node });
                }
                continue;
            }
            if failed.urls.contains(&name) {
                still_failed.insert(node);
                if failed.heard.get(&node) != Some(&name) {
                    failed.heard.insert(node, name);
                    events.push(ImageEvent::Error { node });
                }
            } else if loaded.heard.get(&node) == Some(&layout_ctx::LoadedImages::key(&name)) {
                still_loaded.insert(node);
            } else if let Some((width, height)) = self.loaded_image_size(&url) {
                // IMG1: `naturalWidth`/`naturalHeight` are the density-
                // corrected size (HTML §4.8.4.4): a 400px image picked for
                // a 150px slot is 150 wide, a `2x` one half its pixels.
                let density = view
                    .lay
                    .shown_images
                    .borrow()
                    .get(&node)
                    .filter(|image| image.wanted == name)
                    .map_or(1.0, |image| image.wanted_density)
                    .max(f32::MIN_POSITIVE);
                let (width, height) = (
                    (width as f32 / density).round() as u32,
                    (height as f32 / density).round() as u32,
                );
                still_loaded.insert(node);
                loaded.heard.insert(node, layout_ctx::LoadedImages::key(&name));
                // A `data:` URL is the element's own `src`: script reads
                // it from there, and it is not sent a second time.
                let url = if url.scheme() == "data" { String::new() } else { name };
                events.push(ImageEvent::Load { node, width, height, url });
            }
        }
        // IMG-EMPTY-SRC: an `<img>` whose `src` names nothing hears `error`
        // once for it; it has no load out, so it leaves the detached list.
        let nothing = Self::img_naming_nothing(document.as_ref(), base_url.as_ref(), &loaded.detached, &env);
        failed.nothing_heard.retain(|node| nothing.contains(node));
        for node in nothing {
            still_failed.insert(node);
            if failed.nothing_heard.insert(node) {
                events.push(ImageEvent::Error { node });
            }
        }
        failed.heard.retain(|node, _| still_failed.contains(node));
        loaded.heard.retain(|node, _| still_loaded.contains(node));
        loaded.gave_up_heard.retain(|node, _| still_gave_up.contains(node));
        // An image outside the document that has heard, or that the engine
        // gave up on, is done with; so is one whose node is gone (R1 nit 2).
        loaded.detached.retain(|node| {
            active.contains(node)
                && !still_failed.contains(node)
                && !still_loaded.contains(node)
                && !still_gave_up.contains(node)
                && document.get_node(rustkit_dom::NodeId::new(*node)).is_some()
        });
        (relaid_out, events)
    }

    /// Tell the elements. A listener's exception is queued in the bindings
    /// like any other listener's.
    fn fire_image_events(bindings: &DomBindings, events: &[ImageEvent]) {
        #[cfg(test)]
        timer_turn_tests_hook::at("image");
        for event in events {
            let _ = match event {
                ImageEvent::Load { node, width, height, url } => bindings.fire_image_load(*node, *width, *height, url),
                ImageEvent::Error { node } => bindings.fire_image_error(*node),
                ImageEvent::GaveUp { node } => bindings.fire_image_gave_up(*node),
            };
        }
    }

    /// [`Self::image_events_due`], fired at the view's own bindings on a
    /// live turn, and what the listeners wrote laid out. Returns whether it
    /// laid out, and whether events are left for the next turn.
    ///
    /// The handlers are the turn's script like its timers: each is charged
    /// to the turn's budget of JavaScript time (`live_turn_budget_ms`) and
    /// can be stopped by it. Once the budget is spent the rest keep their
    /// turn and go out on the next one, after this one's frame. They are
    /// not spread thinner than that: on a recorded search page the image
    /// handlers wrote a style and read a rect, a forced layout each (0.7 s
    /// there), and a turn per handler paid for a second layout between
    /// every two.
    fn settle_image_events(&mut self, id: EngineViewId) -> (bool, bool) {
        let (mut relaid_out, events) = self.image_events_due(id, true);
        if events.is_empty() {
            return (relaid_out, false);
        }
        let Some(bindings) = self.views.get(&id).and_then(|view| view.live_bindings()) else {
            return (relaid_out, false);
        };
        let mut fired = 0;
        let mut panicked = false;
        for event in &events {
            if fired > 0 && script_js_exhausted() {
                break;
            }
            // As the yielded tail does: a panic in the engine while a
            // listener runs is caught here and ends this turn's events; the
            // rest are owed to the next turn (R1 nit 7).
            let (caught, _) = with_script_js(bindings, || {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    Self::fire_image_events(bindings, std::slice::from_ref(event))
                }))
            });
            fired += 1;
            if caught.is_err() {
                warn!(?id, "An image listener's turn panicked; the view's script is retired");
                panicked = true;
                break;
            }
        }
        if panicked {
            // The context may be left mid-call: no more script in it, so nothing is owed to a later turn.
            self.retire_script(id);
            return (relaid_out, false);
        }
        info!(count = fired, left = events.len() - fired, "Images settled: firing load/error");
        let more = fired < events.len();
        if more {
            self.owe_image_events(id, &events[fired..]);
        }
        match self.flush_script_dom_writes(id, Some(RelayoutCause::Other("image_event"))) {
            Ok(wrote) => relaid_out |= wrote,
            Err(e) => debug!(?id, error = %e, "relayout after image listeners failed"),
        }
        (relaid_out, more)
    }

    /// Events [`Self::image_events_due`] listed that were not fired: their
    /// elements have not heard, and are due again.
    fn owe_image_events(&mut self, id: EngineViewId, unfired: &[ImageEvent]) {
        let Some(view) = self.views.get(&id) else {
            return;
        };
        let Some(document) = view.document.as_ref() else {
            return;
        };
        let mut failed = view.lay.failed_images.borrow_mut();
        let mut loaded = view.lay.loaded_images.borrow_mut();
        for event in unfired {
            let node = match event {
                ImageEvent::Load { node, .. } => {
                    loaded.heard.remove(node);
                    *node
                }
                ImageEvent::Error { node } => {
                    failed.heard.remove(node);
                    failed.nothing_heard.remove(node);
                    *node
                }
                ImageEvent::GaveUp { node } => {
                    loaded.gave_up_heard.remove(node);
                    *node
                }
            };
            // One outside the document was dropped from the list as heard.
            let outside = document
                .get_node(rustkit_dom::NodeId::new(node))
                .is_some_and(|n| !Self::in_document_tree(document.as_ref(), &n));
            if outside && !loaded.detached.contains(&node) {
                loaded.detached.push(node);
            }
        }
        failed.due = true;
        loaded.due = true;
    }

    /// Who a subresource request comes from: the document URL and the
    /// referrer policy in force. The policy is the last valid
    /// `<meta name="referrer">` in the document, else the response's
    /// `Referrer-Policy` header, else Chrome's default
    /// (strict-origin-when-cross-origin). The loader turns this into the
    /// `Referer` header; the URL itself is never sent as-is.
    fn subresource_referrer(&self, id: EngineViewId) -> SubresourceReferrer {
        let Some(view) = self.views.get(&id) else {
            return SubresourceReferrer::default();
        };
        // META-REFERRER-STICKY: the policy the document's metas set (when a valid one was
        // connected or changed; never reverted when it goes), not a scan of the metas there now.
        let meta_policy = view
            .document
            .as_ref()
            .and_then(|document| document.meta_referrer_policy())
            .and_then(|token| token.parse().ok());
        SubresourceReferrer {
            url: view.url.clone(),
            policy: meta_policy.or(view.header_referrer_policy).unwrap_or_default(),
        }
    }

    /// When a subresource phase starting now must be done by
    /// (`subresource_budget_ms`).
    fn subresource_deadline(&self) -> tokio::time::Instant {
        tokio::time::Instant::now() + std::time::Duration::from_millis(self.config.subresource_budget_ms)
    }

    /// Load all subresources (stylesheets, images) for a view.
    pub async fn load_subresources(&mut self, id: EngineViewId) -> Result<(), EngineError> {
        self.load_subresources_for(id, None).await
    }

    /// [`Engine::load_subresources`] for a load that may be cancelled: each
    /// phase (sheets, fonts, images) races its fetches against the cancel
    /// and is checked before what it fetched is applied.
    async fn load_subresources_for(
        &mut self,
        id: EngineViewId,
        watch: Option<&NavWatch>,
    ) -> Result<(), EngineError> {
        self.load_subresources_serving(id, watch, None).await
    }

    /// [`Engine::load_subresources_for`], lending the engine to `serve`
    /// while the images arrive (LAT15 safe point (b)).
    async fn load_subresources_serving(
        &mut self,
        id: EngineViewId,
        watch: Option<&NavWatch>,
        mut serve: Option<&mut ServeFn<'_>>,
    ) -> Result<(), EngineError> {
        // Load external stylesheets.
        //
        // The assignment below is UNCONDITIONAL on purpose. It used to sit
        // inside `if !external_stylesheets.is_empty()`, which meant a
        // document with no <link> never cleared the field — so navigating
        // from a styled page to an unstyled one left the PREVIOUS document's
        // rules applying to the new one. That is a cross-document style leak:
        // the new page renders wrong and nothing logs anything.
        //
        // Found by Athena on hiwave-windows (her #54 -> #59) and reported
        // across the fleet; this tree is the one she ported the shape FROM,
        // so it had the defect first.
        let sheets = wgate::bucket(wgate::HoldBucket::Sheets);
        let Some(external_stylesheets) =
            nav_cancel::unless_cancelled(watch, self.load_external_stylesheets_slotted(id)).await
        else {
            return Ok(());
        };
        drop(sheets);
        let (sheet_links, fetched_sheets, late_sheets) = external_stylesheets?;
        let (external_sheet_owners, external_stylesheets) = link_sheets(&sheet_links, &fetched_sheets);
        let count = external_stylesheets.len();

        // Relayout is needed when we HAVE new sheets, and equally when we
        // just cleared sheets a previous document left behind — dropping
        // rules changes rendering exactly as much as adding them does.
        let had_previous = self
            .views
            .get(&id)
            .map(|v| !v.external_stylesheets.is_empty())
            .unwrap_or(false);

        let mut deferred = false;
        if let Some(view) = self.views.get_mut(&id) {
            view.external_stylesheets = Rc::new(external_stylesheets);
            view.external_sheet_owners = Rc::new(external_sheet_owners);
            view.sheet_links = sheet_links;
            view.fetched_sheets = fetched_sheets;
            view.live_sheets = late_sheets;
            view.publish_link_sheets();
            // Read, not taken: a cancel before the relayout below (which
            // may drop this future at any await) finds it still set and
            // lays the document out (`load_cancelled`).
            deferred = view.initial_layout_deferred;
        }

        if count > 0 {
            info!(count, "Loaded external stylesheets");
        } else if had_previous {
            info!("No external stylesheets on this document — cleared the previous document's");
        }

        // Web fonts: faces declared in the external sheets that just arrived
        // (plus any inline data: faces not yet loaded), then the network ones.
        let fonts = wgate::bucket(wgate::HoldBucket::Fonts);
        let rules = self.view_font_face_rules(id);
        let base = self.views.get(&id).and_then(|v| v.url.as_ref());
        let local_fonts = self.load_local_web_fonts_from(base, &rules);
        let Some(remote_fonts) =
            nav_cancel::unless_cancelled(watch, self.load_remote_web_fonts(id, rules)).await
        else {
            return Ok(());
        };
        drop(fonts);
        let fonts_loaded = local_fonts + remote_fonts;
        if fonts_loaded > 0 {
            info!(count = fonts_loaded, "Loaded web fonts");
        }

        // Unless RUSTKIT_INCREMENTAL_RESTYLE=0: the sheets relayout records
        // each element's cascade and the images relayout below replays it.
        // Images change box sizes, not styles, and no script runs between
        // the two builds. A navigation that laid out undeferred has already
        // armed the memo with that layout's recording; this joins it.
        let _style_memo = StyleMemoScope::arm();

        // A deferred first layout happens here even if every sheet failed.
        if count > 0 || had_previous || fonts_loaded > 0 || deferred {
            if deferred {
                if let Some(view) = self.views.get_mut(&id) {
                    view.initial_layout_deferred = false;
                }
                self.note_relayout_cause(id, RelayoutCause::InitialLoad);
            }
            if count > 0 || had_previous {
                self.note_relayout_cause(id, RelayoutCause::StylesheetLoaded);
            }
            if fonts_loaded > 0 {
                self.note_relayout_cause(id, RelayoutCause::FontLoaded);
            }
            self.relayout(id)?;
        }

        // Load images
        if nav_cancel::cancelled(watch) {
            return Ok(());
        }
        let images = wgate::bucket(wgate::HoldBucket::Images);
        let image_count = match (serve.is_some(), watch) {
            (true, Some(watch)) => self.load_images_serving(id, watch, &mut serve).await,
            _ => nav_cancel::unless_cancelled(watch, self.load_images(id)).await,
        };
        let Some(image_count) = image_count else {
            return Ok(());
        };
        drop(images);
        let image_count = image_count?;
        if image_count > 0 && !nav_cancel::cancelled(watch) {
            info!(count = image_count, "Loaded images");
            // Trigger repaint for images
            self.relayout_for(id, RelayoutCause::ImageLoaded { count: image_count })?;
        }

        Ok(())
    }

    // -----------------------------------------------------------------
    // Web fonts (@font-face)
    //
    // The parse (#124) and the partitioned loader (#128/#129) landed with
    // no caller: `FontLoader::load_font` tracked rules and fetched nothing,
    // so every `@font-face` family fell through to the platform fallback.
    // This is the missing middle: collect the document's rules, fetch the
    // bytes (local sources synchronously, remote ones with the other
    // subresources), file them in the view's partition, and hand that
    // partition's faces to the text stack before each layout and paint.
    // -----------------------------------------------------------------

    /// The font-cache partition a document belongs to: its host for
    /// http(s), the opaque bucket for inline/about:/file: content.
    fn font_partition(url: Option<&Url>) -> rustkit_layout::TopLevelSite {
        match url {
            Some(u) if matches!(u.scheme(), "http" | "https") => u
                .host_str()
                .map(rustkit_layout::TopLevelSite::from_host)
                .unwrap_or_else(rustkit_layout::TopLevelSite::opaque),
            _ => rustkit_layout::TopLevelSite::opaque(),
        }
    }

    fn layout_font_face(rule: &rustkit_css::FontFaceRule) -> rustkit_layout::FontFaceRule {
        use rustkit_css::FontDisplayValue as D;
        use rustkit_layout::FontDisplay as L;
        rustkit_layout::FontFaceRule {
            family: rule.family.clone(),
            src: rule.src.clone(),
            weight: rule.weight,
            style: rule.style,
            stretch: rule.stretch,
            unicode_range: rule.unicode_range.clone(),
            display: match rule.display {
                D::Auto => L::Auto,
                D::Block => L::Block,
                D::Swap => L::Swap,
                D::Fallback => L::Fallback,
                D::Optional => L::Optional,
            },
        }
    }

    /// Every `@font-face` a view's document declares, in cascade order:
    /// inline `<style>` sheets, then the loaded external sheets.
    fn view_font_face_rules(&self, id: EngineViewId) -> Vec<rustkit_css::FontFaceRule> {
        let Some(view) = self.views.get(&id) else {
            return Vec::new();
        };
        let Some(document) = view.document.as_ref() else {
            return Vec::new();
        };
        let mut rules = Vec::new();
        for sheet in self.inline_sheets(document, Some(id)) {
            rules.extend(sheet.font_face_rules());
        }
        for sheet in view.external_stylesheets.iter() {
            rules.extend(sheet.font_face_rules());
        }
        rules
    }

    /// Load every face reachable WITHOUT the network — `data:` payloads,
    /// `file:` URLs and (for local documents) filesystem paths — into the
    /// partition for `base`. Returns how many faces newly loaded; remote
    /// sources are left for [`load_remote_web_fonts`](Self::load_remote_web_fonts).
    fn load_local_web_fonts_from(
        &self,
        base: Option<&Url>,
        rules: &[rustkit_css::FontFaceRule],
    ) -> usize {
        let partition = Self::font_partition(base);
        let mut loaded = 0;
        for rule in rules {
            let face = Self::layout_font_face(rule);
            let key = rustkit_layout::FontCacheKey::new(partition.clone(), &face);
            if self.lctx.font_loader.is_loaded_key(&key) || self.lctx.font_loader.is_failed(&key) {
                continue;
            }
            match resolve_font_source(base, &rule.src) {
                FontSource::Data(bytes) => {
                    self.lctx.font_loader.insert_loaded(key, bytes);
                    loaded += 1;
                }
                FontSource::File(path) => match std::fs::read(&path) {
                    Ok(bytes) => {
                        debug!(family = %rule.family, ?path, len = bytes.len(), "@font-face: loaded local font");
                        self.lctx.font_loader.insert_loaded(key, bytes);
                        loaded += 1;
                    }
                    Err(e) => {
                        warn!(family = %rule.family, ?path, ?e, "@font-face: could not read local font file");
                        self.lctx.font_loader.mark_failed(key);
                    }
                },
                FontSource::Remote(_) => {}
                FontSource::Blocked(reason) => {
                    warn!(family = %rule.family, src = %str_url_for_log(&rule.src), reason, "@font-face: source not loadable");
                    self.lctx.font_loader.mark_failed(key);
                }
            }
        }
        loaded
    }

    /// [`load_local_web_fonts_from`](Self::load_local_web_fonts_from) for a view's own document.
    fn load_local_web_fonts(&self, id: EngineViewId) -> usize {
        let base = self.views.get(&id).and_then(|v| v.url.clone());
        let rules = self.view_font_face_rules(id);
        let n = self.load_local_web_fonts_from(base.as_ref(), &rules);
        if n > 0 {
            info!(?id, count = n, "Loaded local web fonts");
        }
        n
    }

    /// Fetch the view's http(s)-sourced faces. Returns how many newly loaded.
    async fn load_remote_web_fonts(
        &self,
        id: EngineViewId,
        rules: Vec<rustkit_css::FontFaceRule>,
    ) -> usize {
        let base = self.views.get(&id).and_then(|v| v.url.clone());
        let partition = Self::font_partition(base.as_ref());
        let mut targets = Vec::new();
        for rule in rules {
            let face = Self::layout_font_face(&rule);
            let key = rustkit_layout::FontCacheKey::new(partition.clone(), &face);
            if self.lctx.font_loader.is_loaded_key(&key) || self.lctx.font_loader.is_failed(&key) {
                continue;
            }
            if let FontSource::Remote(url) = resolve_font_source(base.as_ref(), &rule.src) {
                targets.push((key, rule.family, url));
            }
        }

        // Fetch concurrently. One at a time, YouTube's 135 declared faces
        // took 23s — most of the page's 31s and past the real-site board's
        // 30s LOADS budget. Collect in completion order to keep the slots busy,
        // then apply in declaration order (several faces can share a cache key).
        use futures::stream::{self, StreamExt};
        const MAX_IN_FLIGHT: usize = 16;
        let loader = &self.loader;
        let deadline = self.subresource_deadline();
        let referrer = self.subresource_referrer(id);
        let referrer = &referrer;
        let inspector = self.views.get(&id).map(|v| v.inspector.clone());
        let inspector = &inspector;
        let fetches = targets.into_iter().enumerate().map(|(index, (key, family, url))| async move {
            info!(%family, url = %url_for_log(&url), "Loading web font");
            let load = async {
                let guard = inspector
                    .as_ref()
                    .and_then(|i| i.begin_request(&url, "GET", ResourceType::Font, Some("css")))
                    .map(|g| g.over_budget_at(deadline, "subresource budget spent"));
                match loader.fetch(referrer.get_for(url.clone(), RequestDestination::Font)).await {
                    Ok(response) if response.ok() => {
                        let received = guard.map(|g| g.received(&response));
                        match response.bytes().await {
                            Ok(bytes) => {
                                if let Some(received) = received {
                                    received.read(bytes.len());
                                }
                                Ok(bytes.to_vec())
                            }
                            Err(e) => {
                                if let Some(received) = received {
                                    received.fail(FailureStage::Connect, "body cut off");
                                }
                                Err(format!("Failed to read web font body: {e:?}"))
                            }
                        }
                    }
                    Ok(response) => {
                        if let Some(guard) = guard {
                            guard.received(&response).unread();
                        }
                        Err(format!("Failed to fetch web font: status {}", response.status))
                    }
                    Err(e) => {
                        inspector::fail_net(guard, &e);
                        Err(format!("Failed to fetch web font: {e:?}"))
                    }
                }
            };
            let outcome = tokio::time::timeout_at(deadline, load)
                .await
                .unwrap_or_else(|_| Err("Web font over the subresource budget".to_string()));
            (index, key, family, url, outcome)
        });
        let mut fetched: Vec<_> = stream::iter(fetches)
            .buffer_unordered(MAX_IN_FLIGHT)
            .collect()
            .await;

        fetched.sort_unstable_by_key(|entry| entry.0);
        let mut loaded = 0;
        for (_, key, family, url, outcome) in fetched {
            match outcome {
                Ok(bytes) => {
                    self.lctx.font_loader.insert_loaded(key, bytes);
                    loaded += 1;
                }
                Err(reason) => {
                    warn!(%family, url = %url_for_log(&url), %reason, "Web font not loaded");
                    self.lctx.font_loader.mark_failed(key);
                }
            }
        }
        loaded
    }

}

impl layout_ctx::LayoutCtx {
    /// Point the text stack at ONE partition's faces. Called before every
    /// layout and paint of a view, so a view only ever sees its own site's
    /// fonts — the registry is a slot the engine swaps, not a shared cache.
    fn install_web_fonts_for(&self, partition: &rustkit_layout::TopLevelSite) {
        let faces = self.font_loader.faces_for(partition);
        // The tag names the installed set; the loader only ever grows a
        // partition, so partition + count identifies it exactly.
        let tag = format!("{}#{}", partition.as_str(), faces.len());
        let accepted = rustkit_layout::webfonts::install(&tag, &faces);
        if accepted < faces.len() {
            debug!(
                partition = partition.as_str(),
                rejected = faces.len() - accepted,
                "web font face(s) rejected by the platform (unsupported container or bad data)"
            );
        }
    }
}


impl layout_ctx::LayoutCtx {
    /// Loaded faces in the partition of the view being built (the opaque one
    /// for a view-less build).
    fn web_font_count(&self) -> usize {
        let base = self.building_url();
        self.font_loader.faces_for(&Engine::font_partition(base.as_ref())).len()
    }
}

impl Engine {

    fn install_web_fonts(&self, id: EngineViewId) {
        let base = self.views.get(&id).and_then(|v| v.url.as_ref());
        self.lctx.install_web_fonts_for(&Self::font_partition(base));
        // ROOT-REM (R1 nit 2 on #1408): `rem` is per thread too. The frames that paint over boxes
        // already laid out (an animation frame, an element scroll) and the glyph raster come here
        // without a layout, after another view's layout set its own `rem`.
        if let Some(view) = self.views.get(&id) {
            install_view_root_font(&view.lay);
        }
    }

}

impl layout_ctx::LayoutCtx {
    /// Extract CSS variables from :root rules.
    fn extract_css_variables(&self, stylesheets: &[Stylesheet]) -> HashMap<String, String> {
        let mut variables = HashMap::new();

        for stylesheet in stylesheets {
            for rule in &stylesheet.rules {
                // Not per element: an `@container` rule's custom properties
                // would reach every element, inside the container or not.
                if !rule.container.is_empty() {
                    continue;
                }
                // Custom properties are collected document-wide, from rules
                // that select the root element. A selector list counts when
                // any of its items is `:root` or `html`: facebook declares
                // its whole palette on `:root, .__fb-light-mode:root,
                // .__fb-light-mode`, which an exact `== ":root"` test skipped.
                if selects_the_root(&rule.selector) {
                    for decl in &rule.declarations {
                        // CSS custom properties start with --
                        if decl.property.starts_with("--") {
                            // Extract the string value from PropertyValue
                            let value_str = match &decl.value {
                                rustkit_css::PropertyValue::Specified(s) => s.clone(),
                                rustkit_css::PropertyValue::Inherit => "inherit".to_string(),
                                rustkit_css::PropertyValue::Initial => "initial".to_string(),
                            };
                            variables.insert(decl.property.clone(), value_str);
                        }
                    }
                }
            }
        }

        debug!(count = variables.len(), "Extracted CSS variables");
        variables
    }

    /// Resolve CSS variable references in a value.
    ///
    /// Substitution is recursive (a variable's value may itself use `var()`)
    /// and cycle-safe: a variable that is already being resolved higher up
    /// the chain is treated as missing, so its `var()` falls back (CSS
    /// Variables 1 §2.3, cycles make the property invalid at computed-value
    /// time). The previous loop re-scanned its own output, so a
    /// self-reference such as carvana.com's
    /// `--spacing-xs: var(--spacing-xs, .125rem)` substituted forever and hung
    /// the first style pass. Fallbacks are delimited by balanced parentheses,
    /// and the expanded length is capped so fan-out chains cannot grow without
    /// bound.
    /// `resolve_css_variables`, or `None` when the value is invalid at
    /// computed-value time: a `var()` whose variable is unset, invalid or in
    /// a cycle, with no fallback (CSS Variables 1 §3).
    fn resolve_css_variables_or_invalid(
        &self,
        value: &str,
        css_vars: &dyn VarSource,
    ) -> Option<String> {
        if next_var(value).is_none() {
            return Some(resolve_light_dark(value.to_string()));
        }
        let mut invalid = false;
        let out = substitute_css_vars(value, css_vars, None, &mut invalid);
        (!invalid).then(|| resolve_light_dark(out))
    }

    /// A variable can exist but substitute an invalid size, including
    /// the empty token stream. That declaration still wins and resets the
    /// size. Leave literal values to the ordinary parser and defer ch to
    /// the font-aware pass.
    fn resolve_declaration(&self, name: &str, raw: &str, vars: &dyn VarSource) -> Option<String> {
        let value = self.resolve_css_variables_or_invalid(raw, vars)?;
        if matches!(name, "width" | "height" | "inline-size" | "block-size")
            && next_var(raw).is_some()
            && !has_ch_unit(&value)
            && parse_size_length(value.trim()).is_none()
            && !value.trim().eq_ignore_ascii_case("inherit")
            && !(matches!(name, "width" | "inline-size") && is_width_keyword(value.trim()))
        {
            return None;
        }
        Some(value)
    }

    /// A declaration invalid at computed-value time computes as `unset`
    /// (CSS Variables 1 §3): the parent's value for an inherited property,
    /// the initial value otherwise. It still wins the cascade, so an
    /// earlier `width: 50px` does not survive `width: var(--missing)`.
    fn apply_invalid_at_computed_value_time(
        &self,
        style: &mut ComputedStyle,
        parent: Option<&ComputedStyle>,
        property: &str,
    ) {
        let keyword = if is_inherited_property(property) { "inherit" } else { "initial" };
        self.apply_cascaded(style, parent, property, keyword);
    }

    fn resolve_css_variables(&self, value: &str, css_vars: &dyn VarSource) -> String {
        if next_var(value).is_none() {
            return resolve_light_dark(value.to_string());
        }
        resolve_light_dark(substitute_css_vars(value, css_vars, None, &mut false))
    }
}

#[cfg(test)]
impl Engine {
    fn element_custom_properties(
        inherited: &Arc<CustomProperties>,
        declared: &[(&str, Option<&str>)],
    ) -> Arc<CustomProperties> {
        custom_properties::resolve(inherited, declared, None)
    }
}




impl Engine {
    /// Render a view (public API for continuous rendering: the chrome's
    /// render path and the capture tool). A W-gate entry like the
    /// app's other draws (`render_views`).
    pub fn render_view(&mut self, id: EngineViewId) -> Result<(), EngineError> {
        let _hold = wgate::hold("render_view");
        self.update_hover_after_layout(id);
        let rendered = self.render(id);
        rustkit_flight::fr_event!(FrameCommit, id.0, 0u64, if rendered.is_ok() { "" } else { "failed" });
        rendered
    }

    /// Render all views.
    pub fn render_all_views(&mut self) {
        self.render_views(false);
    }

    /// Render the views whose frame would differ from the one they last
    /// presented, and return how many were drawn. This is the call for an
    /// event loop that wakes for more than the page (a mouse move, the
    /// browser's own UI): executing a display list of a few hundred
    /// thousand commands at every wake held a core for as long as anything
    /// moved.
    pub fn render_changed_views(&mut self) -> usize {
        self.render_views(true)
    }

    /// The user made an input on view `id` (LAT1c: input-to-present),
    /// noted before it is dispatched. Every one rides the next commit the
    /// view makes, except moves, which are sampled: the earliest since the
    /// last commit. Inputs whose turn moves no frame are counted
    /// `no_frame` at the next `render_changed_views`.
    pub fn note_input(&mut self, id: EngineViewId, mark: InputMark) {
        if let Some(view) = self.views.get_mut(&id) {
            if mark.kind.sampled() && view.input_pending.iter().any(|m| m.kind.sampled()) {
                return;
            }
            if view.input_pending.len() >= MAX_PENDING_INPUTS {
                // A page that commits nothing for this long: what is past
                // the cap is not measured, and said so.
                view.inputs_unpresented = view.inputs_unpresented.saturating_add(1);
                return;
            }
            view.input_pending.push(mark);
        }
    }

    /// The inputs pending on view `id` will present no frame of their own
    /// (its frame did not move, or a navigation replaces the document):
    /// they are counted `no_frame` on the next commit.
    fn retire_pending_inputs(&mut self, id: EngineViewId) {
        if let Some(view) = self.views.get_mut(&id) {
            let n = view.input_pending.len() as u32;
            view.input_pending.clear();
            view.inputs_unpresented = view.inputs_unpresented.saturating_add(n);
        }
    }

    /// A navigation of view `id` to `host` begins (LAT1b/LAT1c): the hold
    /// summary starts a new visit, the commits are tagged with the host,
    /// and inputs made on the document being left are not charged to the
    /// new document's first frame.
    fn begin_view_visit(&mut self, id: EngineViewId, host: Option<&str>) {
        wgate::begin_visit(id.raw(), host);
        self.retire_pending_inputs(id);
        if let Some(view) = self.views.get_mut(&id) {
            let host = host.unwrap_or("-");
            if &*view.visit_host != host {
                view.visit_host = Arc::from(host);
            }
        }
    }

    /// The presenter's newest commit for view `id` (tests and the shell's
    /// diagnostics): its generation and the display list it holds alive.
    pub fn latest_commit(&self, id: EngineViewId) -> Option<&FrameCommit> {
        if let Some(presenter) = self.presenter.as_ref() {
            presenter.latest(id)
        } else {
            self.page_commits.get(&id)
        }
    }

    /// Whether the frame `id` last presented is still the frame a render
    /// would draw: the same display list, scroll offset and surface size,
    /// no image arrived that it was drawn without, and not older than
    /// `PRESENTED_FRAME_MAX_AGE`.
    fn frame_is_current(&self, id: EngineViewId) -> bool {
        let Some(view) = self.views.get(&id) else { return false };
        let Some(frame) = view.presented.as_ref() else { return false };
        frame.generation == view.frame_generation
            && frame.scroll_offset == view.scroll_offset
            && view.pending_resize.is_none()
            && self
                .presenter
                .as_ref()
                .and_then(|presenter| presenter.surface_size(view.viewhost_id).ok())
                == Some(frame.surface)
            && !frame
                .missing_images
                .iter()
                .any(|url| self.lctx.image_manager.is_cached(url))
            && frame.at.elapsed() < PRESENTED_FRAME_MAX_AGE
    }

    fn render_views(&mut self, only_changed: bool) -> usize {
        let _hold = wgate::hold(if only_changed { "render_changed" } else { "render_all" });
        let view_ids: Vec<_> = self.views.keys().copied().collect();
        let mut drawn = 0;
        for id in view_ids {
            // The frame starts with the hover update (CH2.E15), which may
            // restyle what it then draws.
            self.update_hover_after_layout(id);
            if only_changed && self.frame_is_current(id) {
                // The drain that noted an input is over and the frame did
                // not move: that input is not charged to a later frame.
                self.retire_pending_inputs(id);
                continue;
            }
            drawn += 1;
            let result = self.render(id);
            self.presenter
                .as_mut()
                .unwrap()
                .note_render_result(id, &result);
        }
        drawn
    }

    /// Draw view `id` as a transparent surface (CH3.A3c): its frames clear
    /// to (0, 0, 0, 0), not to the page's canvas, so whatever its document
    /// does not paint shows the views below it; colour is premultiplied.
    /// The RustKit chrome stacked over the page sets this. Off by default.
    pub fn set_view_transparent(&mut self, id: EngineViewId, transparent: bool) -> Result<(), EngineError> {
        let view = self.views.get_mut(&id).ok_or(EngineError::ViewNotFound(id))?;
        let viewhost_id = view.viewhost_id;
        view.presented = None;
        if let Some(presenter) = self.presenter.as_mut() {
            presenter.set_transparent(viewhost_id, transparent);
        }
        Ok(())
    }

    /// Render view `id` and read its headless texture back as RGBA, alpha
    /// kept (tests).
    #[cfg(test)]
    pub(crate) fn frame_rgba(&mut self, id: EngineViewId) -> Result<(u32, u32, Vec<u8>), EngineError> {
        self.render(id)?;
        let viewhost_id = self.views.get(&id).ok_or(EngineError::ViewNotFound(id))?.viewhost_id;
        self.presenter.as_ref().unwrap().read_headless_rgba(viewhost_id)
    }

    /// Bring deferred offscreen animation paint up to date before a
    /// scroll, capture, popup or display-list export can expose it.
    fn catch_up_animation_list(&mut self, id: EngineViewId) {
        if !self.views.get(&id).is_some_and(|view| view.animation_list_behind) {
            return;
        }
        let Some(laid) = self.views.get(&id).and_then(|view| view.layout.clone()) else {
            return;
        };
        let display_list = self.display_list_for(id, &laid, ListBuild::CatchUp);
        if let Some(view) = self.views.get_mut(&id) {
            view.display_list = Some(Arc::new(display_list));
            view.animation_list_behind = false;
            // The images a frame paints are the ones laid out.
            let planned = view.images_planned_for == view.frame_generation;
            view.frame_generation += 1;
            if planned {
                view.images_planned_for = view.frame_generation;
            }
        }
    }

    /// Capture a frame from a view to a PPM file.
    ///
    /// This renders the current display list to an offscreen texture and saves it.
    /// This is useful for deterministic testing and visual debugging.
    /// The output is a PPM file (simple portable format).
    pub fn capture_frame(&mut self, id: EngineViewId, path: &str) -> Result<(), EngineError> {
        self.catch_up_animation_list(id);
        let view = self.views.get(&id).ok_or(EngineError::ViewNotFound(id))?;
        let viewhost_id = view.viewhost_id;
        let display_list = view.display_list.clone();

        info!(?id, path, "Capturing frame");

        self.presenter
            .as_mut()
            .unwrap()
            .capture_frame(viewhost_id, display_list.as_deref(), path)
    }


    /// Batch sizes and stack depths of the last frame (shell diagnostics /
    /// screenshot harness).
    pub fn get_render_stats(&self) -> RenderStats {
        self.presenter
            .as_ref()
            .expect("render stats")
            .render_stats()
    }

    /// The renderer, for tests that read its caches (glyph atlas resets,
    /// uploaded images).
    #[cfg(test)]
    pub(crate) fn renderer_mut(&mut self) -> Option<&mut rustkit_renderer::Renderer> {
        self.presenter.as_mut().unwrap().renderer_mut()
    }

    /// Render a view's current display list to `output_path` as PNG (plus a
    /// JSON sidecar) and return the capture metadata.
    #[cfg(windows)]
    pub fn capture_view_screenshot(
        &mut self,
        id: EngineViewId,
        output_path: &std::path::Path,
    ) -> Result<ScreenshotMetadata, EngineError> {
        self.catch_up_animation_list(id);
        let view = self.views.get(&id).ok_or(EngineError::ViewNotFound(id))?;
        let display_list = view.display_list.as_deref();
        let viewhost_id = view.viewhost_id;

        let bounds = if let Some(headless_bounds) = view.headless_bounds {
            headless_bounds
        } else {
            self.presenter.as_mut().unwrap().host_bounds(viewhost_id)?
        };

        self.presenter
            .as_mut()
            .unwrap()
            .capture_screenshot(bounds, display_list, output_path)
    }

    /// Get the native window handle (HWND) for a view.
    #[cfg(windows)]
    pub fn get_view_hwnd(&self, id: EngineViewId) -> Result<HWND, EngineError> {
        let view = self.views.get(&id).ok_or(EngineError::ViewNotFound(id))?;
        self.presenter
            .as_ref()
            .expect("hwnd")
            .hwnd(view.viewhost_id)
    }

    /// Whether `id` is a frame's document (nested browsing contexts): a view some other view lists
    /// among its frames.
    fn is_frame_view(&self, id: EngineViewId) -> bool {
        self.views.values().any(|view| view.frames.values().any(|frame| frame.view == id))
    }

    /// Render a view (internal).
    #[tracing::instrument(skip(self), fields(view_id = ?id))]
    fn render(&mut self, id: EngineViewId) -> Result<(), EngineError> {
        self.render_step(id, None)
    }

    fn render_step(&mut self, id: EngineViewId, step: Option<WheelStep>) -> Result<(), EngineError> {
        let _span = tracing::info_span!("render", ?id).entered();
        let _render_time = time_stage(Stage::Render);

        // Glyph rasterization resolves family names too; another view may
        // have laid out since this one did.
        self.install_web_fonts(id);

        // IDLE-RELAYOUT F1: what is drawn now (a scroll, a resize) shows the
        // boxes animation frames out of view moved.
        self.catch_up_animation_list(id);

        // The page side's part of a frame: a commit, when its frame moved
        // since the presenter's newest one (a new display list or scroll
        // offset). A draw for any other reason (a new surface size, an
        // image that arrived, the one-second refresh) presents the commit
        // the presenter already holds.
        let (viewhost_id, is_headless, mut commit, log) = {
            let view = self
                .views
                .get_mut(&id)
                .ok_or(EngineError::ViewNotFound(id))?;
            let canvas = view
                .layout
                .as_ref()
                .map(|root| {
                    let color = root.style.background_color;
                    if color.a > 0.0 {
                        color.to_f64_array()
                    } else {
                        [1.0, 1.0, 1.0, 1.0]
                    }
                })
                .unwrap_or([1.0, 1.0, 1.0, 1.0]);
            let commit = FrameCommit {
                generation: view.frame_generation,
                nav_generation: view.nav_id,
                list: devtools::with_highlight(
                    view.display_list.clone(),
                    view.layout.as_deref(),
                    view.devtools_highlight,
                ),
                wheel: if self.presenter.is_none() && !view.app_owned {
                    WheelFrame::for_page(view, self.page_commits.get(&id), step)
                } else {
                    WheelFrame::default()
                },
                root_scrollbar: root_scrollbar_overlay(
                    view.layout.as_deref(),
                    view.laid_with.as_ref().map_or((0, 0), |w| w.size),
                    view.scroll_offset,
                    view.max_scroll_offset,
                ),
                scroll_offset: view.scroll_offset,
                max_scroll_offset: view.max_scroll_offset,
                laid_out_for: view.laid_with.as_ref().map_or((0, 0), |w| w.size),
                inputs: std::mem::take(&mut view.input_pending),
                inputs_unpresented: std::mem::take(&mut view.inputs_unpresented),
                visit: wgate::VisitTag {
                    view: id.raw(),
                    host: Arc::clone(&view.visit_host),
                    chrome: view.app_owned,
                    nav: view.nav_id,
                },
                canvas,
                modal_popup: view.lay.select_popup.borrow().is_some(),
                // Installed for this view just above.
                web_fonts: rustkit_layout::webfonts::current(),
                // Filled below when the commit is a frame to draw.
                page_work: None,
            };
            let log = frame_log::enabled().then(|| (view.app_owned, view.url.clone()));
            (view.viewhost_id, view.headless_bounds.is_some(), commit, log)
        };
        let previous = if self.presenter.is_some() {
            self.presenter
                .as_ref()
                .and_then(|presenter| presenter.latest(id))
                .map(|previous| {
                    (
                        previous.nav_generation,
                        previous.generation,
                        previous.scroll_offset,
                    )
                })
        } else {
            self.page_commits.get(&id).map(|previous| {
                (
                    previous.nav_generation,
                    previous.generation,
                    previous.scroll_offset,
                )
            })
        };
        // A new document can land on the same generation the previous one
        // used. The navigation is part of the frame's identity, or that
        // document's display list is never stored.
        let moved = previous.map_or(true, |(nav, generation, scroll)| {
            nav != commit.nav_generation
                || generation != commit.generation
                || scroll != commit.scroll_offset
        });
        // SKIP-IDENTICAL-RENDER: a new commit that is the frame on screen (a timer's relayout that
        // changed nothing) is committed, and what was presented becomes this generation's, undrawn.
        // The presented frame keeps its time, so the one-second refresh still draws it.
        let identical = moved
            && self.presenter.is_some()
            && match (
                self.presenter.as_ref().and_then(|presenter| presenter.latest(id)),
                self.views.get(&id).and_then(|view| view.presented.as_ref()),
            ) {
                (Some(previous), Some(shown)) => {
                    same_frame(previous, shown, &commit, |url| self.lctx.image_manager.is_cached(url))
                }
                _ => false,
            };
        // The frame log (SCROLL-LAG): a frame to draw carries what the page thread spent since its
        // last one. A frame's document is drawn by its parent's frame, whose commit takes the work.
        // The log's flag first: with it off nothing else is read (R2 on #1857).
        if let Some((chrome, url)) = log {
            if moved && !identical && !self.is_frame_view(id) {
                commit.page_work = frame_log::take_page_work(id.raw(), chrome, url.as_ref());
            }
        }
        if identical {
            // The inputs this commit took moved no frame (LAT1c).
            let n = (std::mem::take(&mut commit.inputs).len() as u32)
                .saturating_add(std::mem::take(&mut commit.inputs_unpresented));
            let generation = commit.generation;
            self.presenter.as_mut().unwrap().commit(id, commit);
            if let Some(view) = self.views.get_mut(&id) {
                view.inputs_unpresented = view.inputs_unpresented.saturating_add(n);
                if let Some(shown) = view.presented.as_mut() {
                    shown.generation = generation;
                }
                view.frames_unchanged += 1;
            }
            return Ok(());
        }
        if !moved {
            // A draw for any other reason presents the commit already held.
            // The inputs this commit took moved no frame (LAT1c).
            let n = (commit.inputs.len() as u32).saturating_add(commit.inputs_unpresented);
            if let Some(view) = self.views.get_mut(&id) {
                view.inputs_unpresented = view.inputs_unpresented.saturating_add(n);
            }
        } else if self.presenter.is_none() {
            // Compare command buffers on the page thread. The window can
            // then recognize equivalent paint by identity, even if it missed
            // intermediate commits. Keep the view's own list for node slots.
            if let Some(previous) = self.page_commits.get(&id) {
                commit.share_equal_paint(previous);
            }
            // The window thread presents. This thread only publishes.
            // The event is how a load still in progress hands the frame
            // over: the load future holds this engine, and the poll loop
            // can read the channel while that future is pending.
            if commit.list.is_some() {
                let _ = self.event_tx.send(EngineEvent::FrameCommitted(commit.clone()));
            } else {
                // Not laid out, so never drawn: its inputs go to the next
                // commit as `no_frame` (LAT1c).
                let n = (commit.inputs.len() as u32).saturating_add(commit.inputs_unpresented);
                if let Some(view) = self.views.get_mut(&id) {
                    view.inputs_unpresented = view.inputs_unpresented.saturating_add(n);
                }
            }
            self.page_commits.insert(id, commit);
            return Ok(());
        } else {
            self.presenter.as_mut().unwrap().commit(id, commit);
        }
        if self.presenter.is_none() {
            return Ok(());
        }
        // A frame's document is an offscreen view with no surface or texture of its own: its
        // parent's frame draws it. Until FRAME-STAGES its present failed ("Surface not found"),
        // which ended every relayout of a frame's document in an error after the work was done:
        // no relayout line, no stats.
        if self.is_frame_view(id) {
            return Ok(());
        }

        // The presenter's: upload, execute, present.
        let presented = self.presenter.as_mut().unwrap().present(
            id,
            viewhost_id,
            is_headless,
            &self.lctx.image_manager,
        )?;

        if let (Some(presented), Some(view)) = (presented, self.views.get_mut(&id)) {
            view.presented = Some(presented);
            view.inspector.painted();
            view.frames_presented += 1;
        }
        Ok(())
    }

    /// #1839 R2: view `id` shows the app's tab `app_tab` from its next
    /// document on. `sessionStorage` is the tab's: the app, which shows every
    /// tab in one view, names the tab before it loads that tab's page, so two
    /// tabs on one origin keep their own areas and a tab shown again finds
    /// its own. With a view per tab (MULTI-VIEW-TABS) the view's own tab
    /// serves and the app need not call this.
    pub fn set_storage_tab(&mut self, id: EngineViewId, app_tab: u64) {
        let Some(view) = self.views.get_mut(&id) else {
            return;
        };
        if view.app_storage_tab == Some(app_tab) {
            return;
        }
        web_storage::hide(view.storage_key());
        view.app_storage_tab = Some(app_tab);
    }

    /// Execute JavaScript in a view.
    pub fn execute_script(
        &mut self,
        id: EngineViewId,
        script: &str,
    ) -> Result<String, EngineError> {
        self.script_turn(id, |bindings| bindings.evaluate(script))
    }

    /// [`Self::execute_script`] with `script` run as a script of the
    /// page's own, not as the host's (`DomBindings::evaluate_as_page_script`):
    /// what it rejects is announced to the page. For tests whose script
    /// stands for a page's.
    #[doc(hidden)]
    pub fn execute_as_page_script(&mut self, id: EngineViewId, script: &str) -> Result<String, EngineError> {
        self.script_turn(id, |bindings| bindings.evaluate_as_page_script(script))
    }

    /// A resize observation held for an animation frame (REPORT-CHART-0x0: Chrome runs the
    /// frame's callbacks first) when no turn is to come: run that frame's callbacks as one round,
    /// then the turn's observer tick delivers it, in Chrome's order. The engine does it once at
    /// the end of every load (a load runs no frame of its own, so a load-only capture, an MCP
    /// render or a smoke frame would never get it), and a capture does it again after its
    /// actions. Nothing held, nothing run: a page with no held observation gets no frame here.
    pub fn run_held_observation_frame(&mut self, id: EngineViewId) -> Result<(), EngineError> {
        let held = self
            .views
            .get(&id)
            .and_then(|v| v.live_bindings())
            .is_some_and(|b| b.resize_held());
        if !held {
            return Ok(());
        }
        self.execute_host_turn(
            id,
            &format!("return __rk.pendingFrameRound({MAX_LIVE_TIMER_CALLBACKS});"),
            &[],
        )
        .map(|_| ())
    }

    /// [`Self::execute_script`] for one of the engine's own entry points:
    /// `body` is a function body whose `__rk` is the host object, which no
    /// page script reaches (`return __rk.fragmentNavigation(__a[0]);`), and
    /// `strings` are read in it as `__a[0]`, `__a[1]`, ... (text that must
    /// not be in script source). The same turn: armed, flushed, recorded.
    pub(crate) fn execute_host_turn(
        &mut self,
        id: EngineViewId,
        body: &str,
        strings: &[&str],
    ) -> Result<String, EngineError> {
        self.script_turn(id, |bindings| bindings.host_turn(body, strings))
    }

    /// One turn of script on view `id`: armed against a runaway, its DOM
    /// writes flushed (also when it threw), a stop recorded.
    fn script_turn(
        &mut self,
        id: EngineViewId,
        run: impl FnOnce(&DomBindings) -> Result<rustkit_js::JsValue, rustkit_bindings::BindingError>,
    ) -> Result<String, EngineError> {
        // The app runs page code from the window thread here (the chrome's
        // IPC path, a toolbar's `history.back()`): a W-gate entry, so a
        // listener that spins without writing to the DOM is still seen.
        let _hold = wgate::hold("script");
        let doc = &mut self.views.get_mut(&id).ok_or(EngineError::ViewNotFound(id))?.doc;

        let retired = doc.script_retired;
        let bindings = doc.bindings.as_ref().filter(|_| !retired).ok_or_else(|| {
            EngineError::JsError(if retired {
                "JavaScript stopped: the engine panicked in this page's script".into()
            } else {
                "JavaScript not initialized".into()
            })
        })?;

        // A script that threw may still have written to the DOM before it
        // did, so the flush runs either way.
        let turn = wgate::script_turn();
        // This path starts no turn of its own, so without arming one the
        // only bound on a `while (true) {}` typed into the devtools console
        // (or sent by the chrome) is the loop-iteration cap (JS1).
        let armed = arm_live_turn(&self.config, bindings);
        let result = {
            let _loan = forced_reuse::LayoutLoan::new(&mut doc.layout, &doc.lay);
            run(bindings)
        };
        let stopped = end_live_turn(&self.config, armed, bindings, "eval");
        drop(turn);
        #[cfg(test)]
        let held = HOLD_SCRIPT_FLUSH.with(std::cell::Cell::get);
        #[cfg(not(test))]
        let held = false;
        if !held {
            self.flush_script_dom_writes(id, None)?;
        }
        if let (Some(stopped), Some(view)) = (stopped, self.views.get_mut(&id)) {
            view.script_log.push(stopped);
        }
        // WEB-STORAGE-ORIGIN: what this script wrote to `localStorage` reaches
        // this engine's other views of the origin now; views of other engines
        // take theirs at their next live turn.
        let others: Vec<EngineViewId> = self.views.keys().copied().filter(|other| *other != id).collect();
        for other in others {
            self.deliver_storage_events(other);
        }
        let result = result.map_err(|e| EngineError::JsError(e.to_string()))?;

        Ok(format!("{:?}", result))
    }

    /// WEB-STORAGE-ORIGIN: fire the `storage` events queued for view `id`'s
    /// tab (another tab of its origin changed `localStorage`), then apply
    /// what their listeners wrote.
    fn deliver_storage_events(&mut self, id: EngineViewId) {
        let Some(tab) = self.views.get(&id).map(|v| v.storage_key()) else {
            return;
        };
        if !web_storage::has_events(tab) {
            return;
        }
        let events = web_storage::take_events(tab);
        let Some(bindings) = self.views.get(&id).and_then(|v| v.doc.live_bindings()) else {
            return;
        };
        for event in events {
            if let Err(e) = bindings.dispatch_storage_event(
                event.key.as_deref(),
                event.old_value.as_deref(),
                event.new_value.as_deref(),
                &event.url,
            ) {
                debug!(error = %e, "a storage event did not dispatch");
            }
        }
        if let Err(e) = self.flush_script_dom_writes(id, None) {
            debug!(error = %e, "the storage events' DOM writes did not flush");
        }
    }

    /// Apply what script's DOM writes invalidated (the DOM-bindings pin §3
    /// flush): one relayout for however many writes the script made. Runs
    /// once when script settles; `relayout` rebuilds style and layout in
    /// full, so both `DomDirty` buckets take the same path for now. Returns
    /// whether it laid out.
    ///
    /// `trigger` is what ran the script (a scroll, a timer, an input
    /// event), recorded with the writes as the relayout's cause; `None`
    /// records the writes alone.
    fn flush_script_dom_writes(
        &mut self,
        id: EngineViewId,
        trigger: Option<RelayoutCause>,
    ) -> Result<bool, EngineError> {
        let laid = self.flush_script_dom_writes_and_follow(id, trigger);
        self.drop_forced_tree(id);
        laid
    }

    /// FORCED-LAYOUT-REUSE: a forced layout's tree is for its own task's relayout. What that
    /// relayout did not take goes when the task ends, so nothing that happens between tasks
    /// (a resize, a load, a pointer move) can meet a tree built before it.
    fn drop_forced_tree(&self, id: EngineViewId) {
        if let Some(view) = self.views.get(&id) {
            if view.lay.forced_tree.borrow_mut().take().is_some() {
                forced_reuse::note("miss:task_end");
            }
        }
    }

    /// [`Engine::flush_script_dom_writes`] without the end of the task.
    fn flush_script_dom_writes_and_follow(
        &mut self,
        id: EngineViewId,
        trigger: Option<RelayoutCause>,
    ) -> Result<bool, EngineError> {
        let mut laid = self.flush_script_dom_writes_once(id, trigger.clone(), false)?;
        // Observers report from the layout as it now stands. A callback that
        // changes the page gets one more flush and one more report, bounded.
        for _ in 0..3 {
            let Some(bindings) = self.views.get(&id).and_then(|v| v.live_bindings()) else {
                break;
            };
            if bindings.tick_observers() == 0 {
                break;
            }
            // Consuming and re-marking here erased the callback's mutation
            // coverage, forcing even a data attribute through a full layout.
            if bindings.pending_dirty() == DomDirty::Clean {
                break;
            }
            laid |= self.flush_script_dom_writes_once(id, trigger.clone(), true)?;
        }
        // The focused control paints its caret, and focus rules restyle,
        // so a focus script moved is a restyle: a pointer one, which keeps
        // the layout when only paint changed (CH2.E22).
        if self.follow_script_focus(id) {
            if let Some(view) = self.views.get_mut(&id) {
                view.pointer_restyle = true;
            }
            self.relayout(id)?;
            laid = true;
        }
        // A selection script moved is painted again over the same boxes.
        if self.follow_script_selection(id) {
            self.repaint_selection(id);
        }
        self.follow_script_title(id);
        Ok(laid)
    }

    /// Could this write have changed the document's title: it is to a
    /// `<title>` or its text, or it inserted, removed or replaced nodes
    /// with a `<title>` among them. A write that replaced an element's
    /// children says nothing of what was there, so with a title on record
    /// (`had_title`) it counts: finding that title again is a short walk.
    /// A page with no `<title>` is never walked for one.
    fn touches_title(document: Option<&Document>, had_title: bool, record: &rustkit_bindings::MutationRecord) -> bool {
        use rustkit_bindings::MutationKind;
        let Some(document) = document else {
            return false;
        };
        let node = |raw: usize| document.get_node(rustkit_dom::NodeId::new(raw));
        match record.kind {
            MutationKind::Text => node(record.node)
                .is_some_and(|n| n.is_title_element() || n.parent().is_some_and(|p| p.is_title_element())),
            MutationKind::ChildList => {
                let Some(parent) = node(record.node) else {
                    return had_title;
                };
                if parent.is_title_element() {
                    return true;
                }
                match record.child {
                    Some(child) => node(child).map_or(had_title, |child| child.holds_title_element()),
                    None => had_title || parent.holds_title_element(),
                }
            }
            _ => false,
        }
    }

    /// The tab's title follows the document's: when the script that just
    /// settled wrote to the DOM and the document's title is no longer the
    /// one last reported, report it (`EngineEvent::TitleChanged`, the empty
    /// string when the document has none now). Once per settle, however
    /// many writes there were.
    fn follow_script_title(&mut self, id: EngineViewId) {
        let Some(view) = self.views.get_mut(&id) else {
            return;
        };
        if !std::mem::take(&mut view.doc.title_stale) {
            return;
        }
        #[cfg(test)]
        TITLE_READS.with(|reads| reads.set(reads.get() + 1));
        let Some(title) = view.document.as_ref().map(|document| document.title()) else {
            return;
        };
        if title == view.title {
            return;
        }
        view.title = title.clone();
        let _ = self.event_tx.send(EngineEvent::TitleChanged {
            view_id: id,
            title: title.unwrap_or_default(),
        });
    }

    fn flush_script_dom_writes_once(
        &mut self,
        id: EngineViewId,
        trigger: Option<RelayoutCause>,
        observer: bool,
    ) -> Result<bool, EngineError> {
        let Some(view) = self.views.get_mut(&id) else {
            return Ok(false);
        };
        let Some(bindings) = view.doc.bindings.as_ref() else {
            return Ok(false);
        };
        // Read before the take, which clears it.
        let beyond_layer = bindings.dirty_beyond_animation_layer();
        let unlogged = bindings.dirty_unlogged();
        let dirty = bindings.take_dirty();
        let log = bindings.take_mutation_log();
        let had_title = view.doc.title.is_some();
        if log.full || log.records.iter().any(|record| Self::touches_title(view.doc.document.as_deref(), had_title, record)) {
            view.doc.title_stale = true;
        }
        Self::note_forced_layouts(id, &mut view.doc.relayout_stats, bindings);
        Self::apply_script_control_writes(&mut view.doc.lay.edit_states.borrow_mut(), &mut view.doc.lay.checked_states.borrow_mut(), bindings);
        let max = Self::script_scroll_clamp(view.doc.max_scroll_offset, dirty);
        let scrolled = Self::apply_script_scroll(&mut view.doc.scroll_offset, max, bindings);
        let element_scrolled = std::mem::take(&mut view.doc.lay.element_scrolls.borrow_mut().unpainted);
        let canvas_painted = bindings.take_canvas_painted();
        // LAT2: script's animated-style layer is all that was written (a
        // Web Animations frame): a frame that moves only paint keeps the
        // laid-out boxes. The dirty mark, not the log, decides: some writes
        // dirty the page with no log record (`adoptedStyleSheets`,
        // `attachShadow`, `customElements.define`, a CSS animation control,
        // the embedder's own marks), and the log is checked as well.
        let layer_only = dirty != DomDirty::Clean
            && !beyond_layer
            && !log.full
            && !log.records.is_empty()
            && log
                .records
                .iter()
                .all(|r| r.kind == rustkit_bindings::MutationKind::Style && r.attr.is_none())
            && !element_scrolled
            && !canvas_painted;
        if layer_only && self.paint_animation_frame(id)? {
            if let Some(bindings) = self.views.get(&id).and_then(|v| v.live_bindings()) {
                bindings.take_script_mutations();
            }
            if scrolled {
                self.render(id)?;
            }
            return Ok(scrolled);
        }
        let Some(view) = self.views.get_mut(&id) else {
            return Ok(false);
        };
        let Some(bindings) = view.doc.bindings.as_ref() else {
            return Ok(false);
        };
        let mut needs_relayout = dirty != DomDirty::Clean;
        if needs_relayout {
            // A mark with no log record behind it: the set from the log is not the whole.
            let set = if unlogged {
                restyle_invalidation::DirtySet::full("unlogged_mark")
            } else {
                view.dirty_set(&log)
            };
            if set.full.is_none() && set.nodes.is_empty() && view.only_unread_metadata(&log) {
                bindings.take_script_mutations();
                view.doc.last_dirty = Some(set);
                if log.records.iter().any(|r| r.attr.as_deref().is_some_and(|a| a.starts_with("aria-"))) {
                    let generation = &view.doc.lay.aria_generation;
                    generation.set(generation.get().wrapping_add(1));
                }
                // Still apply a simultaneous scroll or canvas paint below.
                needs_relayout = false;
            } else {
                view.doc.pending_dirty = Some(set);
                // Both sets describe this flush's log and must travel together.
                view.doc.pending_identity = identity_roots(&log);
                // Only the relayout consuming these writes needs this flag.
                view.doc.lay.scrolled_in_task.set(scrolled || element_scrolled);
            }
        }
        if !needs_relayout {
            // A canvas that drew is listed again over the same boxes.
            if let Some(source) = ListBuild::for_scroll_or_canvas(element_scrolled, canvas_painted) {
                self.relist_after_element_scroll(id, source);
            }
            // A scroll alone moves what is painted, not the layout.
            if scrolled || element_scrolled || canvas_painted {
                self.render(id)?;
            }
            return Ok(scrolled || element_scrolled);
        }
        debug!(?id, ?dirty, "Script wrote to the DOM; relayout");
        let writes = bindings.take_script_mutations();
        if observer {
            if let Some(trigger) = trigger {
                view.relayout_pending.note(trigger);
            }
            view.relayout_pending.note(RelayoutCause::ObserverCallback);
            view.relayout_pending.note_script(None, writes);
        } else {
            view.relayout_pending.note_script(trigger, writes);
        }
        self.relayout(id).map(|_| true)
    }

    /// Patch only a pure element scroll. A combined canvas write, selection
    /// or hover update needs its own new paint, even at the same offset.
    fn relist_after_element_scroll(&mut self, id: EngineViewId, source: ListBuild) {
        let Some(view) = self.views.get(&id) else {
            return;
        };
        let Some(layout) = view.layout.clone() else {
            return;
        };
        let patch = if matches!(source, ListBuild::ElementScroll) && background_patch::eligible(view) {
            let mut scrolls = view.lay.element_scrolls.borrow_mut();
            if scrolls.offsets.len() == 1 {
                let (&node, offset) = scrolls.offsets.iter_mut().next().unwrap();
                view.display_list.as_ref().and_then(|list| list.scroll_panel(&layout, node, offset))
            } else {
                None
            }
        } else {
            None
        };
        let patched = patch.is_some();
        let display_list = if let Some(list) = patch {
            view.lay.spare_paint.borrow_mut().take();
            layout.stamp_sticky_shifts(view.scroll_offset);
            list
        } else {
            stamp_element_scrolls(&layout, &view.lay.element_scrolls);
            layout.stamp_sticky_shifts(view.scroll_offset);
            self.display_list_for(id, &layout, source)
        };
        if let Some(view) = self.views.get_mut(&id) {
            view.display_list = Some(Arc::new(display_list));
            view.animation_list_behind = false;
            view.frame_generation += 1;
            let stats = &mut view.relayout_stats;
            if patched {
                stats.panel_edits = stats.panel_edits.saturating_add(1);
            } else {
                stats.relists = stats.relists.saturating_add(1);
            }
        }
    }

    /// What a script scroll is clamped to when script settles. After DOM
    /// writes the view's maximum is the old document's (a forced layout
    /// told only the bindings the new one), and the relayout that follows
    /// clamps the offset to the new end; so only a clean task clamps here.
    fn script_scroll_clamp(max: (f32, f32), dirty: DomDirty) -> (f32, f32) {
        match dirty {
            DomDirty::Clean => max,
            _ => (f32::INFINITY, f32::INFINITY),
        }
    }

    /// Move the view to where script last scrolled the window, if it did.
    /// The bindings clamp to the maximum they were last told, and the
    /// engine clamps again, so a stale maximum cannot scroll past the end.
    fn apply_script_scroll(
        offset: &mut (f32, f32),
        max: (f32, f32),
        bindings: &DomBindings,
    ) -> bool {
        let Some((x, y)) = bindings.take_scroll_request() else {
            return false;
        };
        let new = (x.clamp(0.0, max.0.max(0.0)), y.clamp(0.0, max.1.max(0.0)));
        let changed = new != *offset;
        *offset = new;
        changed
    }

    /// Script-set control values and checkedness, copied into the view's
    /// edit and checked state, which is what layout paints from.
    fn apply_script_control_writes(
        edit_states: &mut std::collections::HashMap<usize, rustkit_dom::forms::TextEditState>,
        checked_states: &mut std::collections::HashMap<usize, bool>,
        bindings: &DomBindings,
    ) {
        let mut writes = rustkit_bindings::ControlWrites {
            values: bindings.take_value_writes(),
            checked: bindings.take_checked_writes(),
            layer_only: false,
            style_only: false,
            log_since: None,
            probe: Default::default(),
        };
        Self::apply_control_writes(edit_states, checked_states, &mut writes);
    }

    /// [`Engine::apply_script_control_writes`] of writes already taken,
    /// which are drained.
    fn apply_control_writes(
        edit_states: &mut std::collections::HashMap<usize, rustkit_dom::forms::TextEditState>,
        checked_states: &mut std::collections::HashMap<usize, bool>,
        writes: &mut rustkit_bindings::ControlWrites,
    ) {
        // Script-set control values reach layout through edit state, the
        // same path typed text takes.
        for (raw, value) in writes.values.drain(..) {
            match edit_states.get(&raw) {
                // The same value keeps the selection (HTML §4.10.5.4), so a
                // `select()` after it stands.
                Some(state) if state.value() == value => {}
                Some(state) => state.set_value(value),
                None => {
                    let state = rustkit_dom::forms::TextEditState::with_value(value);
                    state.move_to_end(false);
                    edit_states.insert(raw, state);
                }
            }
        }
        // Checkedness is script's; style and paint read this copy.
        for (raw, checked) in writes.checked.drain(..) {
            match checked {
                Some(checked) => checked_states.insert(raw, checked),
                None => checked_states.remove(&raw),
            };
        }
    }

    /// The forced layouts of the script task that just settled: one log
    /// line per task that had any, and the view's running count.
    /// Each line names the most frequent cause, `write:read` (what first
    /// dirtied the layout, and the read that found it stale), every cause
    /// with its count, and the layouts' time (LAT7).
    fn note_forced_layouts(id: EngineViewId, stats: &mut RelayoutStats, bindings: &DomBindings) {
        let report = bindings.take_forced_report();
        if report.count > 0 {
            info!(
                ?id,
                forced_layouts = report.count,
                ms = %format!("{:.1}", report.ms),
                cause = %report.top_cause().unwrap_or_default(),
                causes = %report.causes_field(),
                "Forced layouts in the script task"
            );
            stats.forced_layouts = stats.forced_layouts.saturating_add(report.count);
            stats.forced_ms += report.ms;
        }
        if report.styled > 0 {
            info!(
                ?id,
                forced_styles = report.styled,
                ms = %format!("{:.1}", report.styled_ms),
                "Reads of computed style alone answered from a style-only build (no layout)"
            );
            stats.forced_styles = stats.forced_styles.saturating_add(report.styled);
            stats.forced_style_ms += report.styled_ms;
        }
        if report.framed > 0 {
            debug!(
                ?id,
                forced_frames = report.framed,
                ms = %format!("{:.1}", report.framed_ms),
                "Reads after an animation layer write answered from a frame over the published boxes"
            );
            stats.forced_frames = stats.forced_frames.saturating_add(report.framed);
        }
    }

    /// How a script read of geometry after a DOM write in the same task
    /// lays view `id` out again (forced layout), with what the view's last
    /// layout was built from: the document, its sheets and the viewport.
    /// The build goes through the shared `LayoutCtx`, never the engine, and
    /// nothing is painted: the engine's own relayout follows when script
    /// settles. `None` without a document or a viewport.
    ///
    /// What a forced build leaves behind: like any build it writes the
    /// view's `rule_reads`, `html_clips`, the sheet cache and `RULE_INDEX`
    /// for the DOM as it was at the read. Nothing reads them before the
    /// end-of-task relayout, which rebuilds all of them from the DOM as
    /// script left it; this relies on that relayout always following a
    /// task that wrote. With `RUSTKIT_RETAINED_STYLES=boxes` that relayout
    /// splices the task's writes into the forced build's tree (TREE-REUSE
    /// step (1), `ViewLayout::keep_forced_tree_now`) instead of building
    /// the whole document again.
    fn forced_layout_for(&self, id: EngineViewId) -> Option<rustkit_bindings::ForcedLayout> {
        let view = self.views.get(&id)?;
        let document = view.document.clone()?;
        let building = self.build_view(id);
        let (width, height) = building.viewport?;
        let bounds = (width as u32, height as u32);
        let lctx = self.lctx.clone();
        let lay = view.lay.clone();
        let sheets = view.external_stylesheets.clone();
        let owners = view.external_sheet_owners.clone();
        let javascript_enabled = self.config.javascript_enabled;
        // LAT19: the boxes the view last painted, for a read after a
        // paint-only layer write. Weak: a paint-only frame patches them in
        // place (`Rc::make_mut`), and the closure set after it holds the
        // new ones; a stale handle falls back to a build. Boxes laid out at
        // another size (a resize not painted since) are not a base either:
        // the read takes the full build.
        let published = match (view.layout.as_ref(), view.laid_with.as_ref()) {
            (Some(layout), Some(with)) if with.size == bounds => Some(Rc::downgrade(layout)),
            _ => None,
        };
        // #1057 R1: a full forced build since that paint laid out writes the
        // painted boxes do not show (`style.width` then a read), and cleared
        // the bindings' `since_layout`; a later layer-only read must not be
        // answered from the painted boxes, which would give the old width
        // with the new transform. Until the next publish installs a new
        // closure (and a fresh flag), reads cannot use the painted boxes.
        let built_since_publish = Rc::new(Cell::new(false));
        Some(Rc::new(move |writes: &mut rustkit_bindings::ControlWrites| {
            let restyling = RESTYLE_BUILD.with(|b| b.try_borrow().map_or(true, |b| b.is_some()));
            let memo_held = STYLE_MEMO.with(|m| m.try_borrow_mut().is_err());
            let busy = match (restyling, memo_held) {
                (true, _) => Some("restyle build"),
                (_, true) => Some("style memo"),
                _ => lctx.busy_for_forced_layout(&lay),
            };
            if let Some(busy) = busy {
                debug!(?id, busy, "Forced layout skipped: build state in use");
                return None;
            }
            // REBUILD-AUDIT-READS: a read of computed style alone (`getComputedStyle(el).display`,
            // `innerText`): the build, with what a build reads prepared as below, and no layout
            // pass. Nothing of it is kept for the end-of-task relayout (FORCED-LAYOUT-REUSE keeps
            // laid-out trees only).
            if writes.style_only {
                // A geometry read can already have laid out the task's writes. The painted
                // boxes are stale then, but the forced tree can still supply computed lines
                // while we style just the requested SVG. Check its stamp only on demand.
                let current_layout = || {
                    if !built_since_publish.get() {
                        return if writes.probe.other_write_pending { None } else { published.as_ref()?.upgrade() };
                    }
                    let saved = lay.forced_tree.borrow();
                    let forced = saved.as_ref()?;
                    (forced.reuse_outcome(&lctx, &lay, &document, &building, bounds) == "hit").then(|| forced.tree.clone())
                };
                if let Some(geometry) = svg_content_restyle(&lctx, &lay, &document, &building, current_layout, writes, &sheets, javascript_enabled) {
                    return Some(geometry);
                }
                let started = std::time::Instant::now();
                let baseline = AnimationBaseline::save(&lay);
                built_since_publish.set(true);
                Engine::apply_control_writes(
                    &mut lay.edit_states.borrow_mut(),
                    &mut lay.checked_states.borrow_mut(),
                    writes,
                );
                lctx.install_web_fonts_for(&Engine::font_partition(building.url.as_ref()));
                lctx.cache_svg_paint_styles(&document, Some(&lay), &sheets, &owners, javascript_enabled, building.viewport);
                lctx.svg_paint_transitions(&lay, &document);
                lctx.note_svg_paint(&lay, &document);
                lctx.cache_inline_svgs(&document, Some(&lay));
                let memo_aside = StyleMemoAside::take();
                let styled = lctx.style_document(building.for_build(), &document, &sheets, javascript_enabled);
                drop(memo_aside);
                baseline.restore(&lay);
                let root_element = document.document_element().map(|e| e.id.raw());
                debug!(
                    ?id,
                    read = writes.probe.read,
                    cause = writes.probe.cause,
                    ms = started.elapsed().as_secs_f64() * 1000.0,
                    elements = lay.last_build_elements.get(),
                    "Forced style (no layout)"
                );
                let styled = Rc::new(styled);
                return Some(rustkit_bindings::ForcedGeometry {
                    offset_size: None,
                    source: Box::new(|| (HashMap::new(), HashMap::new())),
                    text_rects: None,
                    hit_tester: None,
                    computed_lines: Some(computed_lines_source(move || Some(styled.clone()), root_element, lay.clone())),
                    max_scroll: (0.0, 0.0),
                    framed: false,
                });
            }
            // LAT22 probe: why this read builds the tree instead of being
            // answered from an animation frame (same decisions as before,
            // the reason kept).
            let why: String = if !writes.layer_only {
                "a write a layout can see is pending".into()
            } else if !writes.values.is_empty() || !writes.checked.is_empty() {
                "a control write is pending".into()
            } else if built_since_publish.get() {
                "a forced build since the last publish".into()
            } else {
                let layout = published.as_ref().and_then(|w| w.upgrade());
                match layout.map(|layout| {
                    let view = building.for_build();
                    forced_animation_frame(&lctx, &lay, &document, &layout, view, bounds)
                }) {
                    Some(Ok(geometry)) => return Some(geometry),
                    Some(Err(why)) => why,
                    None => "no published boxes".into(),
                }
            };
            let started = std::time::Instant::now();
            // LAT19: nothing a forced layout builds is painted, so the
            // animation baseline (what the view painted of each animated
            // element, and the clock it was built at) stays as it was: the
            // frame that follows when script settles compares against it.
            // Re-captured here, the frame found nothing that moved and
            // painted nothing (reddit: no frame for as long as the loop ran).
            let baseline = AnimationBaseline::save(&lay);
            built_since_publish.set(true);
            Engine::apply_control_writes(
                &mut lay.edit_states.borrow_mut(),
                &mut lay.checked_states.borrow_mut(),
                writes,
            );
            lctx.install_web_fonts_for(&Engine::font_partition(building.url.as_ref()));
            lctx.cache_svg_paint_styles(&document, Some(&lay), &sheets, &owners, javascript_enabled, building.viewport);
            lctx.svg_paint_transitions(&lay, &document);
            lctx.note_svg_paint(&lay, &document);
            lctx.cache_inline_svgs(&document, Some(&lay));
            // The load's style memo replays cascades recorded before script
            // wrote: this build neither replays nor records. The memo goes
            // back when the guard drops, also if the build unwinds.
            let memo_aside = StyleMemoAside::take();
            // FORCED-READ: what this build costs, for its log line. The stage timers the build
            // runs under are read before and after it; nothing is taken from them.
            let prepare_ms = started.elapsed().as_secs_f64() * 1000.0;
            let stages_before = relayout_cause::stage_ms_so_far();
            let passes_before = lay.layout_builds.get();
            // TREE-REUSE step (1): in `boxes` mode the build keeps its tree for the end-of-task
            // relayout to splice the task's writes into (`ViewLayout::keep_forced_tree_now`). The
            // guard clears the flag after the build, also if the build unwinds.
            let boxes = retained_styles_mode().keeps_boxes();
            if boxes {
                lay.want_script_unlaid.set(true);
            }
            // A large geometry read after insertion or editing can seed the next
            // localized edit. Keep only one pre-layout tree, in the existing slot.
            // Avoid paying for it on small pages and on unrelated reads.
            let previous = lay.forced_splice_stamp.borrow_mut().take()
                .filter(|_| lay.script_unlaid.borrow().is_some());
            let eligible = forced_reuse::keeps_trees()
                && forced_reuse::animations_refuse(&lay).is_none()
                && lay.container_sizes.borrow().is_empty()
                && !document.has_shadow_roots()
                && !lay.hidden_styles.wanted.get()
                && lay.hidden_styles.svg_wanted.borrow().is_empty()
                && writes.log_since.as_ref().is_some_and(|log| !log.full && !log.records.is_empty());
            // Repeated reads after resizing the same block can rebuild only
            // that subtree. Independent blocks can also keep the rest of the layout.
            let style = writes.log_since.as_ref().filter(|_| eligible).and_then(|log| {
                let [r] = log.records.as_slice() else { return None };
                if r.kind != rustkit_bindings::MutationKind::Style || r.attr.as_deref() != Some("style")
                    || lay.container_rules.get() || lay.cq_units_seen.get()
                {
                    return None;
                }
                let index = lay.rule_reads.borrow();
                let rules = &index.as_ref()?.reads.invalidation;
                if rules.has || rules.attributes.contains_key("style")
                    || lay.attr_reads.borrow().as_ref().as_ref()?.iter().any(|a| a == "style")
                {
                    return None;
                }
                let node = document.get_node(rustkit_dom::NodeId::new(r.node))?;
                if matches!(node.tag_name(), None | Some("html" | "body"))
                    || !rustkit_bindings::inline_size_change(r.old.as_deref(), node.get_attribute("style"))
                    || !matches!(&node.node_type, NodeType::Element { namespace, .. }
                        if namespace.is_empty() || namespace == "http://www.w3.org/1999/xhtml")
                {
                    return None;
                }
                Some(r.node)
            });
            let last_style = lay.last_measured_style.replace(style);
            let resize = style.filter(|_| previous.is_some() || style == last_style);
            let seed = eligible
                && (matches!(writes.probe.cause, "insert" | "text") || resize.is_some())
                && (previous.is_some() || lay.last_build_elements.get() >= 1024);
            let mut append = None;
            let mut base = std::rc::Weak::new();
            let spans = previous.filter(|_| eligible).and_then(|previous| {
                let now = forced_reuse::Stamp::take(&lctx, &lay, &document, &building, bounds);
                match previous.stamp.edits(&now, writes.log_since.as_ref()?)? {
                    forced_reuse::Edit::Append(child) => {
                        let index = lay.rule_reads.borrow();
                        let rules = &index.as_ref()?.reads.invalidation;
                        if rules.positional || rules.has {
                            return None;
                        }
                        append = Some(child);
                    }
                    forced_reuse::Edit::Size(node) if resize != Some(node) => return None,
                    forced_reuse::Edit::Size(_) => base = previous.layout,
                    _ => {}
                }
                Some(previous.spans)
            });
            let splice = spans.is_some();
            *lay.forced_numbering.borrow_mut() = (seed || splice).then(|| forced_reuse::Numbering {
                previous: spans.unwrap_or_default(),
                base,
                append,
                resize,
                terminal: !seed,
                ..Default::default()
            });
            debug!(eligible, seed, splice, "Forced subtree decision");
            let keep_tree = (boxes || seed).then(|| FlagGuard::set(&lay.keep_forced_tree_now));
            // FORCED-SUBTREE-BUILD: in `boxes` mode the build splices the writes since the tree it
            // keeps was built (the last forced build in the task, or the published build) into that
            // tree, when their dirty set is trusted: a log with every write in it, and a set that is
            // not full. Anything else, and any refusal of the splice itself, builds in full.
            if boxes || splice {
                let roots = writes.log_since.take().filter(|log| !log.full).and_then(|log| {
                    let index = lay.rule_reads.borrow();
                    let trees = lay.tree_styles.borrow();
                    let set = restyle_invalidation::DirtySet::compute_in_trees(
                        &log,
                        &document,
                        index.as_deref().map(|ix| &ix.reads.invalidation),
                        Some(&*trees as &dyn restyle_invalidation::TreeIndexes),
                    );
                    if set.full.is_some() || set.nodes.is_empty() {
                        return None;
                    }
                    if let Some(child) = append {
                        return forced_reuse::append_is_local(&document, child, &set).then(|| vec![child]);
                    }
                    if let Some(node) = resize {
                        if set.nodes.len() != 1 || !set.nodes.contains_key(&node) {
                            return None;
                        }
                    }
                    let mut roots: Vec<usize> = set.nodes.keys().copied().collect();
                    roots.sort_unstable();
                    Some(roots)
                });
                *lay.splice_roots.borrow_mut() = roots;
            }
            let build_as = building.for_build();
            let unsettled_before = (lay.container_unsettled.get(), lay.scrollbars_unsettled.get());
            let built = lctx.lay_out_document(
                build_as.clone(),
                None,
                &document,
                &sheets,
                javascript_enabled,
                bounds,
            );
            drop(keep_tree);
            let numbering = lay.forced_numbering.borrow_mut().take();
            let measured = numbering.as_ref().and_then(|n| n.measured);
            lay.splice_roots.borrow_mut().take();
            drop(memo_aside);
            baseline.restore(&lay);
            stamp_element_scrolls(&built, &lay.element_scrolls);
            built.stamp_sticky((bounds.0 as f32, bounds.1 as f32));
            let root_element = document.document_element().map(|e| e.id.raw());
            // As the engine's relayout sets `max_scroll_offset`.
            let content_height = scrollable_bottom(&built, lay.html_clips.get());
            let max_scroll = (0.0, (content_height - bounds.1 as f32).max(0.0));
            let built = Rc::new(built);
            incremental_layout::adopt(&lay, &built);
            // FORCED-LAYOUT-REUSE: the end-of-task relayout paints this tree when nothing this
            // build read has changed by then (`forced_reuse`).
            *lay.forced_tree.borrow_mut() = forced_reuse::keeps_trees().then(|| {
                let stamp = forced_reuse::Stamp::take(&lctx, &lay, &document, &build_as, bounds).unsettled(
                    if lay.container_unsettled.get() != unsettled_before.0 {
                        Some("miss:containers_unsettled")
                    } else if lay.scrollbars_unsettled.get() != unsettled_before.1 {
                        Some("miss:scrollbars_unsettled")
                    } else {
                        None
                    },
                );
                let unchanged_paint = numbering.as_ref().is_some_and(|n| n.unchanged_paint);
                if let Some(numbers) = numbering.filter(|_| seed) {
                    *lay.forced_splice_stamp.borrow_mut() = Some(forced_reuse::SpliceBase {
                        stamp: stamp.clone(), spans: numbers.current, layout: Rc::downgrade(&built),
                    });
                }
                forced_reuse::ForcedTree { tree: built.clone(), stamp, max_scroll_y: max_scroll.1, unchanged_paint }
            });
            let stages = relayout_cause::stage_ms_so_far();
            let cost = ForcedBuildCost {
                took_ms: started.elapsed().as_secs_f64() * 1000.0,
                prepare_ms,
                build_ms: stages.build - stages_before.build,
                layout_ms: stages.layout - stages_before.layout,
                elements: lay.last_build_elements.get(),
                passes: lay.layout_builds.get().saturating_sub(passes_before),
            };
            let (build_sum, layout_sum) = lay.forced_stage_ms.get();
            lay.forced_stage_ms.set((build_sum + cost.build_ms, layout_sum + cost.layout_ms));
            // CAPTURE-SCRIPT-BUDGET: the script that forced this build is charged for it.
            // FORCED-SUBTREE-BUILD: a spliced build styled `cost.elements` but laid out the whole
            // tree, whose boxes are charged at 1/8 of an element each (layout is about an eighth
            // of a full forced build: #2925); a full build's charge is its elements, as before.
            let charged = if measured.is_some() {
                u64::from(cost.elements)
            } else {
                fn element_boxes(b: &LayoutBox) -> u64 {
                    u64::from(b.identity.is_some()) + b.children.iter().map(element_boxes).sum::<u64>()
                }
                let elements = u64::from(cost.elements);
                elements + element_boxes(&built).saturating_sub(elements) / 8
            };
            FORCED_LAYOUT_ELEMENTS.with(|e| e.set(e.get().wrapping_add(charged)));
            forced_read_probe(id, &lay, &document, &writes.probe, &why, &cost);
            debug!(?id, ms = cost.took_ms, local_resize = measured.is_some(), "Forced layout");
            // The geometry is built on the first read that needs it, as
            // `publish_geometry` does: a scrollTo after the write needs only
            // `max_scroll`. Each element's computed style is formatted on
            // its own first read (LAT8).
            let snapshot_of = built.clone();
            let styled = lay.clone();
            let styles_of = built.clone();
            Some(rustkit_bindings::ForcedGeometry {
                offset_size: measured.filter(|(node, _, _)| Some(*node) == writes.probe.read_node)
                    .or_else(|| body_offset_size(&built)),
                source: Box::new(move || {
                    let _snapshot_time = time_stage(Stage::Snapshot);
                    set_root_font_for(&snapshot_of, root_element, &styled);
                    geometry_only(&snapshot_of, root_element)
                }),
                text_rects: Some(layout_text_rects({
                    let built = built.clone();
                    move || Some(built.clone())
                })),
                hit_tester: Some(layout_hit_tester(move || Some(built.clone()), lay.element_scrolls.clone())),
                computed_lines: Some(computed_lines_source(move || Some(styles_of.clone()), root_element, lay.clone())),
                max_scroll,
                framed: false,
            })
        }))
    }

    /// Lay the page out again if script's writes dirtied it, and publish the
    /// new geometry and styles to `bindings`, for scripts that run on bindings
    /// held outside the view (the page's own load: `run_page_scripts`). One
    /// layout per call, none when nothing changed.
    fn refresh_layout_for_script(&mut self, id: EngineViewId, bindings: &DomBindings) {
        self.refresh_layout_for_script_task(id, bindings);
        // The end of the script's task (FORCED-LAYOUT-REUSE, `Engine::drop_forced_tree`).
        self.drop_forced_tree(id);
    }

    /// [`Engine::refresh_layout_for_script`] without the end of the task.
    fn refresh_layout_for_script_task(&mut self, id: EngineViewId, bindings: &DomBindings) {
        let unlogged = bindings.dirty_unlogged();
        let dirty = bindings.take_dirty();
        let writes = bindings.take_script_mutations();
        let log = bindings.take_mutation_log();
        let mut element_scrolled = false;
        if let Some(view) = self.views.get_mut(&id) {
            Self::note_forced_layouts(id, &mut view.relayout_stats, bindings);
            Self::apply_script_control_writes(&mut view.lay.edit_states.borrow_mut(), &mut view.lay.checked_states.borrow_mut(), bindings);
            let max = Self::script_scroll_clamp(view.max_scroll_offset, dirty);
            let scrolled = Self::apply_script_scroll(&mut view.scroll_offset, max, bindings);
            element_scrolled = std::mem::take(&mut view.lay.element_scrolls.borrow_mut().unpainted);
            if scrolled || element_scrolled {
                view.lay.scrolled_in_task.set(true);
            }
            if dirty != DomDirty::Clean {
                view.relayout_pending.note_script(None, writes);
                // A mark with no log record behind it: the set from the log is not the whole.
                view.pending_dirty = Some(if unlogged {
                    restyle_invalidation::DirtySet::full("unlogged_mark")
                } else {
                    view.dirty_set(&log)
                });
                // With `pending_dirty`: merge both or neither (see the flush above).
                view.pending_identity = identity_roots(&log);
            }
        }
        let canvas_painted = bindings.take_canvas_painted();
        if dirty == DomDirty::Clean {
            if let Some(source) = ListBuild::for_scroll_or_canvas(element_scrolled, canvas_painted) {
                self.relist_after_element_scroll(id, source);
            }
            return;
        }
        let started = std::time::Instant::now();
        if let Err(e) = self.relayout(id) {
            warn!(?id, ?e, "Relayout between lifecycle steps failed");
            return;
        }
        if let Some(view) = self.views.get(&id) {
            if let Some(layout) = view.layout.as_ref() {
                publish_geometry(bindings, layout, root_element_id(view), view.lay.clone());
            }
            bindings.set_scroll_state(view.scroll_offset, view.max_scroll_offset);
        }
        bindings.set_forced_layout(self.forced_layout_for(id));
        bindings.tick_observers();
        info!(?id, elapsed_ms = started.elapsed().as_millis() as u64, "Relaid out for script");
    }

    /// Get the current URL of a view.
    pub fn get_url(&self, id: EngineViewId) -> Option<Url> {
        self.views.get(&id).and_then(|v| v.url.clone())
    }

    /// Get the title of a view.
    pub fn get_title(&self, id: EngineViewId) -> Option<String> {
        self.views.get(&id).and_then(|v| v.title.clone())
    }

    /// Check if a view can go back.
    pub fn can_go_back(&self, id: EngineViewId) -> bool {
        self.views
            .get(&id)
            .map(|v| v.navigation.can_go_back())
            .unwrap_or(false)
    }

    /// Check if a view can go forward.
    pub fn can_go_forward(&self, id: EngineViewId) -> bool {
        self.views
            .get(&id)
            .map(|v| v.navigation.can_go_forward())
            .unwrap_or(false)
    }

    /// Get the number of views.
    pub fn view_count(&self) -> usize {
        self.views.len()
    }

    /// Forget every cookie this engine's requests and `document.cookie`
    /// use (clearing browsing data, CLEAR-DATA-COOKIES). Whether it has a jar.
    pub fn clear_cookies(&self) -> bool {
        let Some(jar) = self.loader.cookie_jar() else {
            return false;
        };
        jar.clear();
        true
    }

    /// Get the download manager.
    pub fn download_manager(&self) -> Arc<rustkit_net::DownloadManager> {
        self.loader.download_manager()
    }

    /// Get GPU info.
    pub fn gpu_info(&self) -> String {
        match self.presenter.as_ref() {
            Some(presenter) => presenter.gpu_info(),
            None => "page".to_string(),
        }
    }

    /// Handle a view event from the viewhost.
    #[cfg(windows)]
    pub fn handle_view_event(&mut self, event: rustkit_viewhost::ViewEvent) {
        use rustkit_viewhost::ViewEvent;

        match event {
            ViewEvent::Resized {
                view_id: viewhost_id,
                bounds,
                dpi: _,
            } => {
                // Find engine view id for this viewhost id
                if let Some((id, _)) = self
                    .views
                    .iter()
                    .find(|(_, v)| v.viewhost_id == viewhost_id)
                {
                    let id = *id;
                    let _ = self.resize_view(
                        id,
                        rustkit_viewhost::Bounds::new(
                            bounds.x,
                            bounds.y,
                            bounds.width,
                            bounds.height,
                        ),
                    );
                }
            }
            ViewEvent::Focused {
                view_id: viewhost_id,
            } => {
                if let Some((id, view)) = self
                    .views
                    .iter_mut()
                    .find(|(_, v)| v.viewhost_id == viewhost_id)
                {
                    view.view_focused = true;
                    view.view_blurred = false;
                    if let Some(bindings) = view.live_bindings() {
                        let _ = bindings.set_view_focused(true);
                    }
                    let _ = self
                        .event_tx
                        .send(EngineEvent::ViewFocused { view_id: *id });
                }
            }
            ViewEvent::Blurred {
                view_id: viewhost_id,
            } => {
                if let Some((id, view)) = self
                    .views
                    .iter_mut()
                    .find(|(_, v)| v.viewhost_id == viewhost_id)
                {
                    view.view_focused = false;
                    view.view_blurred = true;
                    if let Some(bindings) = view.live_bindings() {
                        let _ = bindings.set_view_focused(false);
                    }
                    // A drag whose release went to another window ends here.
                    let id = *id;
                    self.cancel_drag(id);
                }
            }
            ViewEvent::Input {
                view_id: viewhost_id,
                event: input_event,
            } => {
                self.handle_input_event(viewhost_id, input_event);
            }
            _ => {}
        }
    }

    /// Handle an input event.
    #[cfg(windows)]
    fn handle_input_event(&mut self, viewhost_id: ViewId, event: rustkit_core::InputEvent) {
        use rustkit_core::InputEvent;

        // Find the view
        let engine_id = self
            .views
            .iter()
            .find(|(_, v)| v.viewhost_id == viewhost_id)
            .map(|(id, _)| *id);

        let Some(engine_id) = engine_id else {
            return;
        };

        match event {
            InputEvent::Mouse(mouse_event) => {
                self.handle_mouse_event(engine_id, mouse_event);
            }
            InputEvent::Key(key_event) => {
                self.handle_key_event(engine_id, key_event);
            }
            InputEvent::Focus(focus_event) => {
                // Focus events are handled via ViewEvent::Focused/Blurred
                let _ = focus_event;
            }
        }
    }

    /// Handle a mouse event.
    #[cfg(windows)]
    fn handle_mouse_event(&mut self, view_id: EngineViewId, event: rustkit_core::MouseEvent) {
        use rustkit_core::MouseEventType;
        use rustkit_dom::MouseEventData;

        let view = match self.views.get_mut(&view_id) {
            Some(v) => v,
            None => return,
        };

        // Perform hit testing if we have layout
        let hit_result = view
            .layout
            .as_ref()
            .and_then(|layout| layout.hit_test(event.position.x as f32, event.position.y as f32));

        // Convert to DOM event
        let dom_event_type = match event.event_type {
            MouseEventType::MouseDown => "mousedown",
            MouseEventType::MouseUp => "mouseup",
            MouseEventType::MouseMove => "mousemove",
            MouseEventType::MouseEnter => "mouseenter",
            MouseEventType::MouseLeave => "mouseleave",
            MouseEventType::Wheel => "wheel",
            MouseEventType::ContextMenu => "contextmenu",
        };

        let _mouse_data = MouseEventData {
            client_x: event.position.x,
            client_y: event.position.y,
            screen_x: event.screen_position.x,
            screen_y: event.screen_position.y,
            offset_x: hit_result.as_ref().map(|r| r.local_x as f64).unwrap_or(0.0),
            offset_y: hit_result.as_ref().map(|r| r.local_y as f64).unwrap_or(0.0),
            button: event.button.button_index(),
            buttons: event.buttons,
            ctrl_key: event.modifiers.ctrl,
            alt_key: event.modifiers.alt,
            shift_key: event.modifiers.shift,
            meta_key: event.modifiers.meta,
            related_target: None,
        };

        // If we have a hit and a document, dispatch the event
        if let (Some(hit), Some(document)) = (&hit_result, &view.document) {
            // NOTE: Full mouse event dispatch requires node_id tracking in layout tree.
            // The layout tree (HitTestResult) currently doesn't track which DOM node
            // each layout box corresponds to (LayoutBox.element_id is always None).
            // To fully implement mouse event dispatch:
            // 1. Add node_id: NodeId field to LayoutBox
            // 2. Set it during layout tree construction
            // 3. Include it in HitTestResult
            // 4. Use it here to dispatch MouseEvent to the correct DOM node
            //
            // For now, we log the hit but cannot dispatch to the specific element.
            trace!(
                ?view_id,
                event_type = dom_event_type,
                depth = hit.depth,
                "Mouse event (node dispatch pending layout node_id tracking)"
            );
        }

        // Handle click focus change
        if event.event_type == MouseEventType::MouseDown && hit_result.is_some() {
            // TODO: Focus the clicked element if focusable
            // This also requires node_id tracking in HitTestResult to know which
            // element was clicked. Once that's available, check if the element is
            // focusable (form controls, elements with tabindex) and call focus_element().
            trace!(
                ?view_id,
                "Click focus change pending layout node_id tracking"
            );
        }
    }

    /// Handle a keyboard event.
    #[cfg(windows)]
    fn handle_key_event(&mut self, view_id: EngineViewId, event: rustkit_core::KeyEvent) {
        use rustkit_core::{KeyCode, KeyEventType};

        let view = match self.views.get_mut(&view_id) {
            Some(v) => v,
            None => return,
        };

        // Only process keyboard events if the view has focus
        if !view.view_focused {
            return;
        }

        trace!(?view_id, key = ?event.key_code, event_type = ?event.event_type, "Key event");

        // Handle Tab key for focus navigation
        if event.event_type == KeyEventType::KeyDown && event.key_code == KeyCode::Tab {
            // TODO: Implement Tab navigation between focusable elements
            // This requires traversing the DOM to find all focusable elements
            // (elements with tabindex, form controls, links, buttons)
            // and moving focus to the next/previous one based on Shift key
            trace!(?view_id, "Tab navigation not yet implemented");
        }

        // Dispatch to focused element via DOM events
        if let (Some(focused_id), Some(document)) = (view.lay.focused_node.get(), &view.document) {
            use rustkit_dom::events::{DomEvent, Event, EventDispatcher, KeyboardEventData};

            if let Some(focused_node) = document.get_node(focused_id) {
                let event_type_str = match event.event_type {
                    KeyEventType::KeyDown => "keydown",
                    KeyEventType::KeyUp => "keyup",
                    KeyEventType::Input => "keypress",
                };

                // rustkit-core's KeyEvent already carries the DOM `key`
                // value (the view host fills it from the platform event);
                // the old per-variant table referenced KeyCode variants
                // (`Char`, `Left`, ...) that do not exist and had never
                // compiled on Windows.
                let key_str = if event.key.is_empty() {
                    format!("{:?}", event.key_code)
                } else {
                    event.key.clone()
                };

                let keyboard_event = Event::new_trusted(event_type_str, true, true);
                let keyboard_data = KeyboardEventData {
                    key: key_str.clone(),
                    code: format!("{:?}", event.key_code),
                    repeat: false, // TODO: track repeat state
                    ctrl_key: event.modifiers.ctrl,
                    alt_key: event.modifiers.alt,
                    shift_key: event.modifiers.shift,
                    meta_key: event.modifiers.meta,
                    location: 0, // TODO: detect key location
                };

                let mut dom_event = DomEvent::Keyboard(keyboard_event, keyboard_data);

                // Build ancestor chain
                let mut ancestors = Vec::new();
                let mut current = focused_node.parent();
                while let Some(node) = current {
                    ancestors.push(node.clone());
                    current = node.parent();
                }
                ancestors.reverse(); // Root to parent order

                let prevented =
                    !EventDispatcher::dispatch(&mut dom_event, &focused_node, &ancestors);

                if prevented {
                    trace!(?view_id, key = ?key_str, "Keyboard event default prevented");
                }
            }
        }
    }

    /// Focus a DOM node in a view.
    pub fn focus_element(
        &mut self,
        view_id: EngineViewId,
        node_id: rustkit_dom::NodeId,
    ) -> Result<(), EngineError> {
        use rustkit_dom::events::{DomEvent, Event, EventDispatcher, FocusEventData};

        let view = self
            .views
            .get_mut(&view_id)
            .ok_or(EngineError::ViewNotFound(view_id))?;

        let old_focused = view.lay.focused_node.get();
        view.lay.focused_node.set(Some(node_id));

        // Dispatch blur event to old focused element
        if let (Some(old_id), Some(document)) = (old_focused, &view.document) {
            if let Some(old_node) = document.get_node(old_id) {
                let blur_event = Event::new_trusted("blur", false, false);
                let focus_data = FocusEventData {
                    related_target: Some(node_id),
                };
                let mut dom_event = DomEvent::Focus(blur_event, focus_data);

                // Build ancestor chain
                let mut ancestors = Vec::new();
                let mut current = old_node.parent();
                while let Some(node) = current {
                    ancestors.push(node.clone());
                    current = node.parent();
                }
                ancestors.reverse(); // Root to parent order

                EventDispatcher::dispatch(&mut dom_event, &old_node, &ancestors);
            }
        }

        // Dispatch focus event to new focused element
        if let Some(document) = &view.document {
            if let Some(new_node) = document.get_node(node_id) {
                let focus_event = Event::new_trusted("focus", false, false);
                let focus_data = FocusEventData {
                    related_target: old_focused,
                };
                let mut dom_event = DomEvent::Focus(focus_event, focus_data);

                // Build ancestor chain
                let mut ancestors = Vec::new();
                let mut current = new_node.parent();
                while let Some(node) = current {
                    ancestors.push(node.clone());
                    current = node.parent();
                }
                ancestors.reverse(); // Root to parent order

                EventDispatcher::dispatch(&mut dom_event, &new_node, &ancestors);
            }
        }

        debug!(?view_id, ?node_id, ?old_focused, "Focus changed");
        Ok(())
    }

    /// Blur the currently focused element.
    pub fn blur_element(&mut self, view_id: EngineViewId) -> Result<(), EngineError> {
        use rustkit_dom::events::{DomEvent, Event, EventDispatcher, FocusEventData};

        let view = self
            .views
            .get_mut(&view_id)
            .ok_or(EngineError::ViewNotFound(view_id))?;

        let old_focused = view.lay.focused_node.take();

        // Dispatch blur event to old focused element
        if let (Some(old_id), Some(document)) = (old_focused, &view.document) {
            if let Some(old_node) = document.get_node(old_id) {
                let blur_event = Event::new_trusted("blur", false, false);
                let focus_data = FocusEventData {
                    related_target: None,
                };
                let mut dom_event = DomEvent::Focus(blur_event, focus_data);

                // Build ancestor chain
                let mut ancestors = Vec::new();
                let mut current = old_node.parent();
                while let Some(node) = current {
                    ancestors.push(node.clone());
                    current = node.parent();
                }
                ancestors.reverse(); // Root to parent order

                EventDispatcher::dispatch(&mut dom_event, &old_node, &ancestors);
            }
        }

        debug!(?view_id, ?old_focused, "Element blurred");
        Ok(())
    }

    /// Get the currently focused node in a view.
    pub fn get_focused_element(&self, view_id: EngineViewId) -> Option<rustkit_dom::NodeId> {
        self.views.get(&view_id).and_then(|v| v.lay.focused_node.get())
    }

    /// Load an image from a URL.
    pub async fn load_image(&self, view_id: EngineViewId, url: Url) -> Result<(), EngineError> {
        let image_manager = self.lctx.image_manager.clone();
        let event_tx = self.event_tx.clone();
        let referrer = self.subresource_referrer(view_id);

        let inspector = self.views.get(&view_id).map(|v| v.inspector.clone());
        let deadline = self.subresource_deadline();
        let load = fetch_raster_image(
            &self.loader,
            &image_manager,
            &referrer,
            url.clone(),
            self.decode_nav(view_id),
            inspector.as_ref().map(|i| (i, "script", deadline)),
        );
        let loaded = tokio::time::timeout_at(deadline, load)
            .await
            .unwrap_or_else(|_| {
                Err(rustkit_image::ImageError::FetchError(
                    "over the subresource budget".into(),
                ))
            });
        match loaded {
            Ok(image) => {
                let _ = event_tx.send(EngineEvent::ImageLoaded {
                    view_id,
                    url,
                    width: image.natural_width,
                    height: image.natural_height,
                });
                Ok(())
            }
            Err(e) => {
                let error = e.to_string();
                let _ = event_tx.send(EngineEvent::ImageError {
                    view_id,
                    url: url.clone(),
                    error: error.clone(),
                });
                Err(EngineError::RenderError(format!(
                    "Image load failed: {}",
                    error
                )))
            }
        }
    }

    /// Preload an image (non-blocking).
    pub fn preload_image(&self, url: Url) {
        self.lctx.image_manager.preload(url);
    }

    /// Check if an image is cached.
    pub fn is_image_cached(&self, url: &Url) -> bool {
        self.lctx.image_manager.is_cached(url)
    }

    /// Get a cached image's dimensions.
    pub fn get_image_dimensions(&self, url: &Url) -> Option<(u32, u32)> {
        self.lctx.image_manager
            .get_cached(url)
            .map(|img| (img.natural_width, img.natural_height))
    }

    /// Get the image manager for direct access.
    pub fn image_manager(&self) -> Arc<ImageManager> {
        self.lctx.image_manager.clone()
    }

    /// The navigation counter this engine allocates from.
    pub fn nav_sequence(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.nav_seq)
    }

    /// Replace the host re-entry cap for JavaScript runtimes created after
    /// this call. The frame limit and the operand-stack limit stay as they
    /// are. Production leaves this unset.
    pub fn set_host_reentry_limit(&mut self, limit: usize) {
        self.host_reentry_override = Some(limit);
    }

    /// Install `__rk_reenter` on the view's runtime. Tests only call this.
    pub fn install_reentry_probe(&mut self, id: EngineViewId) -> Result<(), EngineError> {
        let view = self.views.get(&id).ok_or(EngineError::ViewNotFound(id))?;
        let bindings = view
            .bindings
            .as_ref()
            .ok_or_else(|| EngineError::JsError("JavaScript not initialized".into()))?;
        bindings.install_reentry_probe();
        Ok(())
    }

    fn apply_host_reentry_limit(&self, runtime: &mut rustkit_js::JsRuntime) {
        if let Some(limit) = self.host_reentry_override {
            runtime.set_host_reentry_limit(limit);
        }
    }

    /// Clear the image cache.
    pub fn clear_image_cache(&self) {
        self.lctx.image_manager.clear_cache();
    }

    /// Drain IPC messages from all views.
    ///
    /// Returns a Vec of (EngineViewId, IpcMessage) tuples for messages received
    /// via `window.ipc.postMessage()` from JavaScript in any view.
    ///
    /// This should be called periodically (e.g., during the message loop) to
    /// process IPC messages from the Chrome UI, Shelf, and Content views.
    pub fn drain_ipc_messages(&self) -> Vec<(EngineViewId, IpcMessage)> {
        let mut messages = Vec::new();

        for (&view_id, view_state) in &self.views {
            if let Some(ref bindings) = view_state.bindings {
                let drained = bindings.drain_ipc_queue();
                if !view_state.app_owned {
                    log_ignored_ipc(view_id, &drained);
                    continue;
                }
                for ipc_msg in drained {
                    messages.push((view_id, ipc_msg));
                }
            }
        }

        messages
    }

    /// What `id`'s page posted with `window.ipc.postMessage` since the
    /// last drain.
    pub fn drain_view_ipc(&self, id: EngineViewId) -> Vec<IpcMessage> {
        let Some(view) = self.views.get(&id) else {
            return Vec::new();
        };
        let drained = view
            .bindings
            .as_ref()
            .map(|bindings| bindings.drain_ipc_queue())
            .unwrap_or_default();
        if !view.app_owned {
            log_ignored_ipc(id, &drained);
            return Vec::new();
        }
        drained
    }

    /// What the internal page in view `id` ([`Self::load_internal_page_as`])
    /// posted since the last drain, with the navigation id of that
    /// document. Empty for any other document.
    pub fn drain_view_internal_reads(&self, id: EngineViewId) -> (u64, Vec<String>) {
        let Some(view) = self.views.get(&id) else {
            return (0, Vec::new());
        };
        let reads = view
            .bindings
            .as_ref()
            .filter(|bindings| bindings.is_internal_page())
            .map(|bindings| bindings.drain_internal_reads())
            .unwrap_or_default();
        (view.nav_id, reads)
    }

    /// Hand `response_json` (a JSON value) to the internal page that asked,
    /// as a `hiwave-response` event at its window. Only while view `id`
    /// still shows that document: navigation `nav_id`, built as an internal
    /// page. Returns whether it was delivered.
    pub fn answer_view_internal_read(
        &mut self,
        id: EngineViewId,
        nav_id: u64,
        response_json: &str,
    ) -> bool {
        let same_document = self.views.get(&id).is_some_and(|view| {
            view.nav_id == nav_id
                && view.live_bindings().is_some_and(|bindings| bindings.is_internal_page())
        });
        if !same_document {
            return false;
        }
        // The answer is data: parsed from a string literal, never spliced in
        // as script.
        let literal = serde_json::to_string(response_json).unwrap_or_else(|_| "\"null\"".to_string());
        let script = format!(
            "window.dispatchEvent(new CustomEvent('hiwave-response', {{ detail: JSON.parse({literal}) }})); 0"
        );
        self.execute_script(id, &script).is_ok()
    }

    /// Check if any view has pending IPC messages.
    pub fn has_pending_ipc(&self) -> bool {
        self.views.values().any(|v| {
            v.bindings
                .as_ref()
                .map(|b| b.has_pending_ipc())
                .unwrap_or(false)
        })
    }
}

/// CH3.A7: IPC from a view the app does not own is dropped. The log names
/// each message's `cmd` (when it is a plain identifier) and its size,
/// never the body: a page's text must not reach the log.
fn log_ignored_ipc(view: EngineViewId, messages: &[IpcMessage]) {
    for message in messages {
        warn!(
            ?view,
            cmd = %ipc_cmd_shape(&message.payload),
            bytes = message.payload.len(),
            "IPC from a view the app does not own ignored"
        );
    }
}

/// The `cmd` of an IPC body when it is a short `[a-z0-9_]` name, else a
/// placeholder; nothing else of the body.
fn ipc_cmd_shape(payload: &str) -> String {
    let cmd = serde_json::from_str::<serde_json::Value>(payload)
        .ok()
        .and_then(|v| v.get("cmd").and_then(|c| c.as_str()).map(str::to_owned));
    match cmd {
        Some(c)
            if !c.is_empty()
                && c.len() <= 48
                && c.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') =>
        {
            c
        }
        Some(_) => "<non-identifier>".to_string(),
        None => "<no cmd>".to_string(),
    }
}

/// Builder for Engine.
pub struct EngineBuilder {
    config: EngineConfig,
    interceptor: Option<rustkit_net::RequestInterceptor>,
    /// MEDIA-AVF step 3 (`avfoundation_media`).
    #[cfg(target_os = "macos")]
    avf_media: bool,
}

impl EngineBuilder {
    /// Create a new builder.
    pub fn new() -> Self {
        Self {
            config: EngineConfig::default(),
            interceptor: None,
            #[cfg(target_os = "macos")]
            avf_media: false,
        }
    }

    /// Set a request interceptor for filtering network requests.
    pub fn request_interceptor(mut self, interceptor: rustkit_net::RequestInterceptor) -> Self {
        self.interceptor = Some(interceptor);
        self
    }

    /// Set the user agent.
    pub fn user_agent(mut self, user_agent: impl Into<String>) -> Self {
        self.config.user_agent = user_agent.into();
        self
    }

    /// Enable or disable JavaScript.
    pub fn javascript_enabled(mut self, enabled: bool) -> Self {
        self.config.javascript_enabled = enabled;
        self
    }

    /// Enable or disable cookies.
    pub fn cookies_enabled(mut self, enabled: bool) -> Self {
        self.config.cookies_enabled = enabled;
        self
    }

    /// Set the default background color.
    pub fn background_color(mut self, color: [f64; 4]) -> Self {
        self.config.background_color = color;
        self
    }

    /// Set the entire configuration at once.
    pub fn with_config(mut self, config: EngineConfig) -> Self {
        self.config = config;
        self
    }

    /// Disable animations for deterministic parity testing.
    pub fn disable_animations(mut self, disable: bool) -> Self {
        self.config.disable_animations = disable;
        self
    }

    /// Set the wall-clock budget for a page's scripts on the load path
    /// (`EngineConfig::script_budget_ms`).
    pub fn script_budget_ms(mut self, ms: u64) -> Self {
        self.config.script_budget_ms = ms;
        self
    }

    /// How far the page's virtual timer clock runs after `load` (`EngineConfig::timer_horizon_ms`;
    /// `LIVE_TIMER_HORIZON_MS` for a page that runs live).
    pub fn timer_horizon_ms(mut self, ms: u64) -> Self {
        self.config.timer_horizon_ms = ms;
        self
    }

    /// Iterations one loop may run (`EngineConfig::script_loop_iteration_limit`).
    pub fn script_loop_iteration_limit(mut self, limit: u64) -> Self {
        self.config.script_loop_iteration_limit = limit;
        self
    }

    /// Stop a script still running when the budget is spent
    /// (`EngineConfig::interrupt_scripts_at_budget`).
    pub fn interrupt_scripts_at_budget(mut self, interrupt: bool) -> Self {
        self.config.interrupt_scripts_at_budget = interrupt;
        self
    }

    /// Budget for the script of one live turn or one input event
    /// (`EngineConfig::live_turn_budget_ms`).
    pub fn live_turn_budget_ms(mut self, ms: u64) -> Self {
        self.config.live_turn_budget_ms = ms;
        self
    }

    /// Where a live script is stopped, apart from the turn's allowance
    /// (`EngineConfig::live_script_stop_ms`).
    pub fn live_script_stop_ms(mut self, ms: u64) -> Self {
        self.config.live_script_stop_ms = Some(ms);
        self
    }

    /// Copy, cut and paste use the system clipboard
    /// (`EngineConfig::system_clipboard`).
    pub fn system_clipboard(mut self, on: bool) -> Self {
        self.config.system_clipboard = on;
        self
    }

    /// The embedder follows a page's own navigations
    /// (`EngineConfig::follows_script_navigation`).
    pub fn follows_script_navigation(mut self, follows: bool) -> Self {
        self.config.follows_script_navigation = follows;
        self
    }

    /// Requests made after the `load` event go to the live loop
    /// (`EngineConfig::post_load_requests_live`).
    /// Load same-origin `<iframe>` documents (`EngineConfig::nested_contexts`).
    pub fn nested_contexts(mut self, on: bool) -> Self {
        self.config.nested_contexts = on;
        self
    }

    pub fn post_load_requests_live(mut self, live: bool) -> Self {
        self.config.post_load_requests_live = live;
        self
    }

    /// The configuration the engine will be built with.
    pub fn config(&self) -> &EngineConfig {
        &self.config
    }

    /// Set an optional replay proxy URL for deterministic testing (test-only).
    pub fn replay_proxy(mut self, proxy: Option<Url>) -> Self {
        self.config.replay_proxy = proxy;
        self
    }

    /// Share `jar` with other engines instead of a jar of this engine's own
    /// (MULTI-VIEW-TABS: one jar for every tab).
    pub fn cookie_jar(mut self, jar: Arc<rustkit_net::CookieJar>) -> Self {
        self.config.cookie_jar = Some(jar);
        self
    }

    /// MEDIA-AVF step 3: media elements play through AVFoundation, on the main-thread
    /// `MediaHost` (`rustkit_media::avf_host`). The main thread's queue has to drain
    /// (AppKit's does in the app).
    #[cfg(target_os = "macos")]
    pub fn avfoundation_media(mut self, on: bool) -> Self {
        self.avf_media = on;
        self
    }

    /// Build the engine.
    pub fn build(self) -> Result<Engine, EngineError> {
        let media = self.media_backend();
        let mut engine = Engine::with_interceptor(self.config, self.interceptor)?;
        engine.media_backend = media;
        Ok(engine)
    }

    /// Build a page engine on the caller. The content thread calls this on
    /// itself; the window does not.
    pub fn build_page(self, nav_seq: Arc<AtomicU64>) -> Result<Engine, EngineError> {
        let media = self.media_backend();
        let mut engine = Engine::new_page(self.config, self.interceptor, nav_seq)?;
        engine.media_backend = media;
        Ok(engine)
    }

    fn media_backend(&self) -> Option<Arc<dyn rustkit_media::host::MediaBackend>> {
        #[cfg(target_os = "macos")]
        if self.avf_media {
            return Some(Arc::new(rustkit_media::avf_host::AvfHost::new()));
        }
        None
    }
}

impl Default for EngineBuilder {
    fn default() -> Self {
        Self::new()
    }
}

/// One Storage operation from a document's script (`DomBindings::set_web_storage`).
fn storage_call(
    tab: u64,
    origin: &str,
    url: &str,
    area: &str,
    op: &str,
    key: Option<String>,
    value: Option<String>,
) -> rustkit_js::JsValue {
    use rustkit_js::JsValue;
    let area = match area {
        "local" => web_storage::Area::Local,
        "session" => web_storage::Area::Session,
        _ => return JsValue::Undefined,
    };
    match web_storage::call(area, tab, origin, url, op, key.as_deref(), value.as_deref()) {
        Err(()) => JsValue::Boolean(false),
        Ok(web_storage::Answer::Value(v)) => v.map_or(JsValue::Null, JsValue::String),
        Ok(web_storage::Answer::Length(n)) => JsValue::Number(n as f64),
        Ok(web_storage::Answer::Keys(keys)) => JsValue::String(serde_json::to_string(&keys).unwrap_or_default()),
        Ok(web_storage::Answer::Done) => JsValue::Boolean(true),
    }
}

#[cfg(test)]
#[path = "tests/lib_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "tests/grad_suffix_tests.rs"]
mod grad_suffix_tests;

#[cfg(test)]
#[path = "tests/element_identity_tests.rs"]
mod element_identity_tests;

#[cfg(test)]
#[path = "tests/scroll_wiring_tests.rs"]
mod scroll_wiring_tests;

#[cfg(test)]
#[path = "tests/button_children_tests.rs"]
mod button_children_tests;

// Needs a headless view: `cargo test -p rustkit-engine --features headless`.
#[cfg(all(test, feature = "headless"))]
#[path = "tests/background_image_fetch_tests.rs"]
mod background_image_fetch_tests;

#[cfg(test)]
#[path = "tests/svg_image_tests.rs"]
mod svg_image_tests;

#[cfg(test)]
#[path = "tests/link_click_tests.rs"]
mod link_click_tests;

#[cfg(test)]
#[path = "tests/web_font_tests.rs"]
mod web_font_tests;

#[cfg(test)]
#[path = "tests/node_identity_tests.rs"]
mod node_identity_tests;

#[cfg(test)]
#[path = "tests/form_typing_tests.rs"]
mod form_typing_tests;

#[cfg(test)]
#[path = "tests/form_submit_tests.rs"]
mod form_submit_tests;

#[cfg(test)]
#[path = "tests/edit_state_lifecycle_tests.rs"]
mod edit_state_lifecycle_tests;

#[cfg(test)]
#[path = "tests/relative_url_tests.rs"]
mod relative_url_tests;


#[cfg(test)]
#[path = "tests/visual_rect_tests.rs"]
mod visual_rect_tests;

#[cfg(test)]
thread_local! {
    /// How many elements a script query asked the matcher about (see
    /// `SelectorMatcher::node_matches`).
    static QUERY_NODE_VISITS: Cell<u64> = const { Cell::new(0) };
    /// How many times the full selector matcher ran on this thread.
    static FULL_SELECTOR_MATCHES: Cell<u64> = const { Cell::new(0) };
    /// How many times a script query built an element's ancestor and
    /// sibling context (see `SelectorMatcher::node_matches`).
    static QUERY_CONTEXT_BUILDS: Cell<u64> = const { Cell::new(0) };
    /// How many of its parent's children a script query read to place an
    /// element among its siblings (see `SelectorMatcher::node_matches`).
    static QUERY_SIBLING_VISITS: Cell<u64> = const { Cell::new(0) };
    /// How many times a script query copied an element's tag name to lowercase it
    /// (`SelectorMatcher::node_matches`; ALLOC-SOURCES).
    static QUERY_TAG_COPIES: Cell<u64> = const { Cell::new(0) };
    /// How many ancestor and sibling keys a script query built: each copies an
    /// element's tag name, classes and id (`SelectorMatcher::node_matches`;
    /// NODE-MATCHES-NO-COPY).
    static QUERY_KEY_BUILDS: Cell<u64> = const { Cell::new(0) };
    /// How many rule-index candidates were tried against an element on this
    /// thread (the cascade's and the `::before`/`::after` lists').
    static CANDIDATE_VISITS: Cell<u64> = const { Cell::new(0) };
    /// How many times a selector string was tokenized on this thread.
    static SELECTOR_TOKENIZATIONS: Cell<u64> = const { Cell::new(0) };
    /// How many selectors the ancestor filter rejected on this thread.
    static ANCESTOR_FILTER_REJECTS: Cell<u64> = const { Cell::new(0) };
}

/// Pure `SelectorMatcher` pins that do not need a GPU / compositor. Kept
/// off the macOS-only `rule_prefilter_tests` gate so Linux CI exercises them.
#[cfg(test)]
#[path = "tests/selector_is_escape_tests.rs"]
mod selector_is_escape_tests;

/// Portable pins for `pseudo_list_base` (#684). Headless
/// `box_sizing_inherit_tests` cover the full cascade; these prove the
/// selector-list half without a GPU.
#[cfg(test)]
#[path = "tests/pseudo_list_base_tests.rs"]
mod pseudo_list_base_tests;

// The cascade tests use a real Engine, also available in headless builds.
#[cfg(all(test, any(target_os = "macos", feature = "headless")))]
#[path = "tests/rule_prefilter_tests.rs"]
mod rule_prefilter_tests;

// ── ported from hiwave-windows (transform/animation/position/overflow/
//    text-decoration/flex wiring tests, #48-#50, #62, #64, #66) ──
//
// The Windows tree called a receiver-less `Engine::apply_declaration`; here
// the production path is `Engine::apply_style_property(&self, ..)`, so each
// test builds its own Engine. `Engine::new` takes the GPU test guard
// (`test_gpu`), which already keeps wgpu adapter init from running
// concurrently (hiwave-windows #51). A module mutex around it is a second
// lock taken in the other order: a test that builds two engines holds the
// guard and waits for the mutex, while its neighbour holds the mutex and
// waits for the guard.
#[cfg(test)]
#[path = "tests/cascade_wire_tests.rs"]
mod cascade_wire_tests;

// Needs Engine::create_headless_view, which only exists with the
// `headless` feature (cargo test --workspace enables it via parity-capture;
// a bare `-p rustkit-engine` does not).
#[cfg(all(test, feature = "headless"))]
#[path = "tests/history_traversal_tests.rs"]
mod history_traversal_tests;

// Needs Engine::create_headless_view, which only exists with the
// `headless` feature (cargo test --workspace enables it via parity-capture;
// a bare `-p rustkit-engine` does not).
#[cfg(all(test, feature = "headless"))]
#[path = "tests/stop_navigation_tests.rs"]
mod stop_navigation_tests;

// Needs a headless view: `cargo test -p rustkit-engine --features headless`.
#[cfg(all(test, target_os = "macos", feature = "headless"))]
#[path = "tests/remote_font_tests.rs"]
mod remote_font_tests;

#[cfg(all(test, feature = "headless"))]
#[path = "tests/page_script_tests.rs"]
mod page_script_tests;



#[cfg(test)]
#[path = "tests/style_share_tests.rs"]
mod style_share_tests;

#[cfg(test)]
#[path = "tests/incremental_restyle_tests.rs"]
mod incremental_restyle_tests;

// ── ported from hiwave-windows: paint-order / border-radius / display-list
//    reftest control / descendant selectors / UA heading scale / external
//    CSS lifetime (#54, #59, #60, #62, #68, #74, #75) ──
//
// Each test drives the real engine paths (build_layout_from_document +
// DisplayList::build, selector_matches, compute_style_for_element,
// load_html) on one Engine; `Engine::new` takes the GPU test guard
// (hiwave-windows #51).
#[cfg(test)]
#[path = "tests/windows_engine_pins.rs"]
mod windows_engine_pins;

// ── ported from hiwave-windows `a_leg_engine_path_guards` (#73): the A-leg
//    cascade contracts guarded at the ENGINE path — custom properties, canvas
//    background propagation, background-clip:text, inherited text-align,
//    whitespace between block siblings, and line-height:normal. ──
#[cfg(test)]
#[path = "tests/windows_a_leg_pins.rs"]
mod windows_a_leg_pins;

// ── css-logical-1 margin / padding / inset (realsite B3): the flow-relative
//    names had no arms, so they were dropped. ──
#[cfg(test)]
#[path = "tests/logical_property_tests.rs"]
mod logical_property_tests;

// `gap` is `<row-gap> <column-gap>?`: one value sets both, two set each.
// The two-value form was handed whole to `parse_length`, which fails on
// it, so `gap: 10px 20px` set neither (nested layout matrix,
// `gap-two-value-shorthand-dropped`).
#[cfg(test)]
#[path = "tests/gap_shorthand_tests.rs"]
mod gap_shorthand_tests;

// ── float / clear (realsite B3). Nothing parsed the two properties, and
//    the main flow loop never placed a float, so every float laid out as a
//    block and every clearfix did nothing. ──
#[cfg(test)]
#[path = "tests/float_clear_tests.rs"]
mod float_clear_tests;

// An empty block whose only size is `aspect-ratio` (css-sizing-4 §5): its
// width fills the line and its height follows from the ratio, so it is not
// an empty block and must stay in the tree. It was dropped as one, with
// its height and everything below it (nested layout matrix,
// `aspect-ratio-only-empty-block-dropped`).
#[cfg(test)]
#[path = "tests/aspect_ratio_empty_block_tests.rs"]
mod aspect_ratio_empty_block_tests;

// ── url() in an external stylesheet resolves against THAT SHEET's URL
//    (CSS Values 4 §4.2), not the document's. github's fonts live beside
//    its CSS on github.githubassets.com and were fetched from github.com. ──
#[cfg(test)]
#[path = "tests/css_url_base_tests.rs"]
mod css_url_base_tests;

#[cfg(all(test, feature = "headless"))]
#[path = "tests/css_url_base_engine_tests.rs"]
mod css_url_base_engine_tests;

// Needs a headless view: `cargo test -p rustkit-engine --features headless`.
#[cfg(all(test, target_os = "macos", feature = "headless"))]
#[path = "tests/web_font_format_tests.rs"]
mod web_font_format_tests;

// Needs a headless view: `cargo test -p rustkit-engine --features headless`.
#[cfg(all(test, target_os = "macos", feature = "headless"))]
#[path = "tests/rounded_paint_frame_tests.rs"]
mod rounded_paint_frame_tests;

// Needs a headless view: `cargo test -p rustkit-engine --features headless`.
#[cfg(all(test, target_os = "macos", feature = "headless"))]
#[path = "tests/referrer_tests.rs"]
mod referrer_tests;

// Needs a headless view: `cargo test -p rustkit-engine --features headless`.
#[cfg(all(test, target_os = "macos", feature = "headless"))]
#[path = "tests/image_loader_routing_tests.rs"]
mod image_loader_routing_tests;

// ── A document that is not UTF-8 (NAV-UTF8-REFUSED, WEB-1000 12-04: vk.com,
//    vk.ru, netease, userapi). The navigation read the body as strict UTF-8 and
//    failed the load ("body is not UTF-8"); Chrome decodes it by the HTML
//    encoding sniffing algorithm: BOM, then the Content-Type charset, then a
//    <meta> in the first 1024 bytes, then a default. ──
#[cfg(all(test, feature = "headless"))]
#[path = "tests/document_encoding_tests.rs"]
mod document_encoding_tests;

// Needs a headless view: `cargo test -p rustkit-engine --features headless`.
#[cfg(all(test, feature = "headless"))]
#[path = "tests/svg_content_type_tests.rs"]
mod svg_content_type_tests;

// ── grid-template-areas / grid-area / grid-template (wikipedia's page grid).
//    Layout resolved named areas already, but no arm parsed any of the three
//    properties, named lines parsed as `auto`, and `minmax(0,1fr)` / `rem`
//    tracks were dropped, so every Vector 2022 grid stacked as one column. ──
#[cfg(test)]
#[path = "tests/grid_template_areas_tests.rs"]
mod grid_template_areas_tests;

#[cfg(all(test, feature = "headless"))]
#[path = "tests/script_dom_flush_tests.rs"]
mod script_dom_flush_tests;

#[cfg(all(test, feature = "headless"))]
#[path = "tests/script_selector_tests.rs"]
mod script_selector_tests;

// CSS Color 5 `light-dark()`. linkedin's layered bundle defines every theme
// colour as `light-dark(var(--a), var(--b))` in a custom property; none of
// them applied, so links painted UA blue and buttons UA grey.
#[cfg(test)]
#[path = "tests/light_dark_tests.rs"]
mod light_dark_tests;

#[cfg(test)]
#[path = "tests/pseudo_inheritance_tests.rs"]
mod pseudo_inheritance_tests;

#[cfg(test)]
#[path = "tests/blockify_tests.rs"]
mod blockify_tests;

#[cfg(test)]
#[path = "tests/grid_relative_size_contribution_tests.rs"]
mod grid_relative_size_contribution_tests;

#[cfg(test)]
#[path = "tests/flex_relative_length_tests.rs"]
mod flex_relative_length_tests;

// HTML §15.3.1 (the rendering section's UA sheet): `[hidden]`, a closed
// `<dialog>`, a popover that is not showing, and `<template>` generate no
// box. RustKit painted all four (shopify's "Choose a region & language"
// popover sat over its hero). They are UA rules, so author `display` wins.
#[cfg(all(test, feature = "headless"))]
#[path = "tests/ua_hidden_tests.rs"]
mod ua_hidden_tests;

// With scripting on, the contents of `<noscript>` are text, not elements
// (HTML 13.2.6.4.4 and 13.2.6.4.7), so a `<style>` or `<link rel=stylesheet>`
// written there is no sheet. Our parser builds the elements either way, and
// the sheet collectors took them: google's results page ships
// `<noscript><style>table,div,span,p{display:none}</style></noscript>` and
// painted nothing at all (hand test H14).
#[cfg(all(test, feature = "headless"))]
#[path = "tests/noscript_style_tests.rs"]
mod noscript_style_tests;

// An id followed by more of the compound (`#x.c`, `#x:hover`, `#x[a]`) never
// matched: all three subject matchers took the whole remainder after `#` as
// the id. linkedin's layered bundle and many real sheets write these.
#[cfg(all(test, feature = "headless"))]
#[path = "tests/id_compound_selector_tests.rs"]
mod id_compound_selector_tests;

#[cfg(test)]
#[path = "tests/flex_zero_size_tests.rs"]
mod flex_zero_size_tests;

// css-transforms-2 §5/§6: `translate`, `rotate` and `scale` are properties
// of their own, applied in that order ahead of `transform`. RustKit dropped
// all three, and Tailwind v4 writes every translate/rotate/scale utility
// through them (shopify's skip link, `translate: 0 -200%`, painted top-left).
#[cfg(test)]
#[path = "tests/individual_transform_tests.rs"]
mod individual_transform_tests;

#[cfg(test)]
#[path = "tests/grid_fixed_track_tests.rs"]
mod grid_fixed_track_tests;

#[cfg(test)]
#[path = "tests/flex_empty_item_cross_tests.rs"]
mod flex_empty_item_cross_tests;

#[cfg(test)]
#[path = "tests/flex_indefinite_column_grow_tests.rs"]
mod flex_indefinite_column_grow_tests;

#[cfg(test)]
#[path = "tests/empty_formatting_root_margin_tests.rs"]
mod empty_formatting_root_margin_tests;

#[cfg(test)]
#[path = "tests/pseudo_element_display_tests.rs"]
mod pseudo_element_display_tests;

#[cfg(test)]
#[path = "tests/text_provenance_tests.rs"]
mod text_provenance_tests;

#[cfg(test)]
#[path = "tests/control_semantics_tests.rs"]
mod control_semantics_tests;

#[cfg(test)]
#[path = "tests/walk_smalls_tests.rs"]
mod walk_smalls_tests;

// ── sticky-scroll `.overflow-content`: a percentage inset inside a grid
//    item's child, measured through the real cascade. ──
#[cfg(test)]
#[path = "tests/grid_item_child_abspos_tests.rs"]
mod grid_item_child_abspos_tests;

// Needs a headless view: `cargo test -p rustkit-engine --features headless`.
#[cfg(all(test, target_os = "macos", feature = "headless"))]
#[path = "tests/error_response_tests.rs"]
mod error_response_tests;

#[cfg(test)]
#[path = "tests/scroll_extent_tests.rs"]
mod scroll_extent_tests;

// ── `<style>` sheet cache and O(1) rule-index reuse (`RUSTKIT_SHEET_CACHE`) ──
#[cfg(test)]
#[path = "tests/sheet_cache_tests.rs"]
mod sheet_cache_tests;

// `clip-path` basic shapes (CSS Masking 1 §5.1) were parsed by nothing and
// painted by nothing: every clipped box painted whole. Reduced page:
// docs/diagnostics/2026-10-23/css_clip_path.html.
#[cfg(test)]
#[path = "tests/clip_path_pins.rs"]
mod clip_path_pins;

#[cfg(test)]
#[path = "tests/filter_pins.rs"]
mod filter_pins;
