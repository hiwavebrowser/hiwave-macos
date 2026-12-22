"""Which web APIs the scripts in a set of recorded sites name: sites and script bodies per API. A name in a body
says the code is there, not that the page ran it."""
import base64, gzip, json, pathlib, re, sys
root = pathlib.Path(sys.argv[1])
ctor = "WebSocket EventSource Worker SharedWorker BroadcastChannel Notification PerformanceObserver ReportingObserver MessageChannel OffscreenCanvas AudioContext MediaRecorder MediaSource RTCPeerConnection IntersectionObserver ResizeObserver FontFace DOMParser XMLSerializer XSLTProcessor FileReader ImageCapture CompressionStream DecompressionStream TextDecoderStream WeakRef FinalizationRegistry CSSStyleSheet Highlight PaymentRequest TaskController WebSocketStream Sanitizer ClipboardItem VideoDecoder PressureObserver".split()
pats = {f"new {c}": re.compile(rf"\bnew\s+(?:(?:window|self|globalThis|[a-zA-Z_$]\w?)\.)?{c}\b") for c in ctor}
pats.update({k: re.compile(v) for k, v in {
 "navigator.serviceWorker": r"\bserviceWorker\b", "caches.open": r"\bcaches\.(open|match|keys|delete|has)\b", "indexedDB": r"\bindexedDB\b",
 "webgl": r"['\"](?:experimental-)?webgl2?['\"]", "crypto.subtle": r"\bcrypto\.subtle\b|\.subtle\.(digest|importKey|sign|encrypt)", "scheduler.yield": r"\bscheduler\.(yield|postTask)\b",
 "navigator.locks": r"\.locks\.(request|query)\b", "navigator.credentials": r"\bcredentials\.(get|create|store)\(", "PublicKeyCredential": r"\bPublicKeyCredential\b",
 "navigator.userAgentData": r"\buserAgentData\b", "navigator.connection": r"\bnavigator\.connection\b|\.effectiveType\b", "navigator.storage": r"\bnavigator\.storage\b|\.storage\.estimate\b",
 "navigator.clipboard": r"\.clipboard\.(write|read)", "navigator.permissions": r"\.permissions\.query\b", "navigator.share": r"\bnavigator\.(share|canShare)\b", "navigator.mediaSession": r"\bmediaSession\b",
 "navigator.mediaDevices": r"\bmediaDevices\b", "navigator.getBattery": r"\bgetBattery\b", "navigator.mediaCapabilities": r"\bmediaCapabilities\b", "navigation API": r"\bnavigation\.(navigate|addEventListener|currentEntry|entries)\b",
 "startViewTransition": r"\bstartViewTransition\b", "document.hasStorageAccess": r"\b(has|request)StorageAccess\b", "cookieStore": r"\bcookieStore\b", "visualViewport": r"\bvisualViewport\b",
 "createImageBitmap": r"\bcreateImageBitmap\b", "requestFullscreen": r"\b(webkitR|r)equestFullscreen\b", "speechSynthesis": r"\bspeechSynthesis\b", "showPopover": r"\b(show|hide|toggle)Popover\b",
 "document.fonts": r"\bdocument\.fonts\b", "element.checkVisibility": r"\bcheckVisibility\b", "response.body reader": r"\.body\.getReader\(|\.body\.pipe(Through|To)\(", "Blob.stream": r"\.stream\(\)\.getReader|\.stream\(\)\.pipe",
 "document.prerendering": r"\bdocument\.prerendering\b", "setHTMLUnsafe": r"\bsetHTMLUnsafe\b|\bparseHTMLUnsafe\b", "moveBefore": r"\bmoveBefore\b", "trustedTypes": r"\btrustedTypes\b", "CSS.registerProperty": r"\bCSS\.registerProperty\b",
 "importmap/module preload": r"\bmodulepreload\b", "requestVideoFrameCallback": r"\brequestVideoFrameCallback\b", "PerformanceObserver.supportedEntryTypes": r"\bsupportedEntryTypes\b", "navigator.sendBeacon": r"\bsendBeacon\b",
 "requestMediaKeySystemAccess": r"\brequestMediaKeySystemAccess\b", "AbortSignal.any": r"\bAbortSignal\.any\b", "Promise.withResolvers": r"\bPromise\.withResolvers\b", "Intl.Segmenter": r"\bIntl\.Segmenter\b", "execCommand": r"\bexecCommand\b"}.items()})
hits = {k: {} for k in pats}
sites = 0
for har in sorted(root.glob("*/chrome.har.gz")):
    sites += 1
    for e in json.load(gzip.open(har))["log"]["entries"]:
        c = e["response"].get("content", {}); mime = c.get("mimeType", ""); text = c.get("text")
        if not text or not ("javascript" in mime or "html" in mime): continue
        if c.get("encoding") == "base64":
            text = base64.b64decode(text).decode("utf-8", "replace")
        for k, p in pats.items():
            if p.search(text): hits[k][har.parent.name] = hits[k].get(har.parent.name, 0) + 1
print("sites", sites)
for k, v in sorted(hits.items(), key=lambda kv: -len(kv[1])):
    if v: print(f"{len(v):3} {k:36} {' '.join(sorted(v))}")
print("none:", ", ".join(k for k, v in hits.items() if not v))
