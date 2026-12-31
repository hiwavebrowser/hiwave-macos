use super::*;
use crate::script_net_tests::serve_byte_routes;

/// A variable font as font services serve it: one file, a rule per weight. `w` in `VarProbe.ttf`
/// follows the weight axis.
const PAGE: &str = "<!doctype html><style>@font-face { font-family: V; src: url(/var.ttf); font-weight: 400; }\
    @font-face { font-family: V; src: url(/var.ttf); font-weight: 700; } span { font: 20px/20px V, monospace; }</style>\
    <span id=a>wwwww</span> <span id=b style='font-weight: 700'>wwwww</span>";

/// Chrome 148.0.7778.216 lays the two runs out 100px and 130px wide and asks for the file once.
#[test]
fn each_weight_of_one_variable_font_file_is_drawn_at_its_weight() {
    let font = include_bytes!("../../../rustkit-text/tests/fixtures/VarProbe.ttf").to_vec();
    let server = serve_byte_routes(vec![("/", "text/html", PAGE.as_bytes().to_vec()), ("/var.ttf", "font/ttf", font)]);
    // As the app runs: no load waits for a font.
    let config = EngineConfig { post_load_requests_live: true, ..EngineConfig::default() };
    let mut engine = Engine::new(config).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 600, height: 200 }).expect("view");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    rt.block_on(engine.load_url(view, url)).expect("load");
    for _ in 0..40 {
        rt.block_on(engine.pump_live(view, 16));
        std::thread::sleep(std::time::Duration::from_millis(3));
    }
    let widths = "['a', 'b'].map(function (id) { return Math.round(document.getElementById(id).getBoundingClientRect().width); }).join()";
    let widths = engine.execute_script(view, widths).expect("read");
    let asked = server.requests.lock().unwrap().iter().filter(|r| r.path == "/var.ttf").count();
    assert!(widths.contains("100,130") && asked == 1, "{widths}, asked {asked} times");
}
