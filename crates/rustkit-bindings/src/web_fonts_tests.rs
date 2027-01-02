//! `document.fonts`, the host side (web_fonts.rs, web_fonts.js): what the engine publishes is what script reads,
//! what script asks to load is what the engine takes, and each is told once. The orders against Chrome 148 are
//! the engine's `font_face_set_tests`.

use super::*;

fn bound() -> DomBindings {
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    b.set_document(Rc::new(Document::parse_html("<!DOCTYPE html><html><body></body></html>").unwrap())).unwrap();
    b.set_location(&url::Url::parse("https://example.test/").unwrap()).unwrap();
    b
}

fn ev(b: &DomBindings, script: &str) -> String {
    match b.evaluate(script).unwrap() {
        JsValue::String(s) => s,
        other => format!("{other:?}"),
    }
}

fn face(id: u32, family: &str, status: FontFaceStatus) -> FontFaceInfo {
    FontFaceInfo {
        id,
        family: family.to_string(),
        style: "normal".to_string(),
        weight: "normal".to_string(),
        stretch: "normal".to_string(),
        unicode_range: "U+0-10FFFF".to_string(),
        display: "auto".to_string(),
        status,
    }
}

/// A matcher for the tests: the shorthand is the family, `!` is no shorthand.
fn by_family(b: &DomBindings) {
    b.set_font_matcher(Some(Box::new(|faces, font, _| {
        (font != "!").then(|| (0..faces.len()).filter(|&i| faces[i].family == font).collect())
    })));
}

const FACES: &str = "Array.from(document.fonts).map(function (f) { return f.family + ':' + f.status; }).join()";

#[test]
fn script_reads_the_faces_the_engine_published_and_the_same_objects_after_the_next() {
    let b = bound();
    by_family(&b);
    b.set_font_faces(vec![face(1, "A", FontFaceStatus::Unloaded), face(2, "B", FontFaceStatus::Loaded)]);
    assert_eq!(ev(&b, &format!("var first = Array.from(document.fonts); document.fonts.size + ' ' + {FACES}")), "2 A:unloaded,B:loaded");
    assert_eq!(ev(&b, "String([document.fonts.check('A'), document.fonts.check('B'), document.fonts.check('none')])"), "false,true,true");
    assert_eq!(ev(&b, "(function () { try { document.fonts.check('!'); } catch (e) { return e.name; } return 'no error'; })()"), "SyntaxError");
    // The second publish: a face that stays is the object it was, one that went is gone, a new one is last.
    b.set_font_faces(vec![face(2, "B", FontFaceStatus::Loaded), face(3, "C", FontFaceStatus::Unloaded)]);
    assert_eq!(ev(&b, &format!("{FACES} + ' ' + (Array.from(document.fonts)[0] === first[1]) + ' ' + document.fonts.has(first[0])")), "B:loaded,C:unloaded true false");
}

#[test]
fn a_load_is_taken_once_and_answered_when_the_engine_says_so() {
    let b = bound();
    by_family(&b);
    b.set_font_faces(vec![face(1, "A", FontFaceStatus::Unloaded), face(2, "B", FontFaceStatus::Unloaded)]);
    b.fire_font_face_updates().unwrap();
    assert!(!b.font_faces_untold());
    b.evaluate(
        "var log = []; ['loading', 'loadingdone', 'loadingerror'].forEach(function (t) { \
         document.fonts.addEventListener(t, function (e) { log.push(t + '[' + e.fontfaces.map(function (f) { return f.family; }) + ']'); }); }); \
         function ask(font) { document.fonts.load(font).then(function (got) { log.push(font + ' resolved ' + got.length); }, function (e) { log.push(font + ' rejected ' + e.name); }); } \
         ask('A'); ask('A'); ask('B');",
    )
    .unwrap();
    assert_eq!(ev(&b, "document.fonts.status"), "loading");
    // Asked twice, taken once; and not again by the next taking.
    assert_eq!(b.take_font_loads(), vec![1, 2]);
    assert_eq!(b.take_font_loads(), Vec::<u32>::new());
    b.set_font_faces(vec![face(1, "A", FontFaceStatus::Loading), face(2, "B", FontFaceStatus::Loading)]);
    assert!(b.font_faces_untold());
    b.fire_font_face_updates().unwrap();
    assert_eq!(ev(&b, "log.join(' | ') + ' | ' + document.fonts.status"), "loading[] | loading");
    // One face arrives: its promises answer, the set is still loading for the other.
    b.set_font_faces(vec![face(1, "A", FontFaceStatus::Loaded), face(2, "B", FontFaceStatus::Loading)]);
    b.fire_font_face_updates().unwrap();
    assert_eq!(ev(&b, "log.join(' | ') + ' | ' + document.fonts.status"), "loading[] | A resolved 1 | A resolved 1 | loading");
    // The other fails: its promise rejects, then the set is loaded and says which came and which did not.
    b.set_font_faces(vec![face(1, "A", FontFaceStatus::Loaded), face(2, "B", FontFaceStatus::Error)]);
    b.fire_font_face_updates().unwrap();
    assert_eq!(
        ev(&b, "log.join(' | ') + ' | ' + document.fonts.status"),
        "loading[] | A resolved 1 | A resolved 1 | B rejected NetworkError | loadingdone[A] | loadingerror[B] | loaded"
    );
    // A second round on the same set: what is loaded answers with no fetch and no event, what failed rejects.
    b.evaluate("log = []; ask('A'); ask('B');").unwrap();
    assert_eq!(b.take_font_loads(), Vec::<u32>::new());
    b.fire_font_face_updates().unwrap();
    assert_eq!(ev(&b, "log.join(' | ') + ' | ' + document.fonts.status"), "A resolved 1 | B rejected NetworkError | loaded");
    // The same faces published again change nothing and leave nothing to tell.
    b.set_font_faces(vec![face(1, "A", FontFaceStatus::Loaded), face(2, "B", FontFaceStatus::Error)]);
    assert!(!b.font_faces_untold());
}

