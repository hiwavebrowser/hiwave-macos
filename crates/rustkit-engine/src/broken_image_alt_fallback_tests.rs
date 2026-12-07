//! BROKEN-IMAGE-ALT-FALLBACK: how an `<img>` whose image is not there is laid
//! out, against Chrome for Testing 148 (800 x 600, served over loopback).
//!
//! An image is broken when it names nothing (no `src`, an empty one) or its
//! load failed (an error status, bytes that do not decode, an empty body:
//! what a site HAR recorded without image bodies replays as). Chrome then
//! follows HTML's rendering rules for images (§15.4.1), not the 150x150
//! replaced placeholder the engine gave every image it had no data for:
//!
//! - with alt text it is a NON-replaced box of its own `display`: inline
//!   (its width and height do not apply) holding a 16 x 16 icon, floated
//!   left, and the alt text; block-level (`display: block`, a flex or grid
//!   item, a float) with its width, height and the `width`/`height`
//!   attributes' ratio applying as to any block, so `max-width: 100%` does
//!   not make it compressible: its min-content contribution is its width;
//! - with no alt text and a size on each axis (CSS or the attribute) it is
//!   a box of those sizes, which the engine keeps as the replaced box;
//! - with no `alt` attribute (and a `src`) and not both sizes it holds the
//!   16 x 16 icon;
//! - with `alt=""`, or with neither `src` nor `alt`, it holds nothing.
//!
//! A min-content case (`mc-`) measures its box as the item of a
//! `grid-template-columns: min-content` grid. Every case sits in its own
//! `position: relative; display: flow-root` container; a cell is the border box of `#o-<case>` from its container's
//! corner, `x,y,w,h`. Chrome gives the same numbers for each case on a page
//! of its own (`nope.png` is not served: the test server answers it with a
//! non-image body, the probe server with a 404).

use super::*;
use crate::script_net_tests::serve_byte_routes;

