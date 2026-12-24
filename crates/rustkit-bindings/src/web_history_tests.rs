//! Session history (`history.pushState`/`replaceState`/`state`/`length`,
//! traversal with `popstate`) and the anchor URL parts (HTML
//! §7.4 and the HTMLHyperlinkElementUtils mixin). Its own test module so it
//! does not collide with the other families' tests in `lib.rs`.

use super::*;

const PAGE: &str = r#"<!DOCTYPE html><html><body>
<a id="rel" href="../page?x=1#frag">rel</a><a id="abs" href="http://other.test:8080/p/q?s#h">abs</a>
<a id="none">none</a><a id="bad" href="http://[bad">bad</a></body></html>"#;

fn bound() -> DomBindings {
    let bindings = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    bindings
        .set_document(Rc::new(Document::parse_html(PAGE).unwrap()))
        .unwrap();
    bindings
        .set_location(&Url::parse("https://site.test/dir/index.html?a=1#top").unwrap())
        .unwrap();
    bindings
}

fn ev(bindings: &DomBindings, script: &str) -> String {
    match bindings.evaluate(script).unwrap() {
        JsValue::String(s) => s,
        JsValue::Boolean(b) => b.to_string(),
        JsValue::Number(n) => n.to_string(),
        JsValue::Null => "null".to_string(),
        JsValue::Undefined => "undefined".to_string(),
        other => panic!("{script} evaluated to {other:?}"),
    }
}

/// Run queued tasks (popstate is fired from a task, not synchronously).
fn settle(bindings: &DomBindings) {
    bindings.run_timers(1000, 100).unwrap();
}

#[test]
fn push_state_updates_state_length_and_location() {
    let b = bound();
    assert_eq!(
        ev(
            &b,
            "var r = [history.length, String(history.state), 'state' in history]; \
             history.pushState({ n: 1, list: [1, 2] }, '', '/other/path?q=2#h'); \
             r.push(history.length, history.state.n, history.state.list.join('+'), \
                    location.href, location.pathname, location.search, location.hash, document.URL); \
             history.pushState(null, '', 'rel'); \
             r.push(history.length, String(history.state), location.href); \
             history.pushState(7, ''); \
             r.push(history.length, history.state, location.href); \
             r.join(',')"
        ),
        "1,null,true,2,1,1+2,https://site.test/other/path?q=2#h,/other/path,?q=2,#h,\
         https://site.test/other/path?q=2#h,3,null,https://site.test/other/rel,\
         4,7,https://site.test/other/rel"
    );
}

#[test]
fn state_is_a_structured_copy() {
    let b = bound();
    assert_eq!(
        ev(
            &b,
            "var o = { a: 1, d: new Date(5), nested: { x: [1] } }; o.self = o; \
             history.pushState(o, ''); o.a = 2; o.nested.x.push(2); \
             var s = history.state, r = [s === o, s.a, s.nested.x.length, s.self === s, \
                                         s.d instanceof Date, s.d.getTime(), history.state === s]; \
             try { history.pushState({ f: function () {} }, ''); r.push('no throw'); } \
             catch (e) { r.push(e.name, e instanceof DOMException); } \
             r.push(history.length); r.join(',')"
        ),
        "false,1,1,true,true,5,true,DataCloneError,true,2"
    );
}

#[test]
fn replace_state_keeps_length() {
    let b = bound();
    assert_eq!(
        ev(
            &b,
            "history.replaceState({ k: 'v' }, '', '?b=2'); \
             var r = [history.length, history.state.k, location.href, location.search, location.hash]; \
             history.replaceState(null, '', null); r.push(location.href, String(history.state)); \
             r.join(',')"
        ),
        "1,v,https://site.test/dir/index.html?b=2,?b=2,,https://site.test/dir/index.html?b=2,null"
    );
}

#[test]
fn cross_origin_and_unparsable_urls_throw_security_error() {
    let b = bound();
    assert_eq!(
        ev(
            &b,
            "var r = []; \
             ['https://evil.test/x', 'http://site.test/x', 'https://site.test:444/x', 'http://[bad'].forEach(function (u) { \
               try { history.pushState(null, '', u); r.push('no throw'); } \
               catch (e) { r.push(e.name, e instanceof DOMException); } \
             }); \
             try { history.replaceState(null, '', 'https://evil.test/'); r.push('no throw'); } \
             catch (e) { r.push(e.name); } \
             try { history.pushState(); r.push('no throw'); } catch (e) { r.push(e.name); } \
             r.push(history.length, location.href); r.join(',')"
        ),
        "SecurityError,true,SecurityError,true,SecurityError,true,SecurityError,true,\
         SecurityError,TypeError,1,https://site.test/dir/index.html?a=1#top"
    );
}

