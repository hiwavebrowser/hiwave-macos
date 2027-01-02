//! An SVG that is an image is a document of its own: its `<style>` sheets apply in it (SVG 2 §6.4, §2.2). Drawing programs
//! write their fills that way. Chrome for Testing 148.0.7778.216 paints every rectangle below red.

use super::*;
use rustkit_layout::DisplayCommand;

#[test]
fn the_sheets_of_an_svg_image_apply_to_it() {
    let engine = Engine::new(EngineConfig::default()).expect("engine");
    let mut wrong = Vec::new();
    for body in [
        "<style type='text/css'>.st0{fill:red;}</style><rect class='st0' width='10' height='10'/>",
        "<defs><style>.a{fill:red}</style></defs><rect class='a' width='10' height='10'/>",
        "<rect class='a' width='10' height='10'/><style>.a{fill:red}</style>",
        "<style><![CDATA[ .a{fill:red} ]]></style><rect class='a' width='10' height='10'/>",
        "<style>rect{fill:red}</style><rect width='10' height='10'/>",
        "<style>.a,.b{fill:red}</style><g class='b'><rect width='10' height='10'/></g>",
        "<style>#q{fill:red}rect{fill:blue}</style><rect id='q' width='10' height='10'/>",
        "<style>g .a{fill:red}</style><g><rect class='b a' width='10' height='10'/></g>",
        "<style>.a{fill:blue}</style><rect class='a' style='fill:red' width='10' height='10'/>",
        "<style>.a{fill:red}</style><rect class='a' fill='blue' width='10' height='10'/>",
        "<style>@media (min-width:1px){.a{fill:red}}@media print{.a{fill:blue}}</style><rect class='a' width='10' height='10'/>",
    ] {
        let url = format!("data:image/svg+xml,<?xml version='1.0'?><svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 10'>{}</svg>", body.replace('#', "%23"));
        engine.cache_data_svg(&url);
        let commands = engine.lctx.svg_cache.borrow().get(&url).expect("an svg").render(0.0, 0.0, 10.0, 10.0);
        let red = commands.iter().any(|c| matches!(c, DisplayCommand::FillRect { color, .. } if (color.r, color.g, color.b) == (255, 0, 0)));
        if !red {
            wrong.push(format!("{body}: {commands:?}"));
        }
    }
    assert!(wrong.is_empty(), "{} are not red:\n{}", wrong.len(), wrong.join("\n"));
}
