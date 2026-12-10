//! DOM-GAPS-WEB1000 B1 (Reduce's WEB-1000 cluster, via ZeuzGb #359): `document.readyState`, `cookie`,
//! `referrer`, `URL`, `domain` and `lastModified` are accessors on `Document.prototype`, not own data
//! properties of the document. Vimeo's script reads `Object.getOwnPropertyDescriptor(
//! Document.prototype, 'cookie').get` and `lastModified`; with the members own, the prototype
//! has nothing to read.
//!
//! The page runs the probe inline, during parse, as Chrome does (`readyState` is then `loading`).
//! Expected values: Chrome for Testing 148.0.7778.216, headless `--dump-dom` of the same page
//! (2026-12-09). Not compared: a value that depends on the page's address (`URL` is only
//! checked to be a string). Not here: `designMode` (absent on `Document.prototype`; Chrome 148's
//! `on` makes the document editable) and `location` (Chrome keeps it as an own, unforgeable
//! property of the document; RustKit has a prototype accessor): rows DOCUMENT-DESIGNMODE and
//! DOCUMENT-LOCATION-OWN.
//!
//! Runs in the engine headless lib suite (gate stage 1).

use super::*;

const PAGE: &str = r#"<!doctype html><html><head><title>t</title></head><body><div id=out></div><script>
var r=[]; function rec(k,f){ try { r.push(k+'='+f()); } catch(e) { r.push(k+'=!'+e.name); } }
var D=Document.prototype, own=Object.getOwnPropertyDescriptor.bind(Object);
['readyState','cookie','referrer','URL','documentURI','domain','lastModified','title','characterSet','contentType','compatMode','dir','hidden','visibilityState','defaultView','lastModified','cookie'].forEach(function(k){
  var pd=own(D,k), od=own(document,k);
  r.push('proto.'+k+'='+(pd?(pd.get?'get':'value')+(pd.set?'+set':''):'none')+'/own='+(od?'yes':'no'));
});
rec('desc.readyState.enum', function(){ return own(D,'readyState').enumerable+','+own(D,'readyState').configurable; });
rec('readyState.val', function(){ return document.readyState; });
rec('readyState.set', function(){ document.readyState='x'; return document.readyState; });
rec('cookie.rw', function(){ document.cookie='a=1'; return document.cookie.indexOf('a=1')>=0; });
rec('cookie.type', function(){ return typeof document.cookie; });
rec('url.type', function(){ return typeof document.URL; });
rec('url.set', function(){ var u=document.URL; document.URL='http://x/'; return document.URL===u; });
rec('referrer', function(){ return JSON.stringify(document.referrer); });
rec('domain.type', function(){ return typeof document.domain; });
rec('lastmod', function(){ return /^\d\d\/\d\d\/\d{4} \d\d:\d\d:\d\d$/.test(document.lastModified); });
rec('proto.get.nonDoc', function(){ return own(D,'cookie').get.call({}); });
rec('proto.get.detached', function(){ var d=document.implementation.createHTMLDocument('x'); return [d.readyState, JSON.stringify(d.referrer), d.URL, d.domain, d.cookie, /^\d\d/.test(d.lastModified)].join(','); });
rec('xmldoc', function(){ var d=document.implementation.createDocument(null,'a'); return [d.readyState, d.URL, typeof d.lastModified].join(','); });
rec('keys.inown', function(){ return Object.keys(document).filter(function(k){return ['readyState','cookie','referrer','URL','domain','lastModified'].indexOf(k)>=0;}).join(','); });
rec('forin.has', function(){ var f=[]; for (var k in document) if (['readyState','cookie','referrer','URL','domain','lastModified'].indexOf(k)>=0) f.push(k); return f.sort().join(','); });
rec('hasOwn.cookie', function(){ return Object.prototype.hasOwnProperty.call(document,'cookie'); });
rec('define.override', function(){ Object.defineProperty(document,'cookie',{get:function(){return 'z';},configurable:true}); var v=document.cookie; delete document.cookie; return v+'/'+typeof document.cookie; });
rec('docuri.eq', function(){ return document.documentURI===document.URL; });
rec('docuri.detached', function(){ var d=document.implementation.createHTMLDocument('x'); return d.documentURI; });
rec('docuri.set', function(){ var u=document.documentURI; document.documentURI='http://x/'; return document.documentURI===u; });
rec('dir.default', function(){ return JSON.stringify(document.dir); });
rec('dir.set', function(){ document.dir='rtl'; var o=document.dir+'/'+document.documentElement.getAttribute('dir'); return o; });
rec('dir.invalid', function(){ document.dir='sideways'; return JSON.stringify(document.dir)+'/'+document.documentElement.getAttribute('dir'); });
rec('dir.viaElement', function(){ document.documentElement.setAttribute('dir','ltr'); return document.dir; });
rec('dir.detached', function(){ var d=document.implementation.createHTMLDocument('x'); d.dir='rtl'; return d.dir+'/'+d.documentElement.getAttribute('dir'); });
rec('dir.xml', function(){ var d=document.implementation.createDocument(null,'a'); return JSON.stringify(d.dir); });
document.getElementById('out').textContent=r.join('|');
</script></body></html>
"#;

