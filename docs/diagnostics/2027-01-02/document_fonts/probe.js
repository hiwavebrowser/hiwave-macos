// Runs in the page. Writes what document.fonts answers, case by case, to window.fontLog; window.fontDone when over.
(async function () {
  var log = []; window.fontLog = log;
  var fonts = document.fonts;
  function face(f) { return f.family + '/' + f.style + '/' + f.weight + '/' + f.unicodeRange + '/' + f.status; }
  function faces(list) { return '[' + Array.prototype.map.call(list, face).join(', ') + ']'; }
  function all() { return faces(Array.from(fonts)); }
  function pause(ms) { return new Promise(function (r) { setTimeout(r, ms); }); }
  ['loading', 'loadingdone', 'loadingerror'].forEach(function (t) {
    fonts.addEventListener(t, function (e) { log.push('  event ' + t + ' ' + faces(e.fontfaces) + ' set=' + fonts.status); });
  });
  function check(label, font, text) {
    try { log.push('check ' + label + ': ' + (text === undefined ? fonts.check(font) : fonts.check(font, text))); }
    catch (e) { log.push('check ' + label + ': threw ' + e.name); }
  }
  async function load(label, font, text) {
    try {
      var p = text === undefined ? fonts.load(font) : fonts.load(font, text);
      log.push('load ' + label + ': called, set=' + fonts.status);
      var got = await p;
      log.push('load ' + label + ': resolved ' + faces(got) + ' set=' + fonts.status);
    } catch (e) { log.push('load ' + label + ': rejected ' + e.name + ' set=' + fonts.status); }
    await fonts.ready; await pause(30);
  }
  // The rules come in a sheet that script adds: nothing is fetched for a family no text uses (a sheet the
  // page starts with has its families fetched at the load by the engine, which Chrome does not do).
  log.push('no sheet: size=' + fonts.size + ' set=' + fonts.status);
  var sheet = document.createElement('style');
  sheet.textContent = [
    '@font-face { font-family: "Web A"; src: url(/ahem.ttf); }',
    '@font-face { font-family: Second; src: url(/missing.ttf), url(/ahem.ttf?second); }',
    '@font-face { font-family: Broken; src: url(/missing2.ttf); }',
    '@font-face { font-family: Ranged; src: url(/ahem.ttf?ranged); unicode-range: U+41-5A; }',
    '@font-face { font-family: Twin; src: url(/ahem.ttf?twin400); font-weight: 400; }',
    '@font-face { font-family: Twin; src: url(/ahem.ttf?twin700); font-weight: 700; }'
  ].join('\n');
  document.head.appendChild(sheet);
  await pause(50);
  log.push('start: size=' + fonts.size + ' set=' + fonts.status + ' ' + all());
  log.push('ready is the set: ' + ((await fonts.ready) === fonts));
  check('web face not loaded', '12px "Web A"');
  check('system family', '12px serif');
  check('family no rule has', '12px "No Such"');
  check('bad shorthand', 'nonsense');
  check('outside the range', '12px Ranged', 'a');
  check('inside the range', '12px Ranged', 'A');
  await load('quoted', '12px "Web A"');
  check('web face loaded', '12px "Web A"');
  await load('unquoted', '12px Web A');
  await load('other case', '12px "web a"');
  await load('bold asked of a regular face', 'bold 12px "Web A"');
  await load('italic asked of a regular face', 'italic 12px "Web A"');
  await load('family no rule has', '12px "No Such"');
  await load('system family', '12px serif');
  await load('first source missing', '12px Second');
  await load('only fails', '12px Broken');
  check('failed face', '12px Broken');
  await load('only fails, again', '12px Broken');
  await load('bad shorthand', 'nonsense');
  await load('no size', 'Web A');
  await load('no text', '12px Ranged', '');
  await load('text outside the range', '12px Ranged', 'a');
  await load('text inside the range', '12px Ranged', 'A');
  await load('two rules, regular', '12px Twin');
  await load('two rules, bold', 'bold 12px Twin');
  await load('a list', '12px "No Such", Twin, "Web A"');
  sheet.remove();
  await pause(50);
  log.push('sheet removed: size=' + fonts.size + ' set=' + fonts.status);
  log.push('end: size=' + fonts.size + ' set=' + fonts.status + ' ' + all());
  window.fontDone = true;
})();
