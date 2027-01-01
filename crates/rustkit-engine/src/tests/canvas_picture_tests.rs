//! Random drawing on a canvas: what is shown after each turn, to compare two builds of the engine.

use super::*;
use rustkit_layout::DisplayCommand;
use std::hash::{Hash, Hasher};

struct Random(u64);

impl Random {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % n
    }
    fn of(&mut self, list: &[&str]) -> String {
        list[self.below(list.len() as u64) as usize].to_string()
    }
}

fn call(r: &mut Random) -> String {
    let (x, y, w, h) = (r.below(300) as i64 - 20, r.below(150) as i64 - 10, 1 + r.below(200), 1 + r.below(100));
    let style = r.of(&["'#123'", "'rgba(0,0,20,0.2)'", "'#fff'", "'rgba(200,0,0,0.5)'", "G", "'transparent'"]);
    match r.below(22) {
        0..=4 => format!("x.fillStyle='{}';x.font='{}px sans-serif';x.fillText('t{}',{x},{y});", r.of(&["#080", "rgba(0,0,255,0.5)"]), 8 + r.below(20), r.below(90)),
        5 => format!("x.strokeText('s{}',{x},{y});", r.below(90)),
        6 => "x.fillStyle='rgba(0,0,20,0.2)';x.fillRect(0,0,300,150);".into(),
        7 => "x.fillStyle='#124';x.fillRect(0,0,300,150);".into(),
        8 | 9 => format!("x.fillStyle={style};x.fillRect({x},{y},{w},{h});"),
        10 => format!("x.strokeStyle={style};x.lineWidth={};x.strokeRect({x},{y},{w},{h});", 1 + r.below(9)),
        11 => format!("x.fillStyle={style};x.beginPath();x.arc({x},{y},{},0,6.28);x.fill();", 1 + r.below(50)),
        12 => format!("x.setLineDash([4,2]);x.beginPath();x.moveTo({x},{y});x.lineTo({w},{h});x.stroke();x.setLineDash([]);"),
        13 | 14 => format!("x.clearRect({x},{y},{w},{h});"),
        15 => "x.clearRect(0,0,300,150);".into(),
        16 => format!("x.save();x.beginPath();x.rect({x},{y},{w},{h});x.clip();"),
        17 | 18 => "x.restore();".into(),
        19 => r.of(&["x.setTransform(1,0,0,1,0,0);", "x.setTransform(2,0,0,2,-30,-20);", "x.rotate(0.3);", "x.globalAlpha=x.globalAlpha===1?0.4:1;"]),
        20 => format!("x.drawImage(o,{x},{y});"),
        _ => format!("x.putImageData(o.getContext('2d').getImageData(0,0,9,9),{x},{y});"),
    }
}

/// What is shown: the bitmap's pixels, and the texts that reach each point of a grid, in order.
fn shown(engine: &Engine, view: EngineViewId) -> (u64, u64, usize) {
    let list = engine.views[&view].display_list.as_ref().expect("list").commands.to_vec();
    let (mut pixels, mut over) = (std::collections::hash_map::DefaultHasher::new(), std::collections::hash_map::DefaultHasher::new());
    let mut clips = Vec::new();
    let mut texts = Vec::new();
    for c in &list {
        match c {
            DisplayCommand::Image { url, .. } if canvas_paint::is_bitmap_key(url) => {
                let frame = canvas_paint::bitmap_frame(url).expect("frame");
                (frame.width, frame.height, &frame.rgba).hash(&mut pixels);
            }
            DisplayCommand::PushClip(r) => clips.push(*r),
            DisplayCommand::PopClip => drop(clips.pop()),
            DisplayCommand::Text { text, x, y, font_size, color, .. } => texts.push((clips.clone(), text.clone(), *x, *y, *font_size, format!("{color:?}"))),
            _ => {}
        }
    }
    let mut reached = 0;
    for j in 0..50 {
        for i in 0..100 {
            let (px, py) = (i as f32 * 3.0 + 1.37, j as f32 * 3.0 + 1.37);
            for (clips, text, x, y, size, color) in &texts {
                let near = px >= x - 2.0 && px <= x + size * 0.8 * text.len() as f32 && py >= y - size && py <= y + size * 0.4;
                if near && clips.iter().all(|r| px >= r.x && px < r.x + r.width && py >= r.y && py < r.y + r.height) {
                    (i, j, text, x.to_bits(), y.to_bits(), size.to_bits(), color).hash(&mut over);
                    reached += 1;
                }
            }
        }
    }
    (pixels.finish(), over.finish(), reached)
}

#[test]
fn pictures_are_told() {
    // The bitmap, not a texture: its pixels can be read here.
    rustkit_bindings::canvas::set_gpu_canvas(Some(false));
    let mut out = String::new();
    for seed in [11u64, 36, 90, 168, 176, 182, 187, 247, 299, 308, 398] {
        let mut r = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds::new(0, 0, 400, 300)).expect("view");
        engine
            .load_html(view, "<!doctype html><body style='margin:0'><canvas id=c width=300 height=150 style='display:block'></canvas><script>
                var x = document.getElementById('c').getContext('2d'), o = document.createElement('canvas'), G = x.createLinearGradient(0, 0, 300, 0);
                o.width = o.height = 30; o.getContext('2d').fillStyle = '#c40'; o.getContext('2d').fillRect(3, 3, 20, 20); G.addColorStop(0, '#060'); G.addColorStop(1, '#00f');
                x.fillRect(0, 0, 1, 1);</script>")
            .expect("load");
        for step in 0..8 {
            let script: String = (0..1 + r.below(5)).map(|_| call(&mut r)).collect();
            engine.execute_script(view, &script).expect("script");
            let (pixels, over, reached) = shown(&engine, view);
            let read = engine.execute_script(view, "(function () { var d = new Uint32Array(x.getImageData(0, 0, 300, 150).data.buffer), h = 7; \
                for (var i = 0; i < d.length; i++) h = (Math.imul(h, 31) + d[i]) | 0; return h; })()").expect("read");
            let after = shown(&engine, view).0;
            engine.relayout(view).expect("relayout");
            let laid = shown(&engine, view).0;
            out.push_str(&format!("PICTURE {seed} {step} {pixels:x} {after:x} {laid:x} {over:x} {reached} {read}\n"));
        }
    }
    panic!("{out}");
}
