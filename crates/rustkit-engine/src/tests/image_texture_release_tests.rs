//! The renderer's image textures go with the page that showed them.
use super::*;

const RED: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAQAAAAECAIAAAAmkwkpAAAAEElEQVR4nGM4wcAARwzEcQBRwwyB7RhOggAAAABJRU5ErkJggg==";
const BLUE: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAQAAAAECAIAAAAmkwkpAAAAEElEQVR4nGNgYDiBhIjiAAA4wwyBGwNoGQAAAABJRU5ErkJggg==";

fn engine_and_view() -> (Engine, EngineViewId) {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
    (engine, view)
}

fn show(engine: &mut Engine, view: EngineViewId, body: &str) {
    engine.load_html(view, &format!("<html><body>{body}</body></html>")).expect("load");
    engine.render(view).expect("render");
}

/// Whether the red and the blue image are uploaded.
fn uploaded(engine: &mut Engine) -> (bool, bool) {
    let renderer = engine.presenter.as_mut().expect("presenter").renderer_mut().expect("renderer");
    (renderer.has_image(RED), renderer.has_image(BLUE))
}

#[test]
fn a_navigation_releases_the_last_pages_image_textures() {
    let (mut engine, view) = engine_and_view();
    show(&mut engine, view, &format!("<img src='{RED}'><img src='{BLUE}'>"));
    assert_eq!(uploaded(&mut engine), (true, true), "the page's images are uploaded");
    show(&mut engine, view, &format!("<img src='{BLUE}'>"));
    assert_eq!(uploaded(&mut engine), (false, true), "only what the new page shows is left");
    show(&mut engine, view, "<p>no image</p>");
    assert_eq!(uploaded(&mut engine), (false, false));
}

#[test]
fn an_image_hidden_and_shown_again_is_not_uploaded_twice() {
    let (mut engine, view) = engine_and_view();
    show(&mut engine, view, &format!("<img id=i src='{RED}'>"));
    for display in ["none", ""] {
        engine.execute_script(view, &format!("document.getElementById('i').style.display = '{display}'")).expect("script");
        engine.relayout(view).expect("relayout");
        engine.render(view).expect("render");
    }
    assert_eq!(engine.presenter.as_ref().expect("presenter").images_uploaded, 1);
}

/// One view's navigation leaves another view's images alone.
#[test]
fn another_views_image_textures_stay() {
    let (mut engine, view) = engine_and_view();
    let other = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
    show(&mut engine, view, &format!("<img src='{RED}'>"));
    show(&mut engine, other, &format!("<img src='{BLUE}'>"));
    show(&mut engine, view, "<p>no image</p>");
    assert_eq!(uploaded(&mut engine), (false, true));
}