/// Every probe, in order, as Chrome 148 answers it.
const CHROME_148: &[&str] = &[
    "proto.readyState=get/own=no",
    "proto.cookie=get+set/own=no",
    "proto.referrer=get/own=no",
    "proto.URL=get/own=no",
    "proto.documentURI=get/own=no",
    "proto.domain=get+set/own=no",
    "proto.lastModified=get/own=no",
    "proto.title=get+set/own=no",
    "proto.characterSet=get/own=no",
    "proto.contentType=get/own=no",
    "proto.compatMode=get/own=no",
    "proto.dir=get+set/own=no",
    "proto.hidden=get/own=no",
    "proto.visibilityState=get/own=no",
    "proto.defaultView=get/own=no",
    "proto.lastModified=get/own=no",
    "proto.cookie=get+set/own=no",
    "desc.readyState.enum=true,true",
    "readyState.val=loading",
    "readyState.set=loading",
    "cookie.rw=false",
    "cookie.type=string",
    "url.type=string",
    "url.set=true",
    "referrer=\"\"",
    "domain.type=string",
    "lastmod=true",
    "proto.get.nonDoc=!TypeError",
    "proto.get.detached=loading,\"\",about:blank,,,true",
    "xmldoc=complete,about:blank,string",
    "keys.inown=",
    "forin.has=URL,cookie,domain,lastModified,readyState,referrer",
    "hasOwn.cookie=false",
    "define.override=z/string",
    "docuri.eq=true",
    "docuri.detached=about:blank",
    "docuri.set=true",
    "dir.default=\"\"",
    "dir.set=rtl/rtl",
    "dir.invalid=\"\"/sideways",
    "dir.viaElement=ltr",
    "dir.detached=rtl/rtl",
    "dir.xml=\"\"",
];

#[test]
fn document_members_are_prototype_accessors_as_chrome() {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
    engine.load_html(view, PAGE).expect("load_html");
    let got = engine.execute_script(view, "document.getElementById('out').textContent").expect("read");
    // The runtime hands a string back as `String("...")`, quotes escaped.
    let got = got.trim_start_matches("String(\"").trim_end_matches("\")").replace("\\\"", "\"");
    let got: Vec<&str> = got.split('|').collect();
    let wrong: Vec<String> = CHROME_148
        .iter()
        .zip(got.iter().chain(std::iter::repeat(&"<missing>")))
        .filter(|(want, got)| want != got)
        .map(|(want, got)| format!("{got} (Chrome 148: {want})"))
        .collect();
    assert!(wrong.is_empty(), "{} of {} differ from Chrome 148:\n  {}", wrong.len(), CHROME_148.len(), wrong.join("\n  "));
}