const PAGE: &str = r##"<!doctype html><html><head><style>body{margin:0} .c{position:relative;display:flow-root;width:800px}</style></head><body><div class=c id=c-nosrc-alt><img id=o-nosrc-alt alt="Hello world"></div><div class=c id=c-nosrc-noalt><img id=o-nosrc-noalt></div><div class=c id=c-emptysrc-alt><img id=o-emptysrc-alt src='' alt="Hello world"></div><div class=c id=c-404-alt><img id=o-404-alt src=nope.png alt="Hello world"></div><div class=c id=c-404-noalt><img id=o-404-noalt src=nope.png></div><div class=c id=c-404-emptyalt><img id=o-404-emptyalt src=nope.png alt=''></div><div class=c id=c-404-alt-wh><img id=o-404-alt-wh src=nope.png alt="Hello world" width=200 height=100></div><div class=c id=c-404-noalt-wh><img id=o-404-noalt-wh src=nope.png width=200 height=100></div><div class=c id=c-404-emptyalt-wh><img id=o-404-emptyalt-wh src=nope.png alt='' width=200 height=100></div><div class=c id=c-404-alt-w><img id=o-404-alt-w src=nope.png alt="Hello world" width=200></div><div class=c id=c-404-alt-h><img id=o-404-alt-h src=nope.png alt="Hello world" height=100></div><div class=c id=c-404-alt-small-wh><img id=o-404-alt-small-wh src=nope.png alt="Hello world" width=10 height=10></div><div class=c id=c-nosrc-alt-wh><img id=o-nosrc-alt-wh alt="Hello world" width=200 height=100></div><div class=c id=c-404-alt-wh-pct><div style='width:300px'><img id=o-404-alt-wh-pct src=nope.png alt="Hello world" width=600 height=300 style='width:100%;height:auto'></div></div><div class=c id=c-404-alt-wh-maxw><div style='width:300px'><img id=o-404-alt-wh-maxw src=nope.png alt="Hello world" width=600 height=300 style='max-width:100%;height:auto'></div></div><div class=c id=c-404-alt-css-wh><img id=o-404-alt-css-wh src=nope.png alt="Hello world" style='width:150px;height:50px'></div><div class=c id=c-404-alt-after-text><div style='width:400px'>Before <img id=o-404-alt-after-text src=nope.png alt="Hello world"> after</div></div><div class=c id=c-404-alt-wh-after-text><div style='width:400px'>Before <img id=o-404-alt-wh-after-text src=nope.png alt="Hello world" width=200 height=100> after</div></div><div class=c id=c-block-404-alt><div id=o-block-404-alt><img src=nope.png alt="Hello world"></div></div><div class=c id=c-block-404-alt-wh><div id=o-block-404-alt-wh><img src=nope.png alt="Hello world" width=200 height=100></div></div><div class=c id=c-block-404-noalt><div id=o-block-404-noalt><img src=nope.png></div></div><div class=c id=c-block-404-noalt-wh><div id=o-block-404-noalt-wh><img src=nope.png width=200 height=100></div></div><div class=c id=c-mc-404-alt><div style='display:grid;grid-template-columns:min-content'><div id=o-mc-404-alt><img src=nope.png alt="Hello world"></div></div></div><div class=c id=c-mc-404-alt-wh><div style='display:grid;grid-template-columns:min-content'><div id=o-mc-404-alt-wh><img src=nope.png alt="Hello world" width=200 height=100></div></div></div><div class=c id=c-mc-404-alt-wh-pct><div style='display:grid;grid-template-columns:min-content'><div id=o-mc-404-alt-wh-pct><img src=nope.png alt="Hello world" width=600 height=300 style='width:100%;height:auto'></div></div></div><div class=c id=c-mc-404-alt-wh-maxw><div style='display:grid;grid-template-columns:min-content'><div id=o-mc-404-alt-wh-maxw><img src=nope.png alt="Hello world" width=600 height=300 style='max-width:100%;height:auto'></div></div></div><div class=c id=c-mc-404-noalt-wh-pct><div style='display:grid;grid-template-columns:min-content'><div id=o-mc-404-noalt-wh-pct><img src=nope.png width=600 height=300 style='width:100%;height:auto'></div></div></div><div class=c id=c-grid-404-alt><div style='display:grid;grid-template-columns:auto 1fr;width:400px'><div id=o-grid-404-alt><img src=nope.png alt="Hello world"></div><div>x</div></div></div><div class=c id=c-grid-404-alt-wh><div style='display:grid;grid-template-columns:auto 1fr;width:400px'><div id=o-grid-404-alt-wh><img src=nope.png alt="Hello world" width=200 height=100></div><div>x</div></div></div><div class=c id=c-grid-404-alt-wh-pct><div style='display:grid;grid-template-columns:auto 1fr;width:400px'><div id=o-grid-404-alt-wh-pct><img src=nope.png alt="Hello world" width=600 height=300 style='width:100%;height:auto'></div><div>x</div></div></div><div class=c id=c-grid-404-alt-wh-pct-item><div style='display:grid;grid-template-columns:auto 1fr;width:400px'><img id=o-grid-404-alt-wh-pct-item src=nope.png alt="Hello world" width=600 height=300 style='width:100%;height:auto'><div>x</div></div></div><div class=c id=c-grid-404-noalt-wh-pct><div style='display:grid;grid-template-columns:auto 1fr;width:400px'><div id=o-grid-404-noalt-wh-pct><img src=nope.png width=600 height=300 style='width:100%;height:auto'></div><div>x</div></div></div><div class=c id=c-flex-404-alt><div style='display:flex;width:300px'><div id=o-flex-404-alt><img src=nope.png alt="Hello world"></div><div style='flex:1'>x</div></div></div><div class=c id=c-flex-404-alt-wh><div style='display:flex;width:300px'><div id=o-flex-404-alt-wh><img src=nope.png alt="Hello world" width=200 height=100></div><div style='flex:1'>x</div></div></div><div class=c id=c-flex-404-alt-wh-pct><div style='display:flex;width:300px'><div id=o-flex-404-alt-wh-pct><img src=nope.png alt="Hello world" width=600 height=300 style='width:100%;height:auto'></div><div style='flex:1'>x</div></div></div><div class=c id=c-flex-404-alt-wh-item><div style='display:flex;width:300px'><img id=o-flex-404-alt-wh-item src=nope.png alt="Hello world" width=600 height=300><div style='flex:1'>x</div></div></div><div class=c id=c-flex-404-alt-item><div style='display:flex;width:300px'><img id=o-flex-404-alt-item src=nope.png alt="Hello world"><div style='flex:1'>x</div></div></div><div class=c id=c-blk-404-alt><img id=o-blk-404-alt src=nope.png alt="Hello world" style='display:block'></div><div class=c id=c-blk-404-alt-wh><img id=o-blk-404-alt-wh src=nope.png alt="Hello world" width=200 height=100 style='display:block'></div><div class=c id=c-blk-404-alt-w><img id=o-blk-404-alt-w src=nope.png alt="Hello world" width=200 style='display:block'></div><div class=c id=c-blk-404-alt-h><img id=o-blk-404-alt-h src=nope.png alt="Hello world" height=100 style='display:block'></div><div class=c id=c-blk-404-noalt><img id=o-blk-404-noalt src=nope.png style='display:block'></div><div class=c id=c-blk-404-noalt-wh><img id=o-blk-404-noalt-wh src=nope.png width=200 height=100 style='display:block'></div><div class=c id=c-blk-404-emptyalt><img id=o-blk-404-emptyalt src=nope.png alt='' style='display:block'></div><div class=c id=c-blk-nosrc-alt-wh><img id=o-blk-nosrc-alt-wh alt="Hello world" width=200 height=100 style='display:block'></div><div class=c id=c-blk-404-alt-wh-maxw><div style='width:300px'><img id=o-blk-404-alt-wh-maxw src=nope.png alt="Hello world" width=600 height=300 style='display:block;max-width:100%;height:auto'></div></div><div class=c id=c-blk-404-alt-wh-hauto><img id=o-blk-404-alt-wh-hauto src=nope.png alt="Hello world" width=600 height=300 style='display:block;height:auto'></div><div class=c id=c-blk-404-alt-wh-wauto-h><img id=o-blk-404-alt-wh-wauto-h src=nope.png alt="Hello world" width=600 height=300 style='display:block;width:auto;height:150px'></div><div class=c id=c-ib-404-alt-wh><img id=o-ib-404-alt-wh src=nope.png alt="Hello world" width=200 height=100 style='display:inline-block'></div><div class=c id=c-ib-404-alt><img id=o-ib-404-alt src=nope.png alt="Hello world" style='display:inline-block'></div><div class=c id=c-mc-blk-404-alt-wh-maxw><div style='display:grid;grid-template-columns:min-content'><div id=o-mc-blk-404-alt-wh-maxw><img src=nope.png alt="Hello world" width=600 height=300 style='display:block;max-width:100%;height:auto'></div></div></div><div class=c id=c-mc-blk-404-alt><div style='display:grid;grid-template-columns:min-content'><div id=o-mc-blk-404-alt><img src=nope.png alt="Hello world" style='display:block'></div></div></div><div class=c id=c-mc-blk-404-noalt-wh-maxw><div style='display:grid;grid-template-columns:min-content'><div id=o-mc-blk-404-noalt-wh-maxw><img src=nope.png width=600 height=300 style='display:block;max-width:100%;height:auto'></div></div></div><div class=c id=c-grid-blk-404-alt-wh-maxw><div style='display:grid;grid-template-columns:auto 1fr;width:400px'><div id=o-grid-blk-404-alt-wh-maxw><img src=nope.png alt="Hello world" width=600 height=300 style='display:block;max-width:100%;height:auto'></div><div>x</div></div></div><div class=c id=c-grid-blk-404-noalt-wh-maxw><div style='display:grid;grid-template-columns:auto 1fr;width:400px'><div id=o-grid-blk-404-noalt-wh-maxw><img src=nope.png width=600 height=300 style='display:block;max-width:100%;height:auto'></div><div>x</div></div></div><div class=c id=c-flex-blk-404-alt-wh-maxw><div style='display:flex;width:300px'><div id=o-flex-blk-404-alt-wh-maxw><img src=nope.png alt="Hello world" width=600 height=300 style='display:block;max-width:100%;height:auto'></div><div style='flex:1'>x</div></div></div><div class=c id=c-flex-404-alt-wh-maxw-item><div style='display:flex;width:300px'><img id=o-flex-404-alt-wh-maxw-item src=nope.png alt="Hello world" width=600 height=300 style='max-width:100%;height:auto'><div style='flex:1'>x</div></div></div><div class=c id=c-grid-404-alt-wh-item><div style='display:grid;grid-template-columns:auto 1fr;width:400px'><img id=o-grid-404-alt-wh-item src=nope.png alt="Hello world" width=200 height=100><div>x</div></div></div><div class=c id=c-grid-404-noalt-item><div style='display:grid;grid-template-columns:auto 1fr;width:400px'><img id=o-grid-404-noalt-item src=nope.png><div>x</div></div></div><div class=c id=c-404-noalt-w><img id=o-404-noalt-w src=nope.png width=200></div><div class=c id=c-404-noalt-h><img id=o-404-noalt-h src=nope.png height=100></div><div class=c id=c-404-noalt-css-wh><img id=o-404-noalt-css-wh src=nope.png style='width:150px;height:50px'></div><div class=c id=c-404-noalt-css-w><img id=o-404-noalt-css-w src=nope.png style='width:150px'></div><div class=c id=c-404-emptyalt-w><img id=o-404-emptyalt-w src=nope.png alt='' width=200></div><div class=c id=c-404-noalt-small-wh><img id=o-404-noalt-small-wh src=nope.png width=10 height=10></div><div class=c id=c-nosrc-noalt-wh><img id=o-nosrc-noalt-wh width=200 height=100></div><div class=c id=c-nosrc-emptyalt-wh><img id=o-nosrc-emptyalt-wh alt='' width=200 height=100></div><div class=c id=c-blk-404-noalt-w><img id=o-blk-404-noalt-w src=nope.png width=200 style='display:block'></div><div class=c id=c-blk-nosrc-noalt><img id=o-blk-nosrc-noalt style='display:block'></div><div class=c id=c-mc-404-noalt-wh-maxw><div style='display:grid;grid-template-columns:min-content'><div id=o-mc-404-noalt-wh-maxw><img src=nope.png width=600 height=300 style='max-width:100%;height:auto'></div></div></div><div class=c id=c-grid-404-noalt-wh-pct-item><div style='display:grid;grid-template-columns:auto 1fr;width:400px'><img id=o-grid-404-noalt-wh-pct-item src=nope.png width=600 height=300 style='width:100%;height:auto'><div>x</div></div></div><div class=c id=c-block-404-alt-2><div id=o-block-404-alt-2 style='width:400px'><img src=nope.png alt="Hello world"> <img src=nope.png alt="Hello world"></div></div><div class=c id=c-mc-404-alt-long><div style='display:grid;grid-template-columns:min-content'><div id=o-mc-404-alt-long><img src=nope.png alt='Hi'></div></div></div><div class=c id=c-blk-404-alt-pad><img id=o-blk-404-alt-pad src=nope.png alt="Hello world" style='display:block;padding:5px;border:2px solid'></div><div class=c id=c-abs-404-alt><img id=o-abs-404-alt src=nope.png alt="Hello world" style='position:absolute;top:0;left:0'></div><div class=c id=c-float-404-alt><img id=o-float-404-alt src=nope.png alt="Hello world" style='float:left'></div><div class=c id=c-float-404-alt-wh><img id=o-float-404-alt-wh src=nope.png alt="Hello world" width=200 height=100 style='float:left'></div><div class=c id=c-404-alt-lh><div id=o-404-alt-lh style='line-height:40px'><img src=nope.png alt="Hello world"></div></div><div class=c id=c-404-alt-font><img id=o-404-alt-font src=nope.png alt="Hello world" style='font-size:32px'></div><div class=c id=c-empty-blk-alt-wh-maxw-grid><div style='display:grid;grid-template-columns:auto 1fr;width:400px'><div id=o-empty-blk-alt-wh-maxw-grid><img src=/empty.webp alt="Hello world" width=600 height=300 style='display:block;max-width:100%;height:auto'></div><div>x</div></div></div><div class=c id=c-empty-alt><img id=o-empty-alt src=/empty.webp alt="Hello world"></div><div class=c id=c-block-404-emptyalt><div id=o-block-404-emptyalt><img src=nope.png alt=''></div></div><div class=c id=c-block-nosrc-noalt><div id=o-block-nosrc-noalt><img></div></div><div class=c id=c-block-404-emptyalt-text><div id=o-block-404-emptyalt-text>a<img src=nope.png alt=''>b</div></div></body></html>"##;

