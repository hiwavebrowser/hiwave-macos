import puppeteer from "puppeteer-core";
import http from "http";
import zlib from "zlib";
function png(w,h){ // solid grey RGB
  const crcT=[];for(let n=0;n<256;n++){let c=n;for(let k=0;k<8;k++)c=c&1?0xedb88320^(c>>>1):c>>>1;crcT[n]=c>>>0}
  const crc=b=>{let c=0xffffffff;for(const x of b)c=crcT[(c^x)&255]^(c>>>8);return (c^0xffffffff)>>>0};
  const chunk=(t,d)=>{const l=Buffer.alloc(4);l.writeUInt32BE(d.length);const td=Buffer.concat([Buffer.from(t),d]);const c=Buffer.alloc(4);c.writeUInt32BE(crc(td));return Buffer.concat([l,td,c])};
  const ih=Buffer.alloc(13);ih.writeUInt32BE(w,0);ih.writeUInt32BE(h,4);ih[8]=8;ih[9]=2;
  const raw=Buffer.alloc((w*3+1)*h,128);for(let y=0;y<h;y++)raw[y*(w*3+1)]=0;
  return Buffer.concat([Buffer.from([137,80,78,71,13,10,26,10]),chunk("IHDR",ih),chunk("IDAT",zlib.deflateSync(raw)),chunk("IEND",Buffer.alloc(0))]);
}
const srv = http.createServer((q,s)=>{ if(q.url==="/"){s.setHeader("content-type","text/html");s.end("<!doctype html><title>t</title><body style='margin:0'>")} else if(q.url==="/p.png"){s.setHeader("content-type","image/png");s.end(png(40,30))} else {s.statusCode=404;s.end()} }).listen(0);
const port=srv.address().port;
const b = await puppeteer.launch({ executablePath: process.env.CHROME_148, args: ["--no-sandbox","--disable-gpu"] });
const p = await b.newPage(); await p.setViewport({width:800,height:600}); await p.goto("http://127.0.0.1:"+port+"/");
const cases = {
 inProto: "String('poster' in HTMLVideoElement.prototype)",
 inElementProto: "String(Object.getOwnPropertyNames(HTMLVideoElement.prototype).includes('poster'))",
 defaultEmpty: "JSON.stringify(document.createElement('video').poster)",
 setProp: "(function(){var v=document.createElement('video');v.poster='/p.png';return v.getAttribute('poster')+'|'+v.poster})()",
 setAttrRel: "(function(){var v=document.createElement('video');v.setAttribute('poster','p.png');return v.poster})()",
 setAttrAbs: "(function(){var v=document.createElement('video');v.setAttribute('poster','http://x.test/a b.png');return v.poster})()",
 setAttrEmpty: "(function(){var v=document.createElement('video');v.setAttribute('poster','');return JSON.stringify(v.poster)})()",
 setNull: "(function(){var v=document.createElement('video');v.poster=null;return v.getAttribute('poster')+'|'+v.poster})()",
 removeAttr: "(function(){var v=document.createElement('video');v.poster='/p.png';v.removeAttribute('poster');return JSON.stringify(v.poster)})()",
 descriptor: "(function(){var d=Object.getOwnPropertyDescriptor(HTMLVideoElement.prototype,'poster');return typeof d.get+typeof d.set+d.enumerable+d.configurable})()",
 audioHas: "String('poster' in HTMLAudioElement.prototype)",
 noPosterW268: "(function(){var v=document.createElement('video');v.style.width='268px';document.body.appendChild(v);var h=v.clientHeight;v.remove();return h})()",
 noPosterDefault: "(function(){var v=document.createElement('video');document.body.appendChild(v);var r=v.clientWidth+'x'+v.clientHeight;v.remove();return r})()",
};
const out = {};
for (const [k,src] of Object.entries(cases)) { try { out[k]=String(await p.evaluate(src)); } catch(e){ out[k]="THREW "+e.message.slice(0,60);} }
// sized with a loaded poster
out.posterW268 = await p.evaluate(() => new Promise(res => { const v=document.createElement('video'); v.style.width='268px'; v.poster='/p.png'; document.body.appendChild(v); setTimeout(()=>res(v.clientWidth+'x'+v.clientHeight),1500); }));
out.posterNoSize = await p.evaluate(() => new Promise(res => { const v=document.createElement('video'); v.poster='/p.png'; document.body.appendChild(v); setTimeout(()=>res(v.clientWidth+'x'+v.clientHeight+'|'+v.videoWidth+'x'+v.videoHeight),1500); }));
out.posterHeightOnly = await p.evaluate(() => new Promise(res => { const v=document.createElement('video'); v.style.height='60px'; v.poster='/p.png'; document.body.appendChild(v); setTimeout(()=>res(v.clientWidth+'x'+v.clientHeight),1500); }));
out.posterBrokenW268 = await p.evaluate(() => new Promise(res => { const v=document.createElement('video'); v.style.width='268px'; v.poster='/missing.png'; document.body.appendChild(v); setTimeout(()=>res(v.clientWidth+'x'+v.clientHeight),1500); }));
const rows = Object.keys(out).map(k=>({name:k,src:cases[k]||k,value:out[k]}));
console.log(JSON.stringify({chrome: await b.version(), cases: rows}, null, 1));
await b.close(); srv.close();