#[test]
fn back_forward_go_fire_popstate_with_state() {
    let b = bound();
    ev(
        &b,
        "window.log = []; \
         window.addEventListener('popstate', function (e) { \
           log.push(e.type + ':' + JSON.stringify(e.state) + ':' + location.pathname + ':' + \
                    (e instanceof PopStateEvent) + ':' + (history.state === e.state)); \
         }); \
         history.pushState({ p: 1 }, '', '/one'); \
         history.pushState({ p: 2 }, '', '/two'); \
         history.back(); log.push('sync:' + location.pathname);",
    );
    settle(&b);
    assert_eq!(
        ev(&b, "log.join('|')"),
        "sync:/two|popstate:{\"p\":1}:/one:true:true"
    );
    ev(&b, "log = []; history.go(-1);");
    settle(&b);
    assert_eq!(
        ev(&b, "log.join('|') + '|' + history.length"),
        "popstate:null:/dir/index.html:true:true|3"
    );
    ev(&b, "log = []; history.forward(); history.go(5);");
    settle(&b);
    assert_eq!(ev(&b, "log.join('|')"), "popstate:{\"p\":1}:/one:true:true");
    // A push from the middle drops the forward entries.
    ev(
        &b,
        "log = []; history.pushState('x', '', '/three'); history.forward(); \
         window.onpopstate = function (e) { log.push('on:' + e.state); }; history.go(-2);",
    );
    settle(&b);
    assert_eq!(
        ev(&b, "log.join('|') + '|' + history.length + '|' + location.href"),
        "popstate:null:/dir/index.html:true:true|on:null|3|https://site.test/dir/index.html?a=1#top"
    );
}

#[test]
fn anchor_href_resolves_against_the_document_url() {
    let b = bound();
    assert_eq!(
        ev(
            &b,
            "var a = document.getElementById('rel'), r = []; \
             r.push(a.href, a.protocol, a.host, a.hostname, a.port, a.pathname, a.search, a.hash, \
                    a.origin, String(a)); \
             var x = document.getElementById('abs'); \
             r.push(x.href, x.protocol, x.host, x.hostname, x.port, x.pathname, x.search, x.hash, x.origin); \
             r.join(',')"
        ),
        "https://site.test/page?x=1#frag,https:,site.test,site.test,,/page,?x=1,#frag,\
         https://site.test,https://site.test/page?x=1#frag,\
         http://other.test:8080/p/q?s#h,http:,other.test:8080,other.test,8080,/p/q,?s,#h,\
         http://other.test:8080"
    );
}

#[test]
fn anchor_without_or_with_bad_href() {
    let b = bound();
    assert_eq!(
        ev(
            &b,
            "var n = document.getElementById('none'), d = document.getElementById('bad'); \
             [JSON.stringify(n.href), n.protocol, JSON.stringify(n.pathname), JSON.stringify(n.origin), \
              d.href, d.protocol, JSON.stringify(d.host)].join(',')"
        ),
        "\"\",:,\"\",\"\",http://[bad,:,\"\""
    );
}

#[test]
fn anchor_setters_write_the_href_attribute() {
    let b = bound();
    assert_eq!(
        ev(
            &b,
            "var a = document.createElement('a'), r = []; \
             a.href = '/x/y?z'; r.push(a.getAttribute('href'), a.href, a.pathname); \
             a.pathname = '/new'; a.search = 'k=v'; a.hash = 'h'; r.push(a.href, a.getAttribute('href')); \
             a.hostname = 'other.test'; a.port = '81'; a.protocol = 'http'; r.push(a.href, a.origin); \
             history.pushState(null, '', '/moved/'); var b2 = document.createElement('a'); \
             b2.setAttribute('href', 'z'); r.push(b2.href); \
             r.join(',')"
        ),
        "/x/y?z,https://site.test/x/y?z,/x/y,https://site.test/new?k=v#h,https://site.test/new?k=v#h,\
         http://other.test:81/new?k=v#h,http://other.test:81,https://site.test/moved/z"
    );
}

