//! Files a page saves instead of showing: a person's click and script's on `<a download>`, and a
//! navigation answered with a file. Runs in the headless engine suite
//! (`cargo test -p rustkit-engine --lib --features headless download_tests`).
//!
//! Before this a `download` link did nothing from script and opened as a page from a person's click,
//! and a zip or an attachment was parsed as HTML over the page that linked it.

use super::error_page_script_tests::serve;
use super::*;
use rustkit_net::DownloadEvent;
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

const BIG: usize = 9 * 1024 * 1024;

fn site(path: &str, cookie: &str) -> (u16, &'static str, Vec<(&'static str, &'static str)>, String) {
    const LINK: &str = "style='display:block;width:200px;height:40px'";
    match path {
        "/page" => (200, "text/html", vec![("Set-Cookie", "who=me; Path=/")], format!(
            "<title>page</title><body style='margin:0'><a {LINK} href=/data.bin download=report.txt>a</a>\
             <a {LINK} href='data:text/csv,a%2Cb' download=d.csv>b</a><a {LINK} href=/pack.zip>c</a>\
             <a {LINK} href=/data.bin download=new.txt target=_blank><b>d</b></a>"
        )),
        "/data.bin" => (200, "text/plain", vec![], format!("cookie {cookie}")),
        "/pack.zip" => (200, "application/zip", vec![], "PK".into()),
        "/attached" => (200, "text/html", vec![("Content-Disposition", "attachment; filename=\"../saved.html\"")], "<p>saved".into()),
        "/big.zip" => (200, "application/zip", vec![], "z".repeat(BIG)),
        // Told only by its bytes: the type servers send for a file they do not know.
        "/unknown.bin" => (200, "text/plain", vec![], "PK\u{3}\u{4}".into()),
        "/missing.zip" => (404, "text/html", vec![("Content-Disposition", "attachment")], "<title>not here</title>".into()),
        _ => (404, "text/plain", vec![], "no".into()),
    }
}

struct Page {
    engine: Engine,
    id: EngineViewId,
    base: String,
    server: super::error_page_script_tests::Server,
    rt: tokio::runtime::Runtime,
}

impl Page {
    fn open() -> Page {
        let server = serve(site);
        let base = server.url("").to_string();
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let id = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let mut page = Page { engine, id, base, server, rt };
        page.go("/page");
        page
    }

    fn go(&mut self, path: &str) {
        let url = Url::parse(&format!("{}{path}", self.base.trim_end_matches('/'))).unwrap();
        self.rt.block_on(self.engine.load_url(self.id, url)).expect("load");
    }

    fn click(&mut self, y: f32) -> Option<String> {
        self.engine.mouse_down_at_point(self.id, 20.0, y);
        self.engine.click_at_point(self.id, 20.0, y).navigate
    }

    /// Save the one file the page asked for: its name, its text, and the names in the directory.
    fn saved(&mut self) -> (String, String) {
        let mut files = self.engine.take_downloads(self.id);
        assert_eq!(files.len(), 1, "{files:?}");
        let dir = tempfile_dir();
        let (tx, rx) = mpsc::channel();
        let tx = std::sync::Mutex::new(tx);
        files.remove(0).start(dir.clone(), Arc::new(move |e| tx.lock().unwrap().send(e).unwrap()));
        let path = loop {
            match rx.recv_timeout(Duration::from_secs(20)).expect("the download ends") {
                DownloadEvent::Completed { path, .. } => break path,
                DownloadEvent::Failed { error, .. } => panic!("{error}"),
                _ => {}
            }
        };
        assert_eq!(path.parent(), Some(Path::new(&dir)));
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        (path.file_name().unwrap().to_str().unwrap().to_string(), text)
    }

    fn title(&self) -> Option<String> {
        self.engine.views[&self.id].title.clone()
    }
}

fn tempfile_dir() -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    std::env::temp_dir().join(format!("rk-download-{}-{n}", std::process::id()))
}

#[test]
fn a_persons_click_on_a_download_link_saves_it_and_goes_nowhere() {
    let mut page = Page::open();
    assert_eq!(page.click(20.0), None);
    // With the page's cookies, as Chrome sends them.
    assert_eq!(page.saved(), ("report.txt".into(), "cookie who=me".into()));
    assert_eq!(page.click(60.0), None);
    assert_eq!(page.saved(), ("d.csv".into(), "a,b".into()));
    // The attribute comes before the target: no tab.
    assert_eq!(page.click(140.0), None);
    assert_eq!(page.saved().0, "new.txt");
    assert!(page.engine.take_open_requests(page.id).is_empty());
    assert_eq!(page.title().as_deref(), Some("page"));
}

#[test]
fn a_scripts_click_saves_a_file_whose_url_it_revokes_at_once() {
    let mut page = Page::open();
    page.engine
        .execute_script(page.id, "var u = URL.createObjectURL(new Blob(['x,y'], { type: 'text/csv' })); \
            var a = document.createElement('a'); a.href = u; a.download = 'export'; a.click(); URL.revokeObjectURL(u);")
        .unwrap();
    assert_eq!(page.saved(), ("export.csv".into(), "x,y".into()));
}

