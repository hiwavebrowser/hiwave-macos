// Runs in page_matching.html: which faces document.fonts.load() answers with for every family of the page and
// every asked weight, style and width; for texts in and out of a face's unicode-range; for faces made by script;
// and which shorthands check() takes. The answers go to window.fontMatching, and window.fontDone is set.
(async function () {
  var all = Array.from(document.fonts);
  // A face's place in its family, by the order of the set (the order declared).
  function place(face) { return all.filter(function (f) { return f.family === face.family; }).indexOf(face); }
  function answer(font, text) {
    return document.fonts.load(font, text).then(
      function (faces) { return faces.map(place).sort().join(','); },
      function (e) { return 'threw ' + e.name; });
  }
  var out = { matching: {}, texts: {}, script: {}, shorthand: {} };
  var families = [], seen = {};
  all.forEach(function (f) { if (!seen[f.family] && f.family !== 'U1') { seen[f.family] = true; families.push(f.family); } });
  var weights = [100, 200, 300, 350, 400, 450, 500, 550, 600, 700, 800, 900], asked = [];
  families.forEach(function (family) {
    ['normal', 'italic'].forEach(function (style) {
      ['normal', 'condensed', 'expanded'].forEach(function (stretch) {
        weights.forEach(function (weight) {
          var font = style + ' ' + weight + ' ' + stretch + ' 20px ' + family;
          asked.push(answer(font).then(function (got) { out.matching[font] = got; }));
        });
      });
    });
  });
  await Promise.all(asked);
  var texts = [['latin', 'a'], ['other', '\u00e9'], ['both', 'a\u00e9'], ['default', undefined], ['empty', '']];
  for (var i = 0; i < texts.length; i++) out.texts[texts[i][0]] = await answer('20px U1', texts[i][1]);
  out.texts['two families'] = (await document.fonts.load('20px W4, U1', 'a')).map(function (f) { return f.family + place(f); }).join(',');
  // Faces made by script.
  var made = new FontFace('Made', 'url(/ahem.ttf?made)');
  out.script['not added: load'] = await answer('20px Made');
  out.script['not added: check'] = String(document.fonts.check('20px Made'));
  document.fonts.add(made);
  out.script['added: size grew'] = String(document.fonts.size === all.length + 1);
  out.script['added: check before'] = String(document.fonts.check('20px Made'));
  var got = await document.fonts.load('20px Made');
  out.script['added: load'] = got.length + ' ' + (got[0] === made) + ' ' + made.status;
  out.script['added: check after'] = String(document.fonts.check('20px Made'));
  var bold = new FontFace('Made', 'url(/ahem.ttf?made-bold)', { weight: '700' });
  document.fonts.add(bold);
  var gotBold = await document.fonts.load('bold 20px Made');
  out.script['added: the bold one of two'] = gotBold.length + ' ' + (gotBold[0] === bold) + ' ' + bold.status;
  var both = new FontFace('W4', 'url(/ahem.ttf?made-w4)', { weight: '200' });
  document.fonts.add(both);
  var gotBoth = await document.fonts.load('200 20px W4');
  out.script['added to a family of a rule'] = gotBoth.length + ' ' + gotBoth.map(function (f) { return f === both ? 'script' : 'rule'; }).join(',');
  document.fonts.delete(made);
  out.script['deleted: load'] = String((await document.fonts.load('20px Made')).length);
  // Shorthands.
  ['caption', 'icon', 'menu', 'message-box', 'small-caption', 'status-bar', 'larger Nofamily', 'smaller Nofamily', 'medium Nofamily',
   '20px', 'Nofamily', 'bogus', '', '20px Nofamily', 'bold', 'inherit', '20px/30px Nofamily', 'italic small-caps 20px Nofamily'].forEach(function (font) {
    try { out.shorthand[font] = String(document.fonts.check(font)); } catch (e) { out.shorthand[font] = 'threw ' + e.name; }
  });
  window.fontMatching = out;
  window.fontDone = true;
})();