// ---- navigations script starts (the live app follows them) ----

const DOC: &str = "https://site.test/dir/index.html?a=1#top";

#[test]
fn assigning_location_asks_for_a_navigation() {
    let b = bound();
    // Binding the document and writing its URL are not requests.
    assert_eq!(b.take_navigation_requests(), Vec::<String>::new());

    ev(&b, "location.href = '../next?x=1'; 0");
    assert_eq!(b.take_navigation_requests(), ["https://site.test/next?x=1"]);
    // Taken once.
    assert_eq!(b.take_navigation_requests(), Vec::<String>::new());

    for (script, want) in [
        ("location.assign('/a')", "https://site.test/a"),
        (
            "location.replace('https://other.test/b')",
            "https://other.test/b",
        ),
        ("window.location = '/c'", "https://site.test/c"),
        ("document.location = '/d'", "https://site.test/d"),
    ] {
        b.set_location(&Url::parse(DOC).unwrap()).unwrap();
        ev(&b, &format!("{script}; 0"));
        assert_eq!(b.take_navigation_requests(), [want], "{script}");
    }
    // `window.location = url` used to replace the object with a string.
    assert_eq!(
        ev(&b, "typeof location + ',' + typeof location.assign"),
        "object,function"
    );
}

#[test]
fn what_is_not_a_navigation_asks_for_none() {
    let b = bound();
    // The same document with another fragment, a script URL, a URL that
    // does not parse, and the history API's own rewrites of `location`.
    ev(
        &b,
        "window.log = []; addEventListener('hashchange', function (e) { log.push(e.newURL); }); \
         location.href = '#other'; location.href = 'javascript:void 0'; location.href = 'http://[bad'; \
         history.pushState(null, '', '/pushed'); history.replaceState(null, '', '/replaced'); 0",
    );
    assert_eq!(b.take_navigation_requests(), Vec::<String>::new());
    // The fragment was a navigation inside the document.
    assert_eq!(
        ev(&b, "log.join()"),
        "https://site.test/dir/index.html?a=1#other"
    );
    // `location` reads the document's URL, not what script assigned.
    ev(&b, "location.href = '/away'; 0");
    assert_eq!(ev(&b, "location.href"), "https://site.test/replaced");
    assert_eq!(b.take_navigation_requests(), ["https://site.test/away"]);
    // A new document's URL, written by the engine.
    b.set_location(&Url::parse("https://site.test/elsewhere").unwrap())
        .unwrap();
    assert_eq!(b.take_navigation_requests(), Vec::<String>::new());
    assert_eq!(ev(&b, "location.href"), "https://site.test/elsewhere");
}

#[test]
fn a_script_click_on_a_link_follows_it() {
    let b = bound();
    ev(&b, "document.getElementById('abs').click(); 0");
    assert_eq!(
        b.take_navigation_requests(),
        ["http://other.test:8080/p/q?s#h"]
    );

    // From a descendant of the link, resolved against the document.
    ev(
        &b,
        "var a = document.getElementById('rel'), s = document.createElement('span'); a.appendChild(s); s.click(); 0",
    );
    assert_eq!(
        b.take_navigation_requests(),
        ["https://site.test/page?x=1#frag"]
    );

    // A cancelled click, a link with no href, one that does not parse, one
    // that opens elsewhere, a download, and a button inside a link (the
    // button has the activation) follow nothing.
    ev(
        &b,
        "a.addEventListener('click', function (e) { e.preventDefault(); }); a.click(); \
         document.getElementById('none').click(); document.getElementById('bad').click(); \
         var abs = document.getElementById('abs'); abs.setAttribute('target', '_blank'); abs.click(); \
         abs.removeAttribute('target'); abs.setAttribute('download', ''); abs.click(); \
         abs.removeAttribute('download'); var bt = document.createElement('button'); abs.appendChild(bt); bt.click(); 0",
    );
    assert_eq!(b.take_navigation_requests(), Vec::<String>::new());
}

