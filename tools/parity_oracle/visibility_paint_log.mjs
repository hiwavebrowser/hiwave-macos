// VISIBILITY-PAINT: what Chrome for Testing 148 does when an element's `visibility` flips between visible and
// hidden, and when it is `collapse`: which reads change (and which do not) in the same frame as the write.
// The row makes visible <-> hidden a paint-only change for RustKit's script restyle path; every read below is
// a place that path could go stale. Each case writes, then reads synchronously (no frame in between).
//   a. innerText leaves out hidden text.
//   b. focus: a focused element made hidden; focusing a hidden element.
//   c. a visible child inside a hidden parent still paints and is hit; the parent's own area is not.
//   d. scrollWidth / scrollHeight of an ancestor when an overflowing child is hidden.
//   e. elementFromPoint over a hidden box gives what is under it.
//   f. getComputedStyle(...).visibility reads the new value at once.
//   g. collapse on a table row, a table column and a flex item, both directions: geometry.
//   geometry: every element's border box, before and after each visible <-> hidden flip (must not move).
// Output: docs/diagnostics/2026-11-18/visibility_paint_chrome148.json. Requires PARITY_CHROME_PATH.
import { chromium } from 'playwright';
import { writeFileSync, mkdirSync } from 'node:fs';
import { getPinnedExecutablePath } from './deterministic.mjs';

const browser = await chromium.launch({ executablePath: getPinnedExecutablePath({ required: true }), headless: true });
const page = await browser.newPage({ viewport: { width: 800, height: 600 } });
const html = `<!doctype html><style>
  body { margin: 0; font: 16px/20px sans-serif }
  #wrap { position: absolute; left: 0; top: 0; width: 300px; height: 100px; overflow: auto; background: rgb(200, 200, 200) }
  #p { width: 200px; height: 60px; background: rgb(255, 0, 0) }
  #c { visibility: visible; display: inline-block; width: 50px; height: 20px; background: rgb(0, 128, 0) }
  #over { width: 600px; height: 150px; background: rgb(0, 0, 255) }
  #b { position: absolute; left: 400px; top: 0; width: 100px; height: 30px }
  #t1, #t2 { position: absolute; left: 400px; border-collapse: collapse } #t1 { top: 100px } #t2 { top: 250px }
  td { width: 40px; height: 30px; padding: 0 }
  #flex { position: absolute; left: 400px; top: 400px; display: flex; width: 300px; height: 40px }
  #flex > div { width: 100px; height: 40px }
</style>
<div id=wrap><div id=p>parent text <span id=c>child</span></div><div id=over>over</div></div>
<button id=b>button</button>
<table id=t1><tr id=r1><td id=r1a>a</td><td>b</td></tr><tr id=r2><td id=r2a>c</td><td>d</td></tr></table>
<table id=t2><colgroup><col id=col1><col></colgroup><tr><td id=c1a>a</td><td id=c2a>b</td></tr><tr><td>c</td><td>d</td></tr></table>
<div id=flex><div id=f1>one</div><div id=f2>two</div><div id=f3>three</div></div>`;

await page.setContent(html);
const out = { chrome: browser.version(), viewport: [800, 600], cases: {} };
const run = async (name, fn, arg) => {
  out.cases[name] = await page.evaluate(fn, arg);
  console.error(name, JSON.stringify(out.cases[name]));
};
const reset = () => page.setContent(html);

// geometry before/after a flip of #p, #over, #b, #r1, #f2 to hidden and back: nothing moves.
await run('geometry_hidden_and_back', () => {
  const boxes = () => Array.from(document.querySelectorAll('[id]')).map((e) => {
    const r = e.getBoundingClientRect(); return `${e.id}:${r.x},${r.y},${r.width},${r.height}`;
  }).join(' ');
  const ids = ['p', 'over', 'b', 'r1', 'f2', 'col1'];
  const before = boxes();
  ids.forEach((id) => { document.getElementById(id).style.visibility = 'hidden'; });
  const hidden = boxes();
  ids.forEach((id) => { document.getElementById(id).style.visibility = 'visible'; });
  const back = boxes();
  return { unchanged_when_hidden: before === hidden, unchanged_when_back: before === back, before };
});

// a. innerText
await reset();
await run('a_innerText', () => {
  const p = document.getElementById('p'), wrap = document.getElementById('wrap');
  const before = { p: p.innerText, wrap: wrap.innerText };
  p.style.visibility = 'hidden';
  const hidden = { p: p.innerText, wrap: wrap.innerText };
  p.style.visibility = 'visible';
  return { before, hidden, back: { p: p.innerText, wrap: wrap.innerText } };
});