/// Chrome for Testing 148, `x, y, w, h` from the case's container.
const CHROME: &[(&str, [f32; 4])] = &[
    ("nosrc-alt", [0.0, 0.0, 92.88, 18.0]),
    ("nosrc-noalt", [0.0, 14.0, 0.0, 0.0]),
    ("emptysrc-alt", [0.0, 0.0, 92.88, 18.0]),
    ("404-alt", [0.0, 0.0, 92.88, 18.0]),
    ("404-noalt", [0.0, 0.0, 16.0, 16.0]),
    ("404-emptyalt", [0.0, 14.0, 0.0, 0.0]),
    ("404-alt-wh", [0.0, 0.0, 92.88, 18.0]),
    ("404-noalt-wh", [0.0, 0.0, 200.0, 100.0]),
    ("404-emptyalt-wh", [0.0, 0.0, 200.0, 100.0]),
    ("404-alt-w", [0.0, 0.0, 92.88, 18.0]),
    ("404-alt-h", [0.0, 0.0, 92.88, 18.0]),
    ("404-alt-small-wh", [0.0, 0.0, 92.88, 18.0]),
    ("nosrc-alt-wh", [0.0, 0.0, 92.88, 18.0]),
    ("404-alt-wh-pct", [0.0, 0.0, 92.88, 18.0]),
    ("404-alt-wh-maxw", [0.0, 0.0, 92.88, 18.0]),
    ("404-alt-css-wh", [0.0, 0.0, 92.88, 18.0]),
    ("404-alt-after-text", [47.53, 0.0, 92.88, 18.0]),
    ("404-alt-wh-after-text", [47.53, 0.0, 92.88, 18.0]),
    ("block-404-alt", [0.0, 0.0, 800.0, 18.0]),
    ("block-404-alt-wh", [0.0, 0.0, 800.0, 18.0]),
    ("block-404-noalt", [0.0, 0.0, 800.0, 20.0]),
    ("block-404-noalt-wh", [0.0, 0.0, 800.0, 104.0]),
    ("mc-404-alt", [0.0, 0.0, 37.33, 52.0]),
    ("mc-404-alt-wh", [0.0, 0.0, 37.33, 52.0]),
    ("mc-404-alt-wh-pct", [0.0, 0.0, 37.33, 52.0]),
    ("mc-404-alt-wh-maxw", [0.0, 0.0, 37.33, 52.0]),
    ("mc-404-noalt-wh-pct", [0.0, 0.0, 20.0, 24.0]),
    ("grid-404-alt", [0.0, 0.0, 92.88, 18.0]),
    ("grid-404-alt-wh", [0.0, 0.0, 92.88, 18.0]),
    ("grid-404-alt-wh-pct", [0.0, 0.0, 92.88, 18.0]),
    ("grid-404-alt-wh-pct-item", [0.0, 0.0, 92.88, 46.44]),
    ("grid-404-noalt-wh-pct", [0.0, 0.0, 20.0, 24.0]),
    ("flex-404-alt", [0.0, 0.0, 92.88, 18.0]),
    ("flex-404-alt-wh", [0.0, 0.0, 92.88, 18.0]),
    ("flex-404-alt-wh-pct", [0.0, 0.0, 92.88, 18.0]),
    ("flex-404-alt-wh-item", [0.0, 0.0, 600.0, 300.0]),
    ("flex-404-alt-item", [0.0, 0.0, 92.88, 18.0]),
    ("blk-404-alt", [0.0, 0.0, 800.0, 18.0]),
    ("blk-404-alt-wh", [0.0, 0.0, 200.0, 100.0]),
    ("blk-404-alt-w", [0.0, 0.0, 200.0, 18.0]),
    ("blk-404-alt-h", [0.0, 0.0, 800.0, 100.0]),
    ("blk-404-noalt", [0.0, 0.0, 800.0, 16.0]),
    ("blk-404-noalt-wh", [0.0, 0.0, 200.0, 100.0]),
    ("blk-404-emptyalt", [0.0, 0.0, 800.0, 0.0]),
    ("blk-nosrc-alt-wh", [0.0, 0.0, 200.0, 100.0]),
    ("blk-404-alt-wh-maxw", [0.0, 0.0, 300.0, 150.0]),
    ("blk-404-alt-wh-hauto", [0.0, 0.0, 600.0, 300.0]),
    ("blk-404-alt-wh-wauto-h", [0.0, 0.0, 300.0, 150.0]),
    ("ib-404-alt-wh", [0.0, 0.0, 200.0, 100.0]),
    ("ib-404-alt", [0.0, 0.0, 92.88, 18.0]),
    ("mc-blk-404-alt-wh-maxw", [0.0, 0.0, 600.0, 300.0]),
    ("mc-blk-404-alt", [0.0, 0.0, 37.33, 52.0]),
    ("mc-blk-404-noalt-wh-maxw", [0.0, 0.0, 600.0, 300.0]),
    ("grid-blk-404-alt-wh-maxw", [0.0, 0.0, 600.0, 300.0]),
    ("grid-blk-404-noalt-wh-maxw", [0.0, 0.0, 600.0, 300.0]),
    ("flex-blk-404-alt-wh-maxw", [0.0, 0.0, 600.0, 300.0]),
    ("flex-404-alt-wh-maxw-item", [0.0, 0.0, 292.0, 146.0]),
    ("grid-404-alt-wh-item", [0.0, 0.0, 200.0, 100.0]),
    ("grid-404-noalt-item", [0.0, 0.0, 16.0, 18.0]),
    ("404-noalt-w", [0.0, 0.0, 16.0, 16.0]),
    ("404-noalt-h", [0.0, 0.0, 16.0, 16.0]),
    ("404-noalt-css-wh", [0.0, 0.0, 150.0, 50.0]),
    ("404-noalt-css-w", [0.0, 0.0, 16.0, 16.0]),
    ("404-emptyalt-w", [0.0, 14.0, 0.0, 0.0]),
    ("404-noalt-small-wh", [0.0, 4.0, 10.0, 10.0]),
    ("nosrc-noalt-wh", [0.0, 0.0, 200.0, 100.0]),
    ("nosrc-emptyalt-wh", [0.0, 0.0, 200.0, 100.0]),
    ("blk-404-noalt-w", [0.0, 0.0, 200.0, 16.0]),
    ("blk-nosrc-noalt", [0.0, 0.0, 0.0, 0.0]),
    ("mc-404-noalt-wh-maxw", [0.0, 0.0, 600.0, 300.0]),
    ("grid-404-noalt-wh-pct-item", [0.0, 0.0, 40.0, 20.0]),
    ("block-404-alt-2", [0.0, 0.0, 400.0, 18.0]),
    ("mc-404-alt-long", [0.0, 0.0, 16.0, 34.0]),
    ("blk-404-alt-pad", [0.0, 0.0, 800.0, 32.0]),
    ("abs-404-alt", [0.0, 0.0, 92.88, 18.0]),
    ("float-404-alt", [0.0, 0.0, 92.88, 18.0]),
    ("float-404-alt-wh", [0.0, 0.0, 200.0, 100.0]),
    ("404-alt-lh", [0.0, 0.0, 800.0, 40.0]),
    ("404-alt-font", [0.0, 0.0, 169.75, 37.0]),
    ("empty-blk-alt-wh-maxw-grid", [0.0, 0.0, 600.0, 300.0]),
    ("empty-alt", [0.0, 0.0, 92.88, 18.0]),
    ("block-404-emptyalt", [0.0, 0.0, 800.0, 18.0]),
    ("block-nosrc-noalt", [0.0, 0.0, 800.0, 18.0]),
    ("block-404-emptyalt-text", [0.0, 0.0, 800.0, 18.0]),
];

