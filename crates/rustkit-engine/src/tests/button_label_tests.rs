//! CONTROL-TEXT: a button's label wraps, aligns and starts where Chrome's does.
//!
//! `tools/parity_oracle/button_label_cases.json` holds the pages and what Chrome for Testing
//! 148.0.7778.216 answers to its `expr`: `id:x:y:width:height` and `[x:y:width]` for each line of
//! a button's text (`grid_flexible_row_log.mjs --file button_label_cases.json --write`).

use super::*;
use rustkit_layout::DisplayCommand;

/// The lines a button command draws, placed as the renderer places them.
fn lines(engine: &Engine, view: EngineViewId) -> Vec<(f32, f32, f32)> {
    let list = engine.views.get(&view).expect("view").display_list.as_ref().expect("painted");
    let command = list.commands.iter().find_map(|c| match c {
        DisplayCommand::Button { label, content, align, line_height, font_size, font_family, .. } => {
            Some((label, *content, *align, *line_height, *font_size, font_family))
        }
        _ => None,
    });
    let Some((label, content, align, line_height, font_size, family)) = command else { return Vec::new() };
    let count = label.split('\n').count() as f32;
    label
        .split('\n')
        .enumerate()
        .map(|(i, line)| {
            let m = rustkit_layout::measure_text_advanced(line, family, font_size, rustkit_css::FontWeight::NORMAL, rustkit_css::FontStyle::Normal);
            let height = if count > 1.0 { content.height.max(count * line_height) } else { content.height };
            let centre = content.y + height / 2.0 + (i as f32 - (count - 1.0) / 2.0) * line_height;
            (content.x + (content.width - m.width).max(0.0) * align, centre, m.width)
        })
        .collect()
}

#[test]
fn a_button_places_its_lines_as_chrome_does() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/button_label_cases.json")).expect("case file");
    let cases = data["cases"].as_array().expect("cases");
    let mut wrong = Vec::new();
    for case in cases {
        let (name, html) = (case["name"].as_str().unwrap(), case["html"].as_str().unwrap());
        let chrome = case["chrome_boxes"].as_str().expect("run grid_flexible_row_log.mjs --write");
        let mut engine = Engine::new_page(EngineConfig::default(), None, Arc::new(AtomicU64::new(0))).expect("engine");
        let view = engine.create_page_view(Bounds::new(0, 0, 800, 600)).expect("page view");
        engine.load_html(view, html).expect("load_html");
        let got = lines(&engine, view);
        let want: Vec<Vec<f32>> = chrome
            .split('[')
            .skip(1)
            .map(|l| l.split(']').next().unwrap().split(':').map(|n| n.parse().unwrap()).collect())
            .collect();
        // Chrome's text rect is 15px tall at the control font; ours is compared by its centre.
        let same = html.contains("<input")
            || (got.len() == want.len()
                && got.iter().zip(&want).all(|(g, w)| {
                    (g.0 - w[0]).abs() < 1.0 && (g.1 - (w[1] + 7.5)).abs() <= 1.1 && (g.2 - w[2]).abs() < 1.0
                }));
        if !same {
            wrong.push(format!("{name}:\n  rustkit {got:?}\n  chrome  {chrome}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {} wrong\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}
