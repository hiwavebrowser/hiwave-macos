//! A navigation owns its image response, even after a redirect or a cache hit.
use super::*;

fn go(page: &mut Page, path: &str) -> Url {
    let url = Url::parse(&format!("http://127.0.0.1:{}{path}", page.server.port)).unwrap();
    runtime()
        .block_on(page.engine.load_url(page.view, url.clone()))
        .unwrap();
    page.settle();
    url
}

const READING: &str = "var img=document.querySelector('img');[img.complete,img.naturalWidth,img.naturalHeight,img.src===location.href,img.currentSrc===location.href].join(',')";

#[test]
fn image_document_uses_the_navigation_response_once() {
    for mode in BOTH {
        let mut page = load(
            "",
            vec![(
                "/one.png",
                "image/png\r\nCache-Control: no-store",
                A.to_vec(),
            )],
            mode,
            5_000,
        );
        let url = go(&mut page, "/one.png");
        assert_eq!(page.server.served("/one.png").len(), 1, "{mode:?}");
        assert_eq!(page.run(READING), "true,40,30,true,true");
        let painted = page.painted();
        assert_eq!(painted.len(), 1);
        assert!(!page.engine.lctx.image_manager.is_cached(&url));
        let key = Url::parse(&painted[0]).unwrap();
        page.engine.lctx.image_manager.clear_cache();
        assert_eq!(page.engine.loaded_image_size(&key), Some((40, 30)));
        assert_eq!(page.run("var c=document.createElement('canvas').getContext('2d');c.drawImage(img,0,0);Array.from(c.getImageData(0,0,1,1).data).join(',')"), "102,102,102,255");
        go(&mut page, "/");
        assert!(
            !page.engine.lctx.image_manager.is_cached(&key),
            "old document pixels retained"
        );
    }
}

#[test]
fn image_document_replaces_neither_a_cached_subresource_nor_its_own_pixels() {
    let mut page = load("", vec![a("/one.png")], Mode::Capture, 5_000);
    let url = Url::parse(&format!("http://127.0.0.1:{}/one.png", page.server.port)).unwrap();
    let old = page
        .engine
        .lctx
        .image_manager
        .insert_fetched(&url, Some("image/png"), B)
        .unwrap();
    go(&mut page, "/redir_one.png");
    assert_eq!(page.run(READING), "true,40,30,true,true");
    assert_eq!(page.server.served("/one.png").len(), 1);
    assert!(std::sync::Arc::ptr_eq(
        &old,
        &page.engine.lctx.image_manager.get_cached(&url).unwrap()
    ));
}

#[test]
fn image_document_invalid_body_cannot_fall_back_to_stale_pixels() {
    let mut page = load(
        "",
        vec![("/bad.png", "image/png", b"broken".to_vec())],
        Mode::App,
        5_000,
    );
    let url = Url::parse(&format!("http://127.0.0.1:{}/bad.png", page.server.port)).unwrap();
    page.engine
        .lctx
        .image_manager
        .insert_fetched(&url, Some("image/png"), A)
        .unwrap();
    go(&mut page, "/bad.png");
    assert_eq!(
        page.run("var i=document.querySelector('img');[i.complete,i.naturalWidth].join(',')"),
        "true,0"
    );
    assert!(!page.painted().contains(&url.to_string()));
    assert_eq!(page.server.served("/bad.png").len(), 1);
}

#[test]
fn image_document_svg_is_also_consumed_once() {
    let mut page = load(
        "",
        vec![("/logo", "image/svg+xml", SVG.as_bytes().to_vec())],
        Mode::Capture,
        5_000,
    );
    let url = go(&mut page, "/logo");
    assert_eq!(page.server.served("/logo").len(), 1);
    assert_eq!(page.run(READING), "true,24,12,true,true");
    assert!(!page
        .engine
        .lctx
        .svg_cache
        .borrow()
        .contains_key(url.as_str()));
    go(&mut page, "/");
    assert!(page
        .engine
        .lctx
        .svg_cache
        .borrow()
        .keys()
        .all(|k| !rustkit_image::is_document_key(k)));
    assert!(page
        .engine
        .lctx
        .canvas_svgs
        .lock()
        .unwrap()
        .keys()
        .all(|k| !rustkit_image::is_document_key(k)));
}