/// Cases that do not match Chrome yet. A listed case that starts to match
/// fails the test, so the list cannot go stale. Each is a general layout gap
/// the broken-image box runs into, not a broken-image rule: the same markup
/// with a plain element in its place differs from Chrome the same way.
const GAPS: &[&str] = &[
    // An empty inline-block (or one holding only a block) generates no line
    // box: `<div><span style="display:inline-block"></span></div>` is 0 tall
    // (Chrome 18), and the box is not on the baseline.
    "nosrc-noalt",
    "404-emptyalt",
    "404-emptyalt-w",
    "block-404-emptyalt",
    "block-nosrc-noalt",
    "mc-404-noalt-wh-pct",
    "grid-404-noalt-wh-pct",
    // A line that does not fit beside a float moves down one line height,
    // not to the float's bottom: a 16px float then "Hello world" at 37px is
    // 54 tall (Chrome 52).
    "mc-404-alt",
    "mc-404-alt-wh",
    "mc-404-alt-wh-pct",
    "mc-404-alt-wh-maxw",
    "mc-blk-404-alt",
    "mc-404-alt-long",
    // An auto grid column holding an inline-block is sized to its
    // min-content, not its max-content.
    "grid-404-alt",
    "grid-404-alt-wh",
    "grid-404-alt-wh-pct",
    // A grid item's percentage width is resolved against the container in
    // its contribution (fix/grid-percent-width-contribution).
    "grid-404-alt-wh-pct-item",
    "grid-404-noalt-wh-pct-item",
    // `aspect-ratio` on a block inside a grid item is not applied: the
    // width is right (600), the height is its content's.
    "grid-blk-404-alt-wh-maxw",
    "empty-blk-alt-wh-maxw-grid",
    // A flex item's automatic minimum size has no transferred size
    // suggestion through `aspect-ratio`: a 600x300 ratio-2 item shrinks to
    // 292 (Chrome keeps 600).
    "flex-404-alt-wh-item",
    // With no alt text and both sizes the engine keeps the replaced box (a
    // flex item's ratio and percentage heights are right there, and not yet
    // on a block), so `max-width: 100%` compresses it to 0 at min-content
    // as it does a loaded image. Chrome's stand-in is not compressible.
    "mc-404-noalt-wh-maxw",
    "mc-blk-404-noalt-wh-maxw",
    "grid-blk-404-noalt-wh-maxw",
];

