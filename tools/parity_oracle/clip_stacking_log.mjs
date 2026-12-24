// Chrome's stacking inside boxes that clip but are no stacking context: for each page the element at (50, 50)
// and whether the pixel there is red. PARITY_CHROME_PATH=... node clip_stacking_log.mjs > clip_stacking_cases.json
import {chromium} from 'playwright';
const B='position:absolute;left:0;top:0;width:100px;height:100px;';
const wrap=(clip,inner,after='')=>`<!doctype html><style>#text,#t{background:#f00}#pic,#over,#n,#f{background:#00f}</style><body style="margin:0"><div id=box style="position:relative;width:100px;height:100px;${clip}">${inner}</div>${after}`;
const hero=`<div id=copy style="position:relative"><div id=text style="position:relative;z-index:2;height:100px"></div></div><div id=pic style="${B}"></div>`;
const c=[];const add=(name,html)=>c.push({name,html});
for (const k of ['','overflow:clip','overflow:hidden','overflow:auto','overflow-x:hidden','clip:rect(0,100px,100px,0);position:absolute','clip-path:inset(0)','overflow:hidden;z-index:0']) add('hero '+(k||'visible'),wrap(k,hero));
add('static clip box',`<!doctype html><style>#text,#t{background:#f00}#pic,#over,#n,#f{background:#00f}</style><body style="margin:0"><div id=box style="overflow:hidden;width:100px;height:100px">${hero.replace('id=pic style="position:absolute;left:0;top:0;','id=pic style="position:relative;margin-top:-100px;')}</div>`);
add('nested clips',wrap('overflow:hidden',`<div id=in style="overflow:hidden;height:100px"><div id=t style="position:relative;z-index:2;height:100px"></div></div><div id=pic style="${B}"></div>`));
add('out of the clip box',wrap('overflow:hidden',`<div id=t style="${B}z-index:2"></div>`,`<div id=over style="${B}z-index:1"></div>`));
add('out of the clip box, lower',wrap('overflow:hidden',`<div id=t style="${B}z-index:1"></div>`,`<div id=over style="${B}z-index:2"></div>`));
add('opacity inside',wrap('overflow:hidden',`<div id=p style="position:static"><div id=t style="opacity:.9;height:100px"></div></div><div id=n style="margin-top:-100px;height:100px"></div>`));
add('negative inside',wrap('overflow:hidden',`<div id=p style="height:100px"><div id=t style="${B}z-index:-1"></div></div>`));
add('negative inside a tinted parent',wrap('overflow:hidden',`<div id=p style="position:relative;height:100px;background:red"><div id=t style="${B}z-index:-1"></div></div>`));
add('float',wrap('overflow:hidden',`<div id=p><div id=t style="position:relative;z-index:1;height:100px"></div></div><div id=f style="float:left;margin-top:-100px;width:100px;height:100px"></div>`));
// `scroll`: #box is scrolled there before the page is read.
const page=(inner)=>`<!doctype html><style>#text,#t{background:#f00}#pic,#over,#n,#f{background:#00f}</style><body style="margin:0">${inner}`;
const held=(clip,inner,after='')=>page(`<div id=cb style="position:relative;width:100px;height:100px"><div id=box style="width:100px;${clip}">${inner}</div>${after}</div>`);
add('an absolute box past a static clip',held('height:40px;overflow:hidden',`<div id=t style="${B}"></div>`));
add('an absolute box past a static clip, against one outside',held('height:40px;overflow:hidden',`<div id=t style="${B}z-index:2"></div>`,`<div id=over style="${B}z-index:1"></div>`));
add('an absolute box past a scrolled static clip',held('height:100px;overflow:auto',`<div style="height:300px"><div id=t style="position:absolute;left:0;top:25px;width:100px;height:50px"></div></div>`)); c.at(-1).scroll=125;
add('scrolled',wrap('overflow:auto',`<div style="height:300px"><div id=t style="position:absolute;left:0;top:150px;width:100px;height:50px;z-index:2"></div><div id=n style="position:relative;height:300px"></div></div>`)); c.at(-1).scroll=125;
add("negative against the clip box's own background",wrap('overflow:hidden;background:#00f',`<div id=t style="${B}z-index:-1"></div>`));
// A drop-down: an absolute box that a static clipping box does not contain keeps its positioned rows.
const row=(style,inner='')=>`<div id=t style="height:70px;${style}">${inner}</div>`;
const menu=(inner,style='')=>`<div id=pic style="position:absolute;left:0;top:30px;width:100px;height:70px;${style}">${inner}</div>`;
const bar=(inner,clip='overflow:hidden')=>page(`<div id=box style="width:100px;height:30px;${clip}">${inner}</div>`);
const rel='position:relative';
add('drop-down, relative row',bar(menu(row(rel))));
add('drop-down, relative row, overflow: clip',bar(menu(row(rel)),'overflow:clip'));
add('drop-down, sticky row',bar(menu(row('position:sticky;top:0'))));
add('drop-down, z-index row',bar(menu(row(rel+';z-index:2'))));
add('drop-down, opacity row',bar(menu(row('opacity:.99'))));
add('drop-down, absolute row',bar(menu(row('position:absolute;left:0;top:0;width:100px'))));
add('drop-down, fixed row',bar(menu(row('position:fixed;left:0;top:30px;width:100px'))));
add('drop-down, clipping relative row',bar(menu(`<div style="${rel};overflow:hidden;height:70px">${row(rel)}</div>`)));
add('drop-down, relative row two boxes down',bar(menu(`<div><div style="${rel}">${row(rel)}</div></div>`)));
add('drop-down in a drop-down, relative row',bar(menu(`<div style="position:absolute;left:0;top:0;width:100px">${row(rel)}</div>`)));
add('drop-down, relative row, faded clipping box',bar(menu(row(rel)),'overflow:hidden;opacity:.99'));
add('drop-down, relative row, clipping box that contains it',bar(menu(row(rel)),'overflow:hidden;'+rel));
add('drop-down, z-index row, clipping box that contains it',bar(menu(row(rel+';z-index:2')),'overflow:hidden;'+rel));
add('drop-down, relative row, relative box in the clipping box',bar(`<div style="${rel}">${menu(row(rel))}</div>`));
const two=(outer,mid)=>page(`<div style="overflow:hidden;width:100px;height:${outer}px"><div style="${mid}"><div id=box style="overflow:hidden;width:100px;height:30px">${menu(row(rel))}</div></div></div>`);
add('drop-down, relative row, two static clipping boxes',two(30,''));
add('drop-down, relative row, contained between two clipping boxes, outside the outer',two(40,rel));
add('drop-down, relative row, contained between two clipping boxes, inside the outer',two(100,rel));
add('drop-down, relative row, scrolled bar',bar(menu(row(rel))+'<div style="height:300px"></div>')); c.at(-1).scroll=125;
add('sticky in an absolute box past a scrolled clip',page('<div id=box style="overflow:hidden;width:100px;height:100px"><div style="position:absolute;height:400px"><div id=t style="position:sticky;top:0;width:100px;height:100px"></div></div><div id=n style="height:1000px"></div></div>')); c.at(-1).scroll=125;
add('drop-down, relative row, over later content',page(`<div id=box style="overflow:hidden;width:100px;height:30px">${menu(row(rel))}</div><div id=n style="height:100px"></div>`));
const b=await chromium.launch({executablePath:process.env.PARITY_CHROME_PATH}); const p=await b.newPage({viewport:{width:400,height:300}});
for(const x of c){await p.setContent(x.html); if(x.scroll) await p.evaluate(y=>{document.getElementById('box').scrollTop=y;},x.scroll); x.hit=await p.evaluate(()=>{const e=document.elementFromPoint(50,50);return e.id||e.localName;});
  const png='data:image/png;base64,'+(await p.screenshot()).toString('base64');
  x.red=await p.evaluate(async u=>{const i=new Image();i.src=u;await i.decode();const c=document.createElement('canvas');c.width=400;c.height=300;const g=c.getContext('2d');g.drawImage(i,0,0);const d=g.getImageData(50,50,1,1).data;return d[0]>200&&d[1]<50&&d[2]<50;},png);}
console.log(JSON.stringify({chrome:b.version(),cases:c},null,1)); await b.close();
