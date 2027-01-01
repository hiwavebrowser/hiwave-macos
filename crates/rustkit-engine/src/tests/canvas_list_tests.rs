//! What a frame of an animated canvas puts into the page's display list, and what it reads to do so. Counts, not times.

use super::*;
use crate::work_counters::{force_on_for_this_thread, work_counters};

const SHAPES: &str = "for (var i = 0; i < 60; i++) { x.fillStyle = 'rgba(' + i + ',' + f % 255 + ',150,0.5)'; x.beginPath(); x.arc(r() * 900, r() * 600, 4, 0, 6.28); x.fill(); }";
const LABELS: &str = "x.fillStyle = '#fff'; for (var i = 0; i < 20; i++) x.fillText('label ' + i, r() * 800, r() * 600);";
const START: [(&str, &str); 6] = [
    ("clearRect of all", "x.clearRect(0, 0, 900, 600);"),
    ("an opaque fill of all", "x.fillStyle = '#123'; x.fillRect(0, 0, 900, 600);"),
    ("a fading fill of all", "x.fillStyle = 'rgba(0,0,20,0.2)'; x.fillRect(0, 0, 900, 600);"),
    ("an opaque gradient of all", "var g = x.createRadialGradient(450, 300, 0, 450, 300, 600); g.addColorStop(0, '#123'); g.addColorStop(1, '#000'); x.fillStyle = g; x.fillRect(0, 0, 900, 600);"),
    ("clearRect of a part", "x.clearRect(10, 10, 880, 580);"),
    ("nothing", ""),
];

#[test]
fn canvas_frames_are_counted() {
    force_on_for_this_thread(true);
    let mut out = String::new();
    for rows in [0, 300] {
        for labels in [false, true] {
            for (name, start) in START {
                let list: String = (0..rows).map(|i| format!("<div><span>row {i}</span></div>")).collect();
                let html = format!(
                    "<!doctype html><style>@keyframes fade{{to{{opacity:.5}}}}#m{{width:9px;height:9px;background:red;animation:fade 1s infinite alternate}}</style>
                     <canvas id=c width=900 height=600></canvas><div id=m></div>{list}<script>var x = document.getElementById('c').getContext('2d'), f = 0, s = 1;
                     function r() {{ s = (s * 16807) % 2147483647; return s / 2147483647; }} function frame() {{ f++; {start} {SHAPES} {} }}</script>",
                    if labels { LABELS } else { "" }
                );
                let mut engine = Engine::new(EngineConfig::default()).expect("engine");
                let view = engine.create_headless_view(Bounds::new(0, 0, 1000, 700)).expect("view");
                engine.load_html(view, &html).expect("load");
                for upto in [2, 40, 400] {
                    let mut before = work_counters().expect("on");
                    while engine.execute_script(view, "f").expect("f") != format!("Number({upto}.0)") {
                        before = work_counters().expect("on");
                        engine.execute_script(view, "frame()").expect("frame");
                    }
                    let did = work_counters().expect("on").since(&before);
                    let source = engine.views.get(&view).and_then(|v| v.canvases.clone()).expect("canvas");
                    let recorded = source.snapshot(source.nodes()[0]).map_or(0, |s| s.commands.len());
                    out.push_str(&format!(
                        "CANVAS rows={rows} labels={labels} {name}, frame {upto}: lists {} items {} recorded {recorded} bytes {}\n",
                        did.display_lists, did.display_items, source.retained_bytes()
                    ));
                }
            }
        }
    }
    force_on_for_this_thread(false);
    panic!("{out}");
}