#[test]
fn a_navigation_answered_with_a_file_saves_it_and_the_page_stays() {
    let mut page = Page::open();
    let url = page.click(100.0).expect("a plain link is followed");
    assert!(url.ends_with("/pack.zip"));
    for (path, name, text) in [("/pack.zip", "pack.zip", "PK"), ("/attached", "saved.html", "<p>saved"), ("/unknown.bin", "unknown.bin", "PK\u{3}\u{4}")] {
        page.go(path);
        assert_eq!(page.title().as_deref(), Some("page"), "{path}: the page stays");
        assert!(page.engine.get_url(page.id).unwrap().path().ends_with("/page"), "{path}");
        let (got, body) = page.saved();
        // The path the server put in the name is not one.
        assert!(got.ends_with(name) && !got.contains('/'), "{path}: {got}");
        assert_eq!(body, text);
        // The page still runs.
        assert!(page.engine.execute_script(page.id, "document.title").unwrap().contains("page"));
    }
    // An error is not the file: nothing is saved, and as an attachment it is no page either.
    let missing = page.server.url("/missing.zip");
    assert!(page.rt.block_on(page.engine.load_url(page.id, missing)).is_err());
    assert_eq!(page.title().as_deref(), Some("page"));
    assert!(page.engine.take_downloads(page.id).is_empty());
}

/// The navigation's own response is saved: a link that works once, or an order, is asked for once.
#[test]
fn a_file_is_asked_for_once() {
    let mut page = Page::open();
    page.go("/big.zip");
    assert_eq!(page.title().as_deref(), Some("page"));
    let (name, body) = page.saved();
    assert_eq!((name.as_str(), body.len()), ("big.zip", BIG));
    let asked = page.server.requests().iter().filter(|(target, _)| target == "/big.zip").count();
    assert_eq!(asked, 1);
}

/// A file whose address the person typed is not one the page saves: the next one is saved too.
#[test]
fn every_file_the_person_asks_for_by_address_is_saved() {
    let mut page = Page::open();
    for path in ["/attached", "/pack.zip", "/attached"] {
        let url = page.server.url(path);
        page.engine.load_asked_by(page.id, &url, AskedBy::User);
        page.go(path);
        assert_eq!(page.files(), 1, "{path}");
    }
    // Said for one URL's next load only.
    page.engine.load_asked_by(page.id, &page.server.url("/page"), AskedBy::User);
    page.go("/attached");
    page.go("/pack.zip");
    assert_eq!(page.files(), 1, "the page's one");
}

/// A page that starts two navigations at once loses the first one's initiator. Neither is the person's.
#[test]
fn a_page_that_navigates_twice_at_once_saves_one_file() {
    let mut page = Page::open();
    let mut urls = Vec::new();
    for _ in 0..3 {
        for path in ["/attached", "/pack.zip"] {
            page.engine.execute_script(page.id, &format!("location.href = '{path}'")).unwrap();
            urls.extend(page.engine.take_script_navigation(page.id));
        }
    }
    assert_eq!(urls.len(), 6);
    for url in urls {
        let _ = page.rt.block_on(page.engine.load_url(page.id, Url::parse(&url).unwrap()));
    }
    assert_eq!(page.files(), 1);
}

/// A `download` link that leads to another origin counted when it was clicked, not again when followed.
#[test]
fn a_link_followed_instead_of_saved_counts_once() {
    let mut page = Page::open();
    page.go("/attached");
    assert_eq!(page.files(), 1);
    page.engine.load_asked_by(page.id, &page.server.url("/pack.zip"), AskedBy::Link { by_user: false });
    page.go("/pack.zip");
    assert_eq!(page.files(), 1);
}

impl Page {
    /// What the page's script asks for, followed as the app does.
    fn follow(&mut self) {
        if let Some(url) = self.engine.take_script_navigation(self.id) {
            let _ = self.rt.block_on(self.engine.load_url(self.id, Url::parse(&url).unwrap()));
        }
    }

    fn files(&mut self) -> usize {
        self.engine.take_downloads(self.id).len()
    }
}

/// A tab saves one file without the person, whichever way the page asks and however often it loads itself.
#[test]
fn a_page_without_the_person_saves_one_file() {
    let mut page = Page::open();
    let to_file = "location.href = '/attached'";
    let link = "(function () { var a = document.createElement('a'); a.href = '/data.bin'; a.download = 'x'; a.click(); })()";
    let mut saved = 0;
    for turn in 0..4 {
        for script in [to_file, link, to_file] {
            page.engine.execute_script(page.id, script).unwrap();
            saved += page.files();
            page.follow();
            saved += page.files();
        }
        assert_eq!(saved, 1, "turn {turn}");
        page.engine.execute_script(page.id, "location.reload()").unwrap();
        page.follow();
        assert_eq!(page.title().as_deref(), Some("page"));
    }
    // A click is the person asking: the count begins again.
    assert_eq!(page.click(20.0), None);
    assert_eq!(page.files(), 1);
    for _ in 0..30 {
        page.engine.execute_script(page.id, link).unwrap();
        saved += page.files();
    }
    assert_eq!(saved, 1 + 9, "ten for one click");
    // A load that names no page behind it is not a click: it starts no new count.
    page.go("/page");
    page.engine.execute_script(page.id, link).unwrap();
    assert_eq!(page.files(), 0);
}
