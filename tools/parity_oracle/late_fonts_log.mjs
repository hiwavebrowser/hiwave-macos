// Which web fonts a page fetches after its load, and what then shows them (LATE-FONTS). A server
// logs the font requests; each case is a page and steps of script or typed keys. After each step: which ids of
// the page are drawn in Ahem (five characters at 20px are 100px wide), and the font requests so
// far. Writes late_fonts_cases.json, which late_font_tests.rs runs through the engine.
//
//   PARITY_CHROME_PATH=<pinned Chrome for Testing> node late_fonts_log.mjs [--write]
import { createServer } from 'node:http';
import { readFileSync, writeFileSync } from 'node:fs';
import { chromium } from 'playwright';
import { getDeterministicLaunchOptions } from './deterministic.mjs';

const AHEM = readFileSync(new URL('../../crates/rustkit-text/tests/fixtures/Ahem.ttf', import.meta.url));
const VAR = readFileSync(new URL('../../crates/rustkit-text/tests/fixtures/VarProbe.ttf', import.meta.url));
const face = (family, src, more = '') => `@font-face { font-family: ${family}; src: url(${src}); ${more} }`;
const SPAN = 'span { font: 20px/20px L, monospace; }';
const page = (css, body) => `<!doctype html><style>${css}</style>${body}`;
const E = "String.fromCharCode(233, 233, 233, 233, 233)";
const text = (id, to) => `document.getElementById('${id}').textContent = ${to};`;
const style = (css) => `var e = document.createElement('style'); e.textContent = ${JSON.stringify(css)}; document.head.appendChild(e);`;

// Only an e with an acute accent needs this face.
const ACCENT = face('L', '/a.ttf', 'unicode-range: U+E9;');

const DRAWN = face('L', '/a.ttf', 'unicode-range: U+61;') + face('L', '/latin.ttf', 'unicode-range: U+2022;') + 'input { font-family: L; }';

