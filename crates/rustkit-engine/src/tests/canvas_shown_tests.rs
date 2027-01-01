//! What a canvas shows is what its script reads back, after every kind of call.

use super::*;
use rustkit_layout::DisplayCommand;

/// The pixels of the page's canvas, as the display list names them.
fn shown(engine: &Engine, view: EngineViewId) -> Vec<u8> {
    let list = engine.views[&view].display_list.as_ref().expect("list").commands.to_vec();
    let key = list.iter().find_map(|c| match c {
        DisplayCommand::Image { url, .. } if canvas_paint::is_bitmap_key(url) => Some(url.clone()),
        _ => None,
    });
    canvas_paint::bitmap_frame(&key.expect("the canvas is painted")).expect("its bitmap").rgba.to_vec()
}

/// A clear is shown, also where only a picture, written pixels or nothing that was recorded lies under it.
#[test]
fn every_call_reaches_what_is_shown() {
    // The bitmap, not a texture: its pixels can be read here.
    rustkit_bindings::canvas::set_gpu_canvas(Some(false));
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds::new(0, 0, 200, 100)).expect("view");
    engine
        .load_html(view, "<!doctype html><body style='margin:0'><canvas id=c width=20 height=10 style='display:block'></canvas><script>
            var x = document.getElementById('c').getContext('2d'), o = document.createElement('canvas'), p = o.getContext('2d');
            o.width = 20; o.height = 10; p.fillStyle = '#c40'; p.fillRect(0, 0, 20, 10); x.fillRect(0, 0, 1, 1);</script>")
        .expect("load");
    let mut wrong = Vec::new();
    for call in [
        "x.clearRect(0, 0, 20, 10); x.drawImage(o, 0, 0)",
        "x.clearRect(5, 0, 5, 10)",
        "x.putImageData(p.getImageData(0, 0, 20, 10), 0, 0)",
        "x.clearRect(2, 2, 3, 3)",
        "x.fillStyle = '#00f'; x.fillRect(0, 0, 20, 10)",
        "x.clearRect(1, 1, 4, 4)",
        "x.clearRect(1, 1, 9, 9)",
        "x.rotate(0.3); x.clearRect(8, 0, 4, 4)",
        "x.setTransform(1, 0, 0, 1, 0, 0); x.beginPath(); x.rect(0, 0, 20, 5); x.clip(); x.clearRect(0, 0, 20, 10)",
    ] {
        engine.execute_script(view, call).expect("script");
        let read = engine.execute_script(view, "Array.from(x.getImageData(0, 0, 20, 10).data).join()").expect("read");
        let here = shown(&engine, view).iter().map(u8::to_string).collect::<Vec<_>>().join(",");
        if read != format!("String(\"{here}\")") {
            wrong.push(call);
        }
    }
    rustkit_bindings::canvas::set_gpu_canvas(None);
    assert!(wrong.is_empty(), "not what script reads after: {wrong:#?}");
}