#[test]
fn location_stringifies_to_its_href_and_can_be_a_url_base() {
    let b = bound();
    assert_eq!(
        ev(&b, "String(location) + '|' + location.toString() + '|' + (location == location.href)"),
        "https://site.test/dir/index.html?a=1#top|https://site.test/dir/index.html?a=1#top|true"
    );
    assert_eq!(
        ev(&b, "new URL('/abs', location).href + ' ' + new URL('rel.js', location).href + ' ' + new URL(location).href"),
        "https://site.test/abs https://site.test/dir/rel.js https://site.test/dir/index.html?a=1#top"
    );
}

#[test]
fn a_script_click_on_a_fragment_link_stays_in_the_document() {
    let b = bound();
    ev(
        &b,
        "window.log = []; addEventListener('hashchange', function (e) { log.push(e.newURL); }); \
         var f = document.createElement('a'); f.setAttribute('href', '#sec'); document.body.appendChild(f); f.click(); 0",
    );
    assert_eq!(b.take_navigation_requests(), Vec::<String>::new());
    assert_eq!(
        ev(
            &b,
            "log.join() + ' ' + location.hash + ' ' + history.length"
        ),
        "https://site.test/dir/index.html?a=1#sec #sec 2"
    );
}

// squarespace's homepage bundle, 2026-10-20: `new URL(path, location)` threw
// "Invalid URL" and its app root unmounted, leaving the page white. Location's
// stringifier (HTML §7.2.4, `stringifier attribute href`) makes the object
// read as its URL wherever a string is wanted.
#[test]
fn location_reads_as_its_href_wherever_a_string_is_wanted() {
    let b = bound();
    assert_eq!(
        ev(
            &b,
            "[String(location), '' + location, `${location}`, new URL('/p?q', location).href, \
             new URL('x', window.location).href, location.toString(), typeof location.toString].join(' ')"
        ),
        "https://site.test/dir/index.html?a=1#top https://site.test/dir/index.html?a=1#top \
         https://site.test/dir/index.html?a=1#top https://site.test/p?q https://site.test/dir/x \
         https://site.test/dir/index.html?a=1#top function"
    );
    // It follows the URL as it changes.
    assert_eq!(
        ev(&b, "history.pushState(null, '', '/moved#m'); String(location) + ' ' + new URL('n', location).href"),
        "https://site.test/moved#m https://site.test/n"
    );
}

/// HistoryHandling "replace" (#707): reload, `location.replace`, and the
/// document's own URL again must ask the embedder to overwrite the current
/// entry. `assign` / a new `href` still push. Portable beside the headless
/// error-page pins that only assert after a full load.
#[test]
fn reload_replace_and_same_url_ask_to_replace_the_history_entry() {
    // Same-URL assign/href only reloads when the document URL has no
    // fragment (`go` treats `#…` as in-document). Match the error-page pins.
    const PAGE_NO_HASH: &str = "https://site.test/dir/index.html?a=1";
    let b = bound();
    for (script, want_url, replace) in [
        ("location.replace('/a')", "https://site.test/a", true),
        (
            "location.assign('/b?x=1')",
            "https://site.test/b?x=1",
            false,
        ),
        ("location.href = '/c'", "https://site.test/c", false),
        (
            "location.href = location.href",
            PAGE_NO_HASH,
            true,
        ),
        (
            "location.assign(location.href)",
            PAGE_NO_HASH,
            true,
        ),
        ("location.reload()", PAGE_NO_HASH, true),
    ] {
        b.set_location(&Url::parse(PAGE_NO_HASH).unwrap()).unwrap();
        let _ = b.take_navigation_requests_with_replace();
        ev(&b, &format!("{script}; 0"));
        assert_eq!(
            b.take_navigation_requests_with_replace(),
            [(want_url.to_string(), replace)],
            "{script}"
        );
    }
    // Same href with a fragment is not a navigation (fragment no-op).
    b.set_location(&Url::parse(DOC).unwrap()).unwrap();
    let _ = b.take_navigation_requests_with_replace();
    ev(&b, "location.href = location.href; 0");
    assert_eq!(
        b.take_navigation_requests_with_replace(),
        Vec::<(String, bool)>::new(),
        "identical URL with a hash stays in the document"
    );
    // A fragment-only write stays in the document.
    ev(&b, "location.href = '#other'; 0");
    assert_eq!(
        b.take_navigation_requests_with_replace(),
        Vec::<(String, bool)>::new()
    );
}

