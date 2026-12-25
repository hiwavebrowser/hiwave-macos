// What a page reports of itself under zoom; page_zoom_log.mjs runs it in Chrome and
// rustkit-engine's page_zoom_tests in RustKit. An expression: a function returning plain data.
(() => {
  const r = (e) => { const b = e.getBoundingClientRect(); return [b.x, b.y, b.width, b.height]; };
  const mq = (q) => matchMedia(q).matches;
  const els = {};
  for (const e of document.querySelectorAll('[id]')) {
    const cs = getComputedStyle(e);
    els[e.id] = {
      rect: r(e), offset: [e.offsetLeft, e.offsetTop, e.offsetWidth, e.offsetHeight],
      client: [e.clientLeft, e.clientWidth, e.clientHeight], scroll: [e.scrollWidth, e.scrollHeight],
      width: cs.width, height: cs.height, border: cs.borderTopWidth, outline: cs.outlineWidth,
      font: cs.fontSize, lh: cs.lineHeight, zoom: cs.zoom, pad: cs.paddingTop, margin: cs.marginTop,
      left: cs.left, transform: cs.transform, ls: cs.letterSpacing, indent: cs.textIndent, cz: e.currentCSSZoom,
    };
  }
  const w = innerWidth;
  const range = document.createRange();
  const para = document.getElementById('para');
  let lines = null;
  if (para) { range.selectNodeContents(para); lines = Array.from(range.getClientRects()).map((b) => [b.y, b.width, b.height]); }
  // The width the media queries see, to 1/100 px.
  let lo = w - 2, hi = w + 2;
  for (let i = 0; i < 20; i++) { const mid = (lo + hi) / 2; if (mq(`(min-width:${mid}px)`)) lo = mid; else hi = mid; }
  return {
    inner: [innerWidth, innerHeight], outer: [outerWidth, outerHeight], dpr: devicePixelRatio,
    screen: [screen.width, screen.height, screen.availWidth],
    vv: self.visualViewport ? [visualViewport.width, visualViewport.height, visualViewport.scale] : null,
    doc: [document.documentElement.clientWidth, document.documentElement.clientHeight, document.documentElement.scrollHeight],
    mqWidth: lo, mqInner: mq(`(width:${w}px)`), mqDpr: mq(`(resolution:${devicePixelRatio}dppx)`), mq1: mq('(resolution:1dppx)'),
    mqWebkit: mq(`(-webkit-device-pixel-ratio:${devicePixelRatio})`), lines, els,
  };
})