#[test]
fn a_load_of_a_face_whose_rule_goes_is_over() {
    let b = bound();
    by_family(&b);
    b.set_font_faces(vec![face(1, "A", FontFaceStatus::Unloaded)]);
    b.fire_font_face_updates().unwrap();
    b.evaluate("var said = ''; document.fonts.load('A').then(function () { said = 'resolved'; }, function (e) { said = 'rejected ' + e.name; }); var ready = false; document.fonts.ready.then(function () { ready = true; });").unwrap();
    assert_eq!(b.take_font_loads(), vec![1]);
    b.set_font_faces(Vec::new());
    b.fire_font_face_updates().unwrap();
    assert_eq!(ev(&b, "said + ' ' + ready + ' ' + document.fonts.status + ' ' + document.fonts.size"), "rejected NetworkError true loaded 0");
}

#[test]
fn with_no_engine_the_set_is_empty_and_answers_at_once() {
    let b = bound();
    b.evaluate("var said = []; document.fonts.ready.then(function () { said.push('ready'); }); document.fonts.load('12px A').then(function (got) { said.push('load ' + got.length); });").unwrap();
    b.run_timers(10, 10).unwrap();
    assert_eq!(ev(&b, "said.join() + ' ' + document.fonts.size + ' ' + document.fonts.status"), "ready,load 0 0 loaded");
    assert_eq!(b.take_font_loads(), Vec::<u32>::new());
}

#[test]
fn what_is_asked_before_the_first_publish_waits_for_it() {
    let b = bound();
    by_family(&b);
    b.evaluate("var said = []; document.fonts.ready.then(function () { said.push('ready'); }); document.fonts.load('A').then(function (got) { said.push('load ' + got[0].status); });").unwrap();
    b.run_timers(10, 10).unwrap();
    assert_eq!(ev(&b, "said.join()"), "");
    b.set_font_faces(vec![face(1, "A", FontFaceStatus::Loading)]);
    b.fire_font_face_updates().unwrap();
    assert_eq!(ev(&b, "said.join() + ' ' + document.fonts.status"), " loading");
    b.set_font_faces(vec![face(1, "A", FontFaceStatus::Loaded)]);
    b.fire_font_face_updates().unwrap();
    assert_eq!(ev(&b, "said.join() + ' ' + document.fonts.status"), "load loaded,ready loaded");
}

/// A reaction of `load()` that never ends is stopped, and the set still leaves `loading`: `loadingdone` is fired
/// and `ready` resolves, and the update is not left to be told again.
#[test]
fn the_set_finishes_loading_when_a_reaction_of_load_is_stopped() {
    let b = bound();
    by_family(&b);
    b.set_font_faces(vec![face(1, "A", FontFaceStatus::Unloaded)]);
    b.fire_font_face_updates().unwrap();
    b.evaluate(
        "var log = []; document.fonts.addEventListener('loadingdone', function () { log.push('loadingdone'); }); \
         document.fonts.load('A').then(function () { log.push('spinning'); while (true) {} }); \
         document.fonts.ready.then(function () { log.push('ready'); });",
    )
    .unwrap();
    assert_eq!(b.take_font_loads(), vec![1]);
    b.set_font_faces(vec![face(1, "A", FontFaceStatus::Loaded)]);
    b.set_loop_iteration_limit(10_000);
    assert!(b.fire_font_face_updates().is_err(), "the reaction is stopped, and the caller hears of it");
    assert!(!b.font_faces_untold(), "told: the same update is not fired again");
    assert_eq!(ev(&b, "log.join() + ' ' + document.fonts.status"), "spinning,loadingdone,ready loaded");
}

/// A face script made is an answer of `load()` and `check()` once it is in the set, by the engine's matching as
/// a rule's face is; a rule's faces come first. It is not fetched: its `load()` resolves (web_fonts.js).
#[test]
fn a_face_made_by_script_answers_load_and_check_once_it_is_added() {
    let b = bound();
    by_family(&b);
    b.set_font_faces(vec![face(1, "A", FontFaceStatus::Loaded)]);
    b.fire_font_face_updates().unwrap();
    b.evaluate(
        "var made = new FontFace('S', 'url(/s.woff2)'), said = []; \
         function ask(tag, font) { document.fonts.load(font).then(function (got) { \
             said.push(tag + ' ' + got.length + got.map(function (f) { return f === made ? ' made' : f === twin ? ' twin' : ' rule'; }).join('')); }); } \
         var twin = new FontFace('A', 'url(/t.woff2)'); ask('before', 'S');",
    )
    .unwrap();
    assert_eq!(ev(&b, "String(document.fonts.check('S'))"), "true", "not in the set: nothing to wait for");
    assert_eq!(ev(&b, "document.fonts.add(made); made.status + ' ' + document.fonts.check('S')"), "unloaded false");
    b.evaluate("ask('after', 'S'); document.fonts.add(twin); ask('both', 'A');").unwrap();
    b.run_timers(10, 10).unwrap();
    assert_eq!(ev(&b, "said.join() + ' | ' + made.status + ' ' + twin.status + ' ' + document.fonts.check('S')"), "before 0,after 1 made,both 2 rule twin | loaded loaded true");
    assert_eq!(b.take_font_loads(), Vec::<u32>::new(), "nothing of it is the engine's to fetch");
    assert_eq!(ev(&b, "document.fonts.delete(made); String(document.fonts.check('S'))"), "true");
}
