// Where Chrome's built-in controls are when the page moves the media element: positioned, in a grid, a flex row, a table.
// Every box is a page coordinate; the parts are found by their `pseudo` through the DOM domain, as in media_controls_log.mjs.
//   PARITY_CHROME_PATH=<pinned Chrome for Testing> node tools/parity_oracle/media_controls_placement_log.mjs
import { chromium } from 'playwright';
import { writeFileSync, mkdirSync } from 'fs';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
import { getDeterministicLaunchOptions, getPinnedExecutablePath } from './deterministic.mjs';

const PIN = '148.0.7778.216';
const OUT = join(dirname(fileURLToPath(import.meta.url)), '../../docs/diagnostics/2026-12-24/media_controls_placement_cft148.json');
const v = (style = '') => `<video id=m controls style="${style}"></video>`;
const inside = (style, child) => `<div style="${style}">${child}</div>`;
const holder = 'position:relative;margin:50px 0 0 40px;width:480px;height:270px';
const CASES = {
  'absolute, left and top': v('position:absolute;left:20px;top:30px;width:640px;height:360px'),
  'absolute, right and bottom': inside(holder, v('position:absolute;right:10px;bottom:15px')),
  'absolute, filling its holder': inside(holder, v('position:absolute;left:0;top:0;width:100%;height:100%')),
  'absolute, no inset': '<p style="margin:0;height:40px"></p>' + inside('padding-left:25px', v('position:absolute')),
  'absolute, in an absolute box': inside('position:absolute;left:100px;top:60px;width:400px;height:300px', v('position:absolute;left:10px;top:20px')),
  'in flow, in an absolute box': inside('position:absolute;right:30px;top:60px;width:400px;height:300px', v()),
  'fixed': v('position:fixed;right:20px;bottom:10px'),
  'relative': v('position:relative;left:35px;top:45px'),
  'float': v('float:right;margin:12px'),
  'border and padding, absolute': v('position:absolute;left:20px;top:30px;border:5px solid;padding:7px'),
  'grid, centred': inside('display:grid;place-items:center;width:600px;height:400px', v()),
  'grid, at the end': inside('display:grid;justify-items:end;align-items:end;width:600px;height:400px', v()),
  'grid, centred by itself': inside('display:grid;grid-template-columns:100px 500px;height:400px', '<i></i>' + v('justify-self:center;align-self:center')),
  'flex, centred': inside('display:flex;justify-content:center;align-items:center;width:600px;height:400px', v()),
  'flex, centred, absolute without insets': inside('display:flex;justify-content:center;align-items:center;width:600px;height:400px', v('position:absolute')),
  'flex, grown': inside('display:flex;width:600px', '<i style="flex:none;width:50px"></i>' + v('flex:1;height:260px')),
  'flex, stretched across': inside('display:flex;flex-direction:column;width:500px', '<i style="height:20px"></i>' + v('aspect-ratio:2')),
  'flex, stretched down': inside('display:flex;height:220px', '<i style="width:20px"></i>' + v('width:400px')),
  'flex, nested': inside('display:flex;width:700px', inside('flex:1', inside('display:flex;height:320px', inside('flex:1;display:flex', v('width:400px'))))),
  'table cell, middle': '<table style="border-spacing:0"><tr><td style="height:300px;width:500px;padding:0;text-align:right;vertical-align:middle">' + v('display:block;margin-left:30px') + '</td></tr></table>',
  'audio, absolute': '<audio id=m controls style="position:absolute;left:50px;top:70px"></audio>',
};
const browser = await chromium.launch({ ...getDeterministicLaunchOptions(), headless: true, executablePath: getPinnedExecutablePath({ required: true }) });
if (browser.version() !== PIN) throw new Error(`expected ${PIN}, got ${browser.version()}`);
const cases = {};
for (const [label, markup] of Object.entries(CASES)) {
  const page = await browser.newPage({ viewport: { width: 800, height: 600 }, deviceScaleFactor: 1 });
  await page.setContent(`<!doctype html><style>html,body{margin:0;background:#fff}</style>${markup}`);
  await page.waitForTimeout(400);
  const cdp = await page.context().newCDPSession(page);
  await cdp.send('DOM.enable');
  const { root } = await cdp.send('DOM.getDocument', { depth: -1, pierce: true });
  const attr = (n, name) => { const i = (n.attributes || []).findIndex((a, i) => i % 2 === 0 && a === name); return i < 0 ? null : n.attributes[i + 1]; };
  const box = async (n) => {
    const { model } = await cdp.send('DOM.getBoxModel', { nodeId: n.nodeId }).catch(() => ({ model: null }));
    return model && [model.border[0], model.border[1], model.border[2] - model.border[0], model.border[5] - model.border[1]].map((x) => +x.toFixed(2));
  };
  const find = (n) => (attr(n, 'id') === 'm' ? n : (n.children || []).map(find).find(Boolean));
  const m = find(root), parts = {};
  const walk = async (n) => {
    const b = n.nodeType === 1 && (await box(n));
    if (n.nodeType === 1 && !b) return;
    if (attr(n, 'pseudo') && b[2] > 0) parts[attr(n, 'pseudo')] = b;
    for (const c of n.children || []) await walk(c);
  };
  for (const s of m.shadowRoots || []) await walk(s);
  if (!parts['-webkit-media-controls-play-button']) throw new Error(`no controls: ${label}`);
  cases[label] = { markup, element: await box(m), parts };
  await page.close();
}
await browser.close();
mkdirSync(dirname(OUT), { recursive: true });
writeFileSync(OUT, `{\n "chrome": "${PIN}",\n "cases": {\n` + Object.entries(cases).map(([k, c]) => `  ${JSON.stringify(k)}: ${JSON.stringify(c)}`).join(',\n') + '\n }\n}\n');
for (const [k, c] of Object.entries(cases)) console.log(k.padEnd(32), JSON.stringify(c.element), JSON.stringify(c.parts['-webkit-media-controls-play-button']), Object.keys(c.parts).length);