/// Declarative refresh (#707): after `load`, the first parsable
/// `<meta http-equiv=refresh>` asks for its URL (or this document again)
/// with historyHandling "replace", so a looping interstitial does not grow
/// the session history every tick.
#[test]
fn a_meta_refresh_after_load_asks_to_replace_the_history_entry() {
    let with_url = r#"<!DOCTYPE html><html><head>
<meta http-equiv="refresh" content="0;url=/next">
</head><body></body></html>"#;
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    b.set_document(Rc::new(Document::parse_html(with_url).unwrap()))
        .unwrap();
    b.set_location(&Url::parse("https://site.test/page").unwrap())
        .unwrap();
    let _ = b.take_navigation_requests_with_replace();
    b.fire_lifecycle_event(LifecycleTarget::Window, "load")
        .unwrap();
    assert_eq!(
        b.take_navigation_requests_with_replace(),
        Vec::<(String, bool)>::new(),
        "refresh waits for its delay, even at 0s"
    );
    b.run_timers(0, 10).unwrap();
    assert_eq!(
        b.take_navigation_requests_with_replace(),
        [("https://site.test/next".into(), true)]
    );

    // No URL: reload this document, still replace.
    let reload = r#"<!DOCTYPE html><html><head>
<meta http-equiv=refresh content="1">
</head><body></body></html>"#;
    b.set_document(Rc::new(Document::parse_html(reload).unwrap()))
        .unwrap();
    b.set_location(&Url::parse("https://site.test/again").unwrap())
        .unwrap();
    let _ = b.take_navigation_requests_with_replace();
    b.fire_lifecycle_event(LifecycleTarget::Window, "load")
        .unwrap();
    b.run_timers(999, 10).unwrap();
    assert_eq!(
        b.take_navigation_requests_with_replace(),
        Vec::<(String, bool)>::new()
    );
    b.run_timers(1000, 10).unwrap();
    assert_eq!(
        b.take_navigation_requests_with_replace(),
        [("https://site.test/again".into(), true)]
    );
}

/// HTML §7.2.4 hash setter (#850 / e00f0988): when the new fragment equals
/// the current one (none reads as empty), return — no hashchange, no history
/// entry, URL unchanged. Portable beside the headless scroll_into_view pins.
#[test]
fn the_hash_setter_does_nothing_for_the_fragment_already_there() {
    let b = bound();
    // DOC ends in `#top`.
    assert_eq!(
        ev(
            &b,
            "window.hc = 0; addEventListener('hashchange', function () { hc++; }); \
             var len = history.length; location.hash = 'top'; location.hash = '#top'; \
             [hc, history.length - len, location.hash, location.href].join()"
        ),
        "0,0,#top,https://site.test/dir/index.html?a=1#top"
    );
    // A different fragment still navigates inside the document.
    assert_eq!(
        ev(
            &b,
            "var len = history.length; location.hash = 'other'; \
             [hc, history.length - len, location.hash].join()"
        ),
        "1,1,#other"
    );

    // No fragment: clearing stays put (Chromium keeps `/`, not `/#`).
    b.set_location(&Url::parse("https://site.test/dir/index.html?a=1").unwrap())
        .unwrap();
    assert_eq!(
        ev(
            &b,
            "window.hc = 0; var len = history.length; \
             location.hash = ''; location.hash = '#'; \
             [hc, history.length - len, location.hash, location.href].join()"
        ),
        "0,0,,https://site.test/dir/index.html?a=1"
    );
    // A bare `#` already there is the empty fragment; clearing is still a no-op.
    b.set_location(&Url::parse("https://site.test/dir/index.html?a=1#").unwrap())
        .unwrap();
    assert_eq!(
        ev(
            &b,
            "window.hc = 0; var len = history.length; \
             location.hash = ''; location.hash = '#'; \
             [hc, history.length - len, location.href.endsWith('#')].join()"
        ),
        "0,0,true"
    );
}

fn entry(path: &str, state: Option<&str>) -> HistoryEntry {
    HistoryEntry { url: format!("https://site.test{path}"), state: state.map(String::from) }
}

/// The document is one of several in the tab.
fn placed(before: usize, after: usize) -> DomBindings {
    let b = bound();
    b.set_history_place(&HistoryPlace { before, after, ..Default::default() }).unwrap();
    b
}

