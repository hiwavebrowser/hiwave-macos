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
mod engine_input;
mod engine_forms;
mod script_budget;
use script_budget::*;
mod engine_live;
mod engine_anim_frame;
mod engine_scripts;
mod engine_script_flush;
use engine_script_flush::*;
mod engine_nav;
use engine_forms::*;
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

}



impl Engine {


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