const CASES = [
  ['text a script adds asks for its subset',
    page(face('L', '/latin.ttf', 'unicode-range: U+0-7F;') + face('L', '/accents.ttf', 'unicode-range: U+80-FF;') + face('L', '/greek.ttf', 'unicode-range: U+370-3FF;') + SPAN, '<span id=a>XXXXX</span>'),
    [text('a', E)]],
  ['a rule in a style a script adds', page('', '<span id=a>XXXXX</span>'), [style(face('L', '/a.ttf') + SPAN)]],
  ['a data font in a style a script adds', page('', '<span id=a>XXXXX</span>'), [style(face('L', 'data:font/ttf;base64,AHEM') + SPAN)]],
  ['insertRule', page(SPAN, '<span id=a>XXXXX</span>'), [`document.styleSheets[0].insertRule(${JSON.stringify(face('L', '/a.ttf'))}, 0);`]],
  ['adoptedStyleSheets', page(SPAN, '<span id=a>XXXXX</span>'),
    [`var s = new CSSStyleSheet(); s.replaceSync(${JSON.stringify(face('L', '/a.ttf'))}); document.adoptedStyleSheets = [s];`]],
  ['hidden text asks for nothing until it shows', page(face('L', '/a.ttf', 'unicode-range: U+E9;') + SPAN, '<div id=d style="display:none"><span id=a>XXXXX</span></div>'),
    [text('a', E), "document.getElementById('d').style.display = 'block';"]],
  ['text hidden from the start asks for nothing', page(face('L', '/a.ttf') + SPAN, '<div style="display:none"><span id=a>XXXXX</span></div>'), []],
  ['a family a script names', page(face('M', '/a.ttf') + SPAN, '<span id=a>XXXXX</span>'), ["document.getElementById('a').style.fontFamily = 'M, monospace';"]],
  ['a face that failed is not asked for again', page('', '<span id=a>XXXXX</span>'),
    [style(face('L', '/missing.ttf') + SPAN), text('a', "'XXXXXX'"), text('a', "'XXXXX'"), style('i { color: red }')]],
  ['the family after one that failed', page('', '<span id=a>XXXXX</span>'),
    [style(face('L', '/missing.ttf') + face('M', '/a.ttf') + 'span { font: 20px/20px L, M, monospace; }')]],
  ['the family after a file that is no font', page('', '<span id=a>XXXXX</span>'),
    [style(face('L', '/nofont.ttf') + face('M', '/a.ttf') + 'span { font: 20px/20px L, M, monospace; }')]],
  ['the family after a file that is no font, at the load', page(face('L', '/nofont.ttf') + face('M', '/a.ttf') + 'span { font: 20px/20px L, M, monospace; }',
    '<span id=a>XXXXX</span>'), []],
  ['the family after a subset that failed', page(face('L', '/latin.ttf', 'unicode-range: U+0-7F;') + face('L', '/missing.ttf', 'unicode-range: U+80-FF;') +
    face('M', '/a.ttf', 'unicode-range: U+80-FF;') + 'span { font: 20px/20px L, M, monospace; }', '<span id=a>XXXXX</span>'), [text('a', E)]],
  ['one file for two weights', page('', '<span id=a>XXXXX</span> <span id=b style="font-weight: 700">XXXXX</span>'),
    [style(face('L', '/a.ttf', 'font-weight: 400;') + face('L', '/a.ttf', 'font-weight: 700;') + SPAN)]],
  ['one file for two weights, the second needed later', page('', '<span id=a>XXXXX</span>'),
    [style(face('L', '/a.ttf', 'font-weight: 400;') + face('L', '/a.ttf', 'font-weight: 700;') + SPAN), "document.getElementById('a').style.fontWeight = '700';"]],
  ['one file for two weights at the load', page(face('L', '/a.ttf', 'font-weight: 400;') + face('L', '/a.ttf', 'font-weight: 700;') + SPAN,
    '<span id=a>XXXXX</span> <span id=b style="font-weight: 700">XXXXX</span>'), []],
  ['only the weight the text has', page('', '<span id=a>XXXXX</span>'),
    [style(face('L', '/regular.ttf', 'font-weight: 400;') + face('L', '/bold.ttf', 'font-weight: 700;') + SPAN)]],
  ['generated content', page('', '<p>x</p>'), [style(ACCENT + "p::before { content: '\\E9'; font-family: L; }")]],
  ['a list marker', page('', '<ul><li>x</ul>'), [style(ACCENT + "li { font-family: L; list-style-type: '\\E9'; }")]],
  ['a placeholder', page('', '<input placeholder="&eacute;">'), [style(ACCENT + 'input { font-family: L; }')]],
  ['a placeholder behind a value', page('', '<input value="x" placeholder="&eacute;">'), [style(ACCENT + 'input { font-family: L; }')]],
  ['a text area', page('', '<textarea>&eacute;</textarea>'), [style(ACCENT + 'textarea { font-family: L; }')]],
  ['a button', page('', '<input type=button value="&eacute;">'), [style(ACCENT + 'input { font-family: L; }')]],
  ['the option a select shows', page('', '<select><option>&eacute;<option>x</select>'), [style(ACCENT + 'select { font-family: L; }')]],
  ['another option of a select', page('', '<select><option>x<option>&eacute;</select>'), [style(ACCENT + 'select { font-family: L; }')]],
  ['a control asks for the font of what it draws', page('', '<input type=password value="a">'), [style(DRAWN)]],
  ['a control asks for the font of what it draws, typed', page('', '<input id=i type=password>'),
    [style(DRAWN), "document.getElementById('i').focus();", 'TYPE a']],
  ['text in an inline svg', page('', '<svg width=50 height=50><text y=20>&eacute;</text></svg>'), [style(ACCENT + 'text { font-family: L; }')]],
  ['a family after one that has the text', page('', '<span id=a>XXXXX</span>'), [style(face('L', '/a.ttf') + 'span { font: 20px/20px monospace, L; }')]],
];