/// Chrome 148: `tools/parity_oracle/history_steps_cases.json`.
#[test]
fn a_step_to_another_document_is_asked_of_the_embedder() {
    let b = placed(2, 1);
    assert_eq!(ev(&b, "history.length"), "4");
    for (script, want) in [
        ("history.back()", vec![-1]),
        ("history.forward()", vec![1]),
        ("history.go(-2)", vec![-2]),
        ("history.go(-3); history.go(2)", vec![]),
        ("history.back(); history.back()", vec![-1, -1]),
        ("history.go(1.9); history.go('-1'); history.go(4294967295)", vec![1, -1, -1]),
    ] {
        b.evaluate(script).unwrap();
        settle(&b);
        let want: Vec<_> = want.into_iter().map(HistoryChange::Step).collect();
        assert_eq!(b.take_history_changes(), want, "{script}");
        assert_eq!(ev(&b, "location.pathname"), "/dir/index.html", "{script}");
    }
    assert_eq!(b.take_navigation_requests(), Vec::<String>::new());
}

/// An entry added before the step is taken does not move where it goes: a
/// "Back" link is often `<a href="#" onclick="history.back()">`.
#[test]
fn a_step_counts_from_the_entry_it_was_asked_on() {
    let b = placed(2, 0);
    b.evaluate(
        "var a = document.getElementById('rel'); a.setAttribute('href', '#here'); \
         a.onclick = function () { history.back(); }; a.click()",
    )
    .unwrap();
    settle(&b);
    let here = entry("/dir/index.html?a=1#here", None);
    assert_eq!(b.take_history_changes(), [HistoryChange::Push(here), HistoryChange::Step(-2)]);
    // Within the document.
    b.evaluate("history.back(); history.pushState(null, '', '/one')").unwrap();
    settle(&b);
    assert_eq!(b.take_history_changes(), [HistoryChange::Push(entry("/one", None)), HistoryChange::Moved(-2)]);
    // What it was to go forward to is gone.
    let b = placed(0, 1);
    b.evaluate("history.forward(); history.pushState(null, '', '/one')").unwrap();
    settle(&b);
    assert_eq!(b.take_history_changes(), [HistoryChange::Push(entry("/one", None))]);
}

/// A step and an address in one turn: `(before, after the user used the page)`.
#[test]
fn a_step_wins_over_an_address_unless_the_user_has_used_the_page() {
    let (step, next) = (vec![HistoryChange::Step(-1)], vec!["https://site.test/d".to_string()]);
    let (goes_back, goes_there) = ((step, vec![]), (vec![], next));
    for (script, unused, used) in [
        ("history.back(); location.href = '/d'", &goes_back, &goes_there),
        ("location.href = '/d'; history.back()", &goes_back, &goes_back),
        ("history.back(); location.replace('/d')", &goes_back, &goes_there),
        // Past the end it is no step.
        ("history.forward(); location.href = '/d'", &goes_there, &goes_there),
        ("location.href = '/d'; history.forward()", &goes_there, &goes_there),
    ] {
        for (user, want) in [(false, unused), (true, used)] {
            let b = placed(2, 0);
            if user {
                b.notify_user_activation();
            }
            b.evaluate(script).unwrap();
            settle(&b);
            assert_eq!(&(b.take_history_changes(), b.take_navigation_requests()), want, "{script}, user {user}");
        }
    }
    // A clicked link comes after its handlers; the engine says it is followed.
    let b = placed(2, 0);
    b.evaluate("history.back()").unwrap();
    b.drop_history_steps().unwrap();
    settle(&b);
    assert_eq!(b.take_history_changes(), []);
    b.evaluate("history.back()").unwrap();
    settle(&b);
    assert_eq!(b.take_history_changes(), [HistoryChange::Step(-1)]);
}

#[test]
fn a_step_of_nothing_loads_the_page_again() {
    let b = placed(2, 1);
    for call in ["go(0)", "go()", "go('x')", "go(0.9)", "go(null)", "go(Infinity)", "go(NaN)"] {
        b.evaluate(&format!("history.{call}")).unwrap();
        let want = ("https://site.test/dir/index.html?a=1#top".to_string(), true);
        assert_eq!(b.take_navigation_requests_with_replace(), [want], "{call}");
        assert_eq!(b.take_navigation_initiators().0.unwrap().0, "reload", "{call}");
    }
    assert_eq!(b.take_history_changes(), []);
}