const READ: &str = "Array.prototype.map.call(document.querySelectorAll('.c'), function (c) {\
  var n = c.id.slice(2); var r = document.getElementById('o-' + n).getBoundingClientRect(); var k = c.getBoundingClientRect();\
  return n + '=' + [r.x - k.x, r.y - k.y, r.width, r.height].map(function (v) { return Math.round(v * 100) / 100; }).join(',');\
}).join(' ')";

fn measured() -> std::collections::HashMap<String, [f32; 4]> {
    let server = serve_byte_routes(vec![
        ("/", "text/html", PAGE.as_bytes().to_vec()),
        ("/empty.webp", "image/webp", Vec::new()),
    ]);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 })
        .expect("view");
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, url)).expect("load_url");
    let out = engine.execute_script(view, READ).expect("read");
    let out = out.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&out).to_string();
    out.split(' ')
        .filter_map(|cell| {
            let (name, v) = cell.split_once('=')?;
            let v: Vec<f32> = v.split(',').filter_map(|x| x.parse().ok()).collect();
            Some((name.to_string(), [v[0], v[1], v[2], v[3]]))
        })
        .collect()
}

#[test]
fn broken_images_are_laid_out_as_chrome_lays_them_out() {
    let got = measured();
    let mut wrong = Vec::new();
    let mut fixed = Vec::new();
    for (name, want) in CHROME {
        let have = got.get(*name).copied();
        // Sub-pixel text advances may differ in the last digit.
        let ok = have.is_some_and(|h| h.iter().zip(want).all(|(a, b)| (a - b).abs() <= 0.5));
        match (ok, GAPS.contains(name)) {
            (false, false) => wrong.push(format!("{name}: chrome {want:?} engine {have:?}")),
            (true, true) => fixed.push(*name),
            _ => {}
        }
    }
    assert!(wrong.is_empty(), "{} of {} broken-image cases differ from Chrome:\n{}", wrong.len(), CHROME.len(), wrong.join("\n"));
    assert!(fixed.is_empty(), "now match Chrome, take them off GAPS: {fixed:?}");
}
