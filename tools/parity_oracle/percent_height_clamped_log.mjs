// Chrome's height for a child with a percentage height when the parent's own height is moved by min-height or max-height.
// PARITY_CHROME_PATH=... node percent_height_clamped_log.mjs > percent_height_clamped_cases.json
import { chromium } from 'playwright';
const kid = (h = '100%') => `<div id=k style="height:${h}"></div>`, cases = [];
const add = (name, body) => cases.push({ name, html: `<!doctype html><style>*{box-sizing:border-box}body{margin:0}</style>${body}` });
const P = {
  'min above': 'height:200px;min-height:300px', 'min below': 'height:200px;min-height:100px', 'max below': 'height:200px;max-height:150px',
  'min over max': 'height:200px;min-height:180px;max-height:120px', 'calc and vh': 'height:calc(100vh - 180px);min-height:690px;max-height:1200px',
  'max in vh': 'height:900px;max-height:50vh', 'padding, border-box': 'height:200px;min-height:300px;padding:10px 0;border-top:5px solid',
  'padding, content-box': 'box-sizing:content-box;height:200px;min-height:300px;padding:10px 0', 'auto height': 'min-height:300px',
  'auto height, max': 'max-height:50px', 'percent min of auto': 'height:200px;min-height:50%',
};
for (const [n, s] of Object.entries(P)) {
  add(`block: ${n}`, `<div style="${s}">${kid()}</div>`);
  add(`column item: ${n}`, `<div style="display:flex;flex-direction:column"><div style="${s}">${kid()}</div></div>`);
  add(`row item: ${n}`, `<div style="display:flex;align-items:flex-start"><div style="width:100px;${s}">${kid()}</div></div>`);
  add(`abspos: ${n}`, `<div style="position:absolute;width:100px;${s}">${kid()}</div>`);
  add(`inline-block: ${n}`, `<div style="display:inline-block;width:100px;${s}">${kid()}</div>`);
}
add('half', `<div style="height:200px;min-height:300px">${kid('50%')}</div>`);
add('two deep', `<div style="height:200px;min-height:300px"><div style="height:100%">${kid('50%')}</div></div>`);
add('clamped percentage', `<div style="height:400px"><div style="height:25%;min-height:50%">${kid()}</div></div>`);
add('calc child', `<div style="height:200px;min-height:300px">${kid('calc(100% - 20px)')}</div>`);
add('grid container', `<div style="display:grid;height:200px;min-height:300px">${kid()}</div>`);
add('flex container', `<div style="display:flex;height:200px;min-height:300px">${kid()}</div>`);
add('image', `<div style="height:200px;min-height:300px"><img id=k style="height:100%;width:50px" src="data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='40' height='20'/>"></div>`);
const b = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH }), p = await b.newPage({ viewport: { width: 1280, height: 800 } });
for (const c of cases) { await p.setContent(c.html); c.expect = await p.evaluate(() => { const k = document.getElementById('k'); return [k, k.parentNode].map((e) => Math.round(e.getBoundingClientRect().height)); }); }
console.log(JSON.stringify({ chrome: b.version(), cases }, null, 1)); await b.close();