/// Its own entries first, then the documents around them.
#[test]
fn a_page_with_entries_of_its_own_steps_through_them_first() {
    let b = placed(1, 3);
    b.evaluate(
        "var heard = []; addEventListener('popstate', function (e) { heard.push(JSON.stringify(e.state)); }); \
         history.pushState({ n: 1 }, '', '/a1'); history.pushState(null, '', '/a2'); history.replaceState(3, '', '/a3')",
    )
    .unwrap();
    assert_eq!(ev(&b, "history.length"), "4");
    let mut changes = b.take_history_changes();
    // The state is text only `web_history.js` reads.
    let HistoryChange::Push(first) = changes.remove(0) else { panic!() };
    assert_eq!((first.url.as_str(), first.state.is_some()), ("https://site.test/a1", true));
    assert_eq!(changes, [HistoryChange::Push(entry("/a2", None)), HistoryChange::Replace(entry("/a3", Some("[3,[]]")))]);
    b.evaluate("history.back(); history.back(); history.back()").unwrap();
    settle(&b);
    assert_eq!(ev(&b, "heard.join() + location.pathname + history.length"), "{\"n\":1},null/dir/index.html4");
    assert_eq!(b.take_history_changes(), [HistoryChange::Moved(-1), HistoryChange::Moved(-1), HistoryChange::Step(-1)]);
}

/// The page of an entry shown before: its state is there from the start, no
/// `popstate` says so, and the entries around it are the page's own again.
#[test]
fn a_page_shown_again_has_its_state_and_its_entries() {
    let first = placed(1, 0);
    first
        .evaluate(
            "var o = { d: new Date(5), m: new Map([[1, { x: 2 }]]), s: new Set(['a']), u: undefined, n: [NaN, -0, , 1n], \
                       b: new Uint8Array([1, 2, 3]).subarray(1), r: /x/gi, e: new TypeError('no') }; \
             o.self = o; history.pushState(o, '', '/a1'); history.pushState('last', '', '/a2')",
        )
        .unwrap();
    let own: Vec<_> = first
        .take_history_changes()
        .into_iter()
        .map(|change| match change {
            HistoryChange::Push(entry) => entry,
            other => panic!("{other:?}"),
        })
        .collect();
    let b = bound();
    b.set_location(&Url::parse("https://site.test/a1").unwrap()).unwrap();
    let mut entries = vec![entry("/a", None)];
    entries.extend(own);
    b.set_history_place(&HistoryPlace { before: 1, after: 2, entries, at: 1 }).unwrap();
    assert_eq!(
        ev(
            &b,
            "var heard = []; addEventListener('popstate', function (e) { heard.push(e.state); }); var s = history.state; \
             [history.length, s.d.getTime(), s.m.get(1).x, s.s.has('a'), 'u' in s, s.u, s.n.length, isNaN(s.n[0]), 1 / s.n[1], \
              2 in s.n, String(s.n[3]), s.b.length, s.b[0], String(s.r), s.e instanceof TypeError, s.e.message, s.self === s, \
              heard.length].join()"
        ),
        "6,5,2,true,true,,4,true,-Infinity,false,1,2,2,/x/gi,true,no,true,0"
    );
    b.evaluate("history.forward()").unwrap();
    settle(&b);
    assert_eq!(ev(&b, "heard.join() + location.pathname"), "last/a2");
    assert_eq!(b.take_history_changes(), [HistoryChange::Moved(1)]);
}

#[test]
fn a_tab_has_at_most_fifty_entries() {
    let b = placed(2, 0);
    b.evaluate("for (var i = 0; i < 60; i++) history.pushState(i, '', '/a' + i)").unwrap();
    assert_eq!(ev(&b, "history.length + ',' + history.state"), "50,59");
    b.evaluate("history.go(-49)").unwrap();
    settle(&b);
    assert_eq!(ev(&b, "history.length + ',' + history.state"), "50,10");
}

/// Without an embedder that keeps a history (a capture), nothing is recorded.
#[test]
fn a_document_on_its_own_reports_nothing() {
    let b = bound();
    b.evaluate("history.pushState(1, ''); history.go(-5); history.forward(); history.back(); history.back()").unwrap();
    settle(&b);
    assert_eq!((ev(&b, "history.length"), b.take_history_changes()), ("2".into(), vec![]));
}
