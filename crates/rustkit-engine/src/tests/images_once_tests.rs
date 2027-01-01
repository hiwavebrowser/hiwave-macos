//! Which images of a display list the presenter looks at in a frame: in the first one all, after that
//! those that change in place and those that are not uploaded yet.

use super::*;
use crate::{Engine, EngineConfig};
use rustkit_layout::{Color, DisplayCommand, Rect};

const RED: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAQAAAAECAIAAAAmkwkpAAAAEElEQVR4nGM4wcAARwzEcQBRwwyB7RhOggAAAABJRU5ErkJggg==";
const BLUE: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAQAAAAECAIAAAAmkwkpAAAAEElEQVR4nGNgYDiBhIjiAAA4wwyBGwNoGQAAAABJRU5ErkJggg==";

fn list(urls: &[&str]) -> Arc<DisplayList> {
    let rect = Rect::new(0.0, 0.0, 10.0, 10.0);
    let image = |url: &&str| DisplayCommand::Image {
        url: url.to_string(),
        src_rect: None,
        dest_rect: rect,
        object_fit: Default::default(),
        object_position: (0.0, 0.0),
        object_position_offset: (0.0, 0.0),
        content_box: rect,
        opacity: 1.0,
        current_color: Color::new(0, 0, 0, 1.0),
    };
    let mut list = DisplayList::new();
    list.commands = urls.iter().map(image).collect::<Vec<_>>().into();
    Arc::new(list)
}

struct Window(Engine);

impl Window {
    fn new() -> Window {
        Window(Engine::new(EngineConfig::default()).expect("engine"))
    }

    /// Draw a frame of `list`: how many images were looked at, how many uploaded, and how many are missing.
    fn frame(&mut self, images: &Arc<ImageManager>, list: &Arc<DisplayList>) -> (usize, usize, usize) {
        let presenter = self.0.presenter.as_mut().expect("window presenter");
        let before = (presenter.images_looked_at, presenter.images_uploaded);
        presenter.drop_other_images(images);
        let missing = presenter.upload_display_list_images(images, list).len();
        (presenter.images_looked_at - before.0, presenter.images_uploaded - before.1, missing)
    }

    fn renderer(&mut self) -> &mut Renderer {
        self.0.presenter.as_mut().expect("window presenter").renderer.as_mut().expect("renderer")
    }
}

#[test]
fn further_frames_look_only_at_what_changes() {
    let (mut window, images) = (Window::new(), Arc::new(ImageManager::new()));
    let page = list(&[RED, BLUE, RED, "rustkit-video:images-once"]);
    assert_eq!(window.frame(&images, &page), (3, 2, 0));
    assert_eq!(window.frame(&images, &page), (1, 0, 0), "the video");
    let other = list(&[BLUE, RED]);
    assert_eq!(window.frame(&images, &other), (2, 0, 0), "another list");
    assert_eq!(window.frame(&images, &other), (0, 0, 0));
    assert_eq!(window.frame(&images, &page), (3, 0, 0), "and back, as of another view");
}

/// What could not be uploaded in the first frame gets its turn in a later one.
#[test]
fn an_image_that_was_not_there_is_uploaded_when_it_comes() {
    let (mut window, images) = (Window::new(), Arc::new(ImageManager::new()));
    let (canvas, broken) = ("rustkit-canvas:images-once@1", "data:image/png;base64,AAAA");
    let page = list(&[RED, canvas, "https://images.invalid/a.png", broken]);
    assert_eq!(window.frame(&images, &page), (4, 1, 1));
    assert_eq!(window.frame(&images, &page), (3, 0, 1), "all but the red one again");
    crate::canvas_paint::post_bitmap(canvas, 4, 4);
    assert_eq!(window.frame(&images, &page), (3, 1, 1));
    assert!(window.renderer().has_image(canvas));
    assert_eq!(window.frame(&images, &page), (2, 0, 1));
}

/// A texture that went to make room for others is uploaded again, with no new display list.
#[test]
fn an_evicted_image_comes_back() {
    let (mut window, images) = (Window::new(), Arc::new(ImageManager::new()));
    let page = list(&[RED, BLUE]);
    assert_eq!(window.frame(&images, &page), (2, 2, 0));
    let big = vec![0; 4096 * 4096 * 4];
    for n in 0..5 {
        window.renderer().upload_image(&format!("big {n}"), 4096, 4096, &big).expect("upload");
    }
    assert!(!window.renderer().has_image(RED));
    assert_eq!(window.frame(&images, &page), (2, 2, 0));
}

/// Textures are dropped with the page they are of, and when a window shows an empty page.
#[test]
fn a_navigation_looks_at_all_again() {
    let (mut window, images) = (Window::new(), Arc::new(ImageManager::new()));
    let page = list(&[RED, BLUE]);
    assert_eq!(window.frame(&images, &page), (2, 2, 0));
    images.begin_page();
    assert_eq!(window.frame(&images, &page), (2, 2, 0));
    window.0.presenter.as_mut().unwrap().drop_all_images();
    assert_eq!(window.frame(&images, &page), (2, 2, 0));
    assert_eq!(window.frame(&Arc::new(ImageManager::new()), &page), (2, 2, 0), "another view's images");
}