// b. focus
await reset();
await run('b_focus', () => {
  const b = document.getElementById('b');
  b.focus();
  const focused = document.activeElement.id;
  b.style.visibility = 'hidden';
  const sync = document.activeElement.id || document.activeElement.tagName;
  b.offsetWidth; // a style and layout update
  const afterLayout = document.activeElement.id || document.activeElement.tagName;
  b.focus();
  const refocusHidden = document.activeElement.id || document.activeElement.tagName;
  b.blur();
  const blurred = document.activeElement.id || document.activeElement.tagName;
  b.focus();
  const focusHiddenFresh = document.activeElement.id || document.activeElement.tagName;
  b.style.visibility = 'visible';
  b.focus();
  const refocusVisible = document.activeElement.id || document.activeElement.tagName;
  return {
    focused, after_hide_sync: sync, after_hide_and_layout: afterLayout, focus_while_hidden: refocusHidden,
    blurred, focus_hidden_unfocused: focusHiddenFresh, focus_after_visible: refocusVisible,
  };
});
// b2. the same across a frame (focus fix-up may run at the next update of the rendering)
await reset();
await page.evaluate(() => { const b = document.getElementById('b'); b.focus(); b.style.visibility = 'hidden'; });
await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
out.cases.b_focus_after_frames = await page.evaluate(() => document.activeElement.id || document.activeElement.tagName);
console.error('b_focus_after_frames', out.cases.b_focus_after_frames);

// c, e. hit testing: hidden parent, visible child; the parent's own area gives what is under it.
await reset();
await run('c_e_hit_testing', () => {
  const at = (x, y) => { const e = document.elementFromPoint(x, y); return e ? (e.id || e.tagName) : null; };
  const cr = document.getElementById('c').getBoundingClientRect();
  const pr = document.getElementById('p').getBoundingClientRect();
  const child = [cr.x + 5, cr.y + 5], parentArea = [pr.x + 2, pr.y + 2], overArea = [5, 80];
  const before = { child: at(...child), parent: at(...parentArea), over: at(...overArea) };
  document.getElementById('p').style.visibility = 'hidden';
  document.getElementById('over').style.visibility = 'hidden';
  const hidden = { child: at(...child), parent: at(...parentArea), over: at(...overArea) };
  return { points: { child, parentArea, overArea }, before, hidden };
});

// d. scroll extent of the ancestor when an overflowing child is hidden
await reset();
await run('d_scroll_extent', () => {
  const wrap = document.getElementById('wrap'), over = document.getElementById('over');
  const before = [wrap.scrollWidth, wrap.scrollHeight];
  over.style.visibility = 'hidden';
  const hidden = [wrap.scrollWidth, wrap.scrollHeight];
  return { before, hidden };
});

// f. getComputedStyle reads the new value at once, and inherits to the child unless it sets its own
await reset();
await run('f_computed', () => {
  const p = document.getElementById('p'), c = document.getElementById('c');
  p.style.visibility = 'hidden';
  const parent = getComputedStyle(p).visibility, child = getComputedStyle(c).visibility;
  c.style.visibility = '';
  const childInherits = getComputedStyle(c).visibility;
  return { parent, child_own_visible: child, child_inherits: childInherits };
});

// g. collapse: table row, table column, flex item, both directions
await reset();
await run('g_collapse', () => {
  const box = (id) => { const r = document.getElementById(id).getBoundingClientRect(); return [r.x, r.y, r.width, r.height]; };
  const ids = ['t1', 'r1', 'r2a', 't2', 'c1a', 'c2a', 'flex', 'f1', 'f2', 'f3'];
  const snap = () => Object.fromEntries(ids.map((id) => [id, box(id)]));
  const res = { before: snap() };
  for (const [id, label] of [['r1', 'row'], ['col1', 'column'], ['f2', 'flex_item']]) {
    const e = document.getElementById(id);
    e.style.visibility = 'collapse'; res[`${label}_collapse`] = snap();
    res[`${label}_collapse_computed`] = getComputedStyle(e).visibility;
    e.style.visibility = 'visible'; res[`${label}_back`] = snap();
    e.style.visibility = 'hidden'; res[`${label}_hidden`] = snap();
    e.style.visibility = 'collapse'; res[`${label}_hidden_to_collapse`] = snap();
    e.style.visibility = '';
  }
  // collapse on an element where it means hidden (a plain block)
  const p = document.getElementById('p');
  const pb = box('over');
  p.style.visibility = 'collapse';
  res.block_collapse_moves_next = JSON.stringify(box('over')) !== JSON.stringify(pb);
  res.block_collapse_computed = getComputedStyle(p).visibility;
  return res;
});

await browser.close();
mkdirSync('docs/diagnostics/2026-11-18', { recursive: true });
writeFileSync('docs/diagnostics/2026-11-18/visibility_paint_chrome148.json', JSON.stringify(out, null, 1) + '\n');
console.error('wrote docs/diagnostics/2026-11-18/visibility_paint_chrome148.json');