#[test]
fn image_document_frame_is_ready_at_parent_load_and_released_on_close() {
    let mut page = load_with(
        r#"<iframe id=f src="/one.png" onload="L.push(st(this.contentDocument.querySelector('img')))"></iframe>"#,
        vec![a("/one.png")],
        EngineConfig {
            nested_contexts: true,
            ..Default::default()
        },
    );
    let log = page.log();
    assert!(log.contains("{true,40,30,/one.png}"), "{log}");
    assert_eq!(page.server.served("/one.png").len(), 1);
    let child = page.engine.views[&page.view]
        .frames
        .values()
        .next()
        .unwrap()
        .view;
    let key = page.engine.views[&child]
        .lay
        .image_document
        .borrow()
        .as_ref()
        .unwrap()
        .key()
        .clone();
    assert!(page.engine.lctx.image_manager.is_cached(&key));
    page.engine.destroy_view(page.view).unwrap();
    assert!(!page.engine.lctx.image_manager.is_cached(&key));
}

#[test]
fn image_document_nested_views_leave_with_their_owner() {
    for action in ["remove", "navigate", "close"] {
        let mut page = load_with(
            r#"<iframe id=f src="/child"></iframe>"#,
            vec![
                (
                    "/child",
                    "text/html",
                    br#"<iframe src="/one.png"></iframe>"#.to_vec(),
                ),
                a("/one.png"),
            ],
            EngineConfig {
                nested_contexts: true,
                ..Default::default()
            },
        );
        page.settle();
        assert_eq!(page.engine.views.len(), 3, "{action}");
        match action {
            "remove" => {
                page.run("$('f').remove()");
                page.settle();
            }
            "navigate" => {
                go(&mut page, "/one.png");
            }
            _ => page.engine.destroy_view(page.view).unwrap(),
        }
        assert_eq!(
            page.engine.views.len(),
            usize::from(action != "close"),
            "{action}"
        );
    }
}

#[test]
fn image_document_source_writes_return_to_normal_image_loading() {
    let mut page = load("", vec![a("/one.png"), b("/two.png")], Mode::App, 5_000);
    go(&mut page, "/one.png");
    let key = Url::parse(&page.painted()[0]).unwrap();
    assert_eq!(page.run(READING), "true,40,30,true,true");
    page.run("img.src='/two.png'");
    page.settle();
    assert_eq!(page.run(READING), "true,60,20,false,false");
    assert_eq!(page.server.served("/two.png").len(), 1);
    assert!(!page.engine.lctx.image_manager.is_cached(&key));
    assert!(page
        .engine
        .lctx
        .image_manager
        .response_urls(&key)
        .is_empty());
    assert!(page.painted().iter().any(|url| url.ends_with("/two.png")));
}

#[test]
fn image_document_same_url_reassignment_repaints_from_the_subresource_cache() {
    let mut page = load("", vec![a("/one.png")], Mode::App, 5_000);
    let url = Url::parse(&format!("http://127.0.0.1:{}/one.png", page.server.port)).unwrap();
    page.engine
        .lctx
        .image_manager
        .insert_fetched(&url, Some("image/png"), B)
        .unwrap();
    go(&mut page, "/one.png");
    assert_eq!(page.run(READING), "true,40,30,true,true");
    page.run("img.src=img.src");
    page.settle();
    assert_eq!(page.run(READING), "true,60,20,true,true");
    assert_eq!(page.painted(), vec![url.to_string()]);
}

#[test]
fn image_document_pattern_keeps_its_pixels_after_a_source_write() {
    let mut page = load("", vec![a("/one.png"), b("/two.png")], Mode::App, 5_000);
    go(&mut page, "/one.png");
    assert_eq!(page.run(READING), "true,40,30,true,true");
    page.run("var c=document.createElement('canvas').getContext('2d'); var p=c.createPattern(img,'repeat'); img.src='/two.png'");
    page.settle();
    assert_eq!(page.run(READING), "true,60,20,false,false");
    assert_eq!(
        page.run(
            "c.fillStyle=p;c.fillRect(0,0,1,1);Array.from(c.getImageData(0,0,1,1).data).join(',')"
        ),
        "102,102,102,255"
    );
}

#[test]
fn image_document_svg_uses_the_type_selected_by_navigation() {
    let mut page = load(
        "",
        vec![(
            "/multi",
            "text/plain\r\nContent-Type: image/svg+xml",
            SVG.as_bytes().to_vec(),
        )],
        Mode::Capture,
        5_000,
    );
    go(&mut page, "/multi");
    assert_eq!(page.run(READING), "true,24,12,true,true");
    assert_eq!(page.server.served("/multi").len(), 1);
}