let requests = [];
let html = '';
const server = createServer((req, res) => {
  const path = new URL(req.url, 'http://x').pathname;
  if (path === '/') { res.writeHead(200, { 'content-type': 'text/html' }); res.end(html); return; }
  if (!path.endsWith('.ttf')) { res.writeHead(404); res.end(); return; }
  requests.push(path);
  if (path.startsWith('/missing')) { res.writeHead(404); res.end(); return; }
  if (path === '/nofont.ttf') { res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' }); res.end('<!doctype html><p>No such page'); return; }
  setTimeout(() => { res.writeHead(200, { 'content-type': 'font/ttf', 'cache-control': 'no-store' }); res.end(path === '/var.ttf' ? VAR : AHEM); }, path.startsWith('/slow') ? 300 : 0);
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const base = 'http://127.0.0.1:' + server.address().port;
const browser = await chromium.launch({ ...getDeterministicLaunchOptions(), headless: true });
const out = { chrome: browser.version(), cases: [] };
const read = async (p) => {
  await p.waitForTimeout(400);
  const ahem = await p.evaluate(() => [...document.querySelectorAll('span[id]')].filter((n) => n.offsetWidth === 20 * n.textContent.length).map((n) => n.id).join());
  return { ahem, requests: [...requests].sort().join(' ') };
};
for (const [name, source, steps] of CASES) {
  const fill = (s) => s.replace('AHEM', AHEM.toString('base64'));
  requests = [];
  html = fill(source);
  const p = await browser.newPage();
  await p.goto(base + '/');
  const chrome = [await read(p)];
  for (const step of steps) {
    if (step.startsWith('TYPE ')) await p.keyboard.type(step.slice(5)); else await p.evaluate(fill(step));
    chrome.push(await read(p));
  }
  console.log(name, JSON.stringify(chrome));
  out.cases.push({ name, html: source, steps, chrome });
  await p.close();
}

// A variable font with a rule per weight, as font services serve it: the width of a `w` run, whose
// glyph follows the weight axis.
requests = [];
html = page(face('V', '/var.ttf', 'font-weight: 400;') + face('V', '/var.ttf', 'font-weight: 700;') + 'span { font: 20px/20px V, monospace; }',
  '<span id=a>wwwww</span> <span id=b style="font-weight: 700">wwwww</span>');
const v = await browser.newPage();
await v.goto(base + '/');
await v.waitForTimeout(400);
out.weights = {
  html,
  widths: await v.evaluate(() => ['a', 'b'].map((id) => +document.getElementById(id).getBoundingClientRect().width.toFixed(2))),
  requests: requests.join(' '),
};
console.log(out.weights);
await v.close();

// document.fonts while a late font loads. Recorded only: the engine's set is a stand-in that never loads.
html = page('', '<span id=a>XXXXX</span>');
const p = await browser.newPage();
await p.goto(base + '/');
await p.waitForTimeout(300);
out.set = await p.evaluate(async (css) => {
  const log = [];
  const f = document.fonts;
  const say = (what) => log.push(`${what}: ${f.status} ${f.size} ${[...f].map((x) => x.status).join()}`);
  for (const type of ['loading', 'loadingdone', 'loadingerror']) f.addEventListener(type, (e) => say(`${type} (${e.fontfaces.length})`));
  const before = f.ready;
  say('before');
  const e = document.createElement('style');
  e.textContent = css;
  document.head.appendChild(e);
  say('style added');
  document.getElementById('a').offsetWidth;
  say('after a layout');
  const during = f.ready;
  log.push('ready is the same promise: ' + (before === during));
  await before.then(() => say('the old ready'));
  await during.then(() => say('the new ready'));
  await new Promise((r) => setTimeout(r, 500));
  say('end');
  return log;
}, face('L', '/slow.ttf') + SPAN);
console.log(out.set);
await browser.close();
server.close();
if (process.argv.includes('--write')) writeFileSync(new URL('./late_fonts_cases.json', import.meta.url), JSON.stringify(out, null, 1) + '\n');
