// What script reads of a media element straight after it sets `src` or calls `load()`, and a position it
// sets before the metadata. media_new_source_log.mjs runs these in the pinned Chrome and rustkit-engine's
// media_new_source_tests in the engine, after media_mse_rig.js.
window.NEW_SOURCE_CASES = (() => {
  const AV = 'video/mp4; codecs="avc1.42E01E, mp4a.40.2"';
  const FILE = '/color-steps.mp4';
  const names = new Map();
  const blob = (name, ms) => { const url = URL.createObjectURL(ms || new MediaSource()); names.set(url, name); return url; };
  const read = (v) => ({
    at: Math.round(v.currentTime * 10) / 10, rs: v.readyState, ns: v.networkState, duration: String(v.duration === Infinity ? Infinity : +v.duration.toFixed(1)),
    buffered: v.buffered.length, seekable: v.seekable.length, size: [v.videoWidth, v.videoHeight],
    paused: v.paused, ended: v.ended, seeking: v.seeking, rate: v.playbackRate, error: v.error && v.error.code,
    source: names.get(v.currentSrc) || v.currentSrc.replace(location.origin, ''),
  });
  const fill = async (r) => {
    await r.append(0, '/av/init.mp4');
    for (const s of ['seg1', 'seg2', 'seg3']) await r.append(0, `/av/${s}.m4s`);
  };
  // Stopped at 1 s, with a rate of its own.
  const settle = async (v) => {
    v.playbackRate = 1.5;
    v.currentTime = 1;
    for (let i = 0; i < 100 && (v.seeking || v.readyState < 4); i++) await sleep(50);
  };
  const attached = async () => {
    const r = new Rig();
    window.__rig = r;
    await r.open();
    names.set(r.v.src, 'first');
    r.add(AV);
    await fill(r);
    await settle(r.v);
    return r.v;
  };
  // The engine's test player (SilentHost) never ends a file's seek: the engine's test does not compare
  // `before` for the cases that start with this. What a file reads after a seek is not tested there.
  const file = async () => {
    const v = document.createElement('video');
    v.muted = true;
    v.preload = 'auto';
    v.src = FILE;
    document.body.appendChild(v);
    await settle(v);
    return v;
  };
  // `steps` are done in one task; what the element says after each, and later.
  const after = async (v, steps) => {
    const out = { before: read(v) };
    for (const [name, step] of Object.entries(steps)) {
      step(v);
      out[name] = read(v);
    }
    await sleep(300);
    out.later = read(v);
    return out;
  };
  const another = (v) => { v.src = blob('second'); };
  const remove = (v) => v.removeAttribute('src');
  const load = (v) => v.load();
  // A position set before the metadata: where the element starts, and in what order it says so.
  // `length`: the MediaSource's duration, set when it opens; without it, it is endless.
  // `after_init`: a position set when the init segment is in, before script can have heard of its metadata.
  const start = async (set, length = 3, end = false, after_init = null) => {
    const r = new Rig();
    window.__rig = r;
    const v = r.v, open = new Promise((done) => r.ms.addEventListener('sourceopen', done, { once: true }));
    const url = blob('data', r.ms);
    document.body.appendChild(v);
    await set(v, url, open);
    await open;
    const sb = r.add(AV);
    if (length) r.ms.duration = length;
    if (after_init !== null) sb.addEventListener('updateend', () => { v.currentTime = after_init; }, { once: true });
    await fill(r);
    if (end) r.ms.endOfStream();
    await sleep(300);
    const order = r.log.filter((l) => /^v:(emptied|loadstart|loadedmetadata|seeking|seeked|loadeddata|canplay|playing):/.test(l)).map((l) => l.split(':')[1]);
    return { order, at: v.paused ? +v.currentTime.toFixed(2) : v.currentTime > 1.2, seeking: v.seeking, rs: v.readyState, paused: v.paused };
  };
  // A MediaSource with data, under a name.
  const filled = (name) => {
    const r = new Rig();
    r.ms.addEventListener('sourceopen', async () => { r.add(AV); await fill(r); }, { once: true });
    return blob(name, r.ms);
  };
  // What `v` fires, and how the plays that `plays` starts end, from now on.
  const told = (v) => {
    const order = [], on = () => names.get(v.currentSrc) || 'none';
    for (const e of V_EVENTS) if (!/^(timeupdate|progress|suspend|stalled|durationchange|resize|waiting)$/.test(e)) v.addEventListener(e, () => order.push(`${e} of ${on()}`));
    const play = (name) => v.play().then(() => order.push(`${name} plays ${on()}`), (e) => order.push(`${name}: ${e.name}`));
    return { order, play };
  };
  const settled = async (v, order, done) => { for (let i = 0; i < 100 && !order.some(done); i++) await sleep(20); await sleep(100); return { order, source: names.get(v.currentSrc), paused: v.paused }; };
  // Script changes the source again in a listener of an event, with others of the old source still to come.
  const again = async (v, type, first) => {
    const { order, play } = told(v);
    v.addEventListener(type, () => { order.push('another'); v.src = filled('third'); play('p'); }, { once: true });
    first();
    return settled(v, order, (l) => l.startsWith('p '));
  };
  // Loads with no source to load, and a source later. `calls`: what is called in the task of the loads.
  const nothing = async (calls, done) => {
    const v = document.createElement('video');
    v.muted = true;
    document.body.appendChild(v);
    await sleep(100);
    const { order, play } = told(v);
    v.load();
    v.load();
    calls(v, play);
    const at_once = read(v);
    await sleep(200);
    const later = read(v);
    order.push('a source');
    v.src = filled('first');
    return { at_once, later, ...await settled(v, order, done) };
  };
  // A video of a document that is not the page's: what loads there, and when it comes into the page. `make`
  // gives the video with its `src`.
  const elsewhere = async (make) => {
    const v = make(), { order } = told(v), out = {};
    const say = async (name) => { await sleep(300); out[name] = { order: order.splice(0), rs: v.readyState, ns: v.networkState, requests: (await (await fetch('/requests')).json()).length }; };
    await say('there');
    v.src = FILE + '?2';
    await say('another_source');
    v.load();
    await say('a_load');
    document.adoptNode(v);
    await say('adopted');
    document.body.appendChild(v);
    await say('in_the_page');
    return out;
  };
  const MARKUP = `<video muted preload="auto" src="${FILE}?1"></video>`;
  const written = (doc) => { const v = doc.createElement('video'); v.muted = true; v.preload = 'auto'; v.src = FILE + '?1'; return v; };
  const template = (html) => { const t = document.createElement('template'); t.innerHTML = html; return t.content; };
  // The same, put in the page at once.
  const moved = async (v) => {
    const { order } = told(v);
    document.body.appendChild(v);
    await sleep(300);
    return { order, rs: v.readyState, requests: (await (await fetch('/requests')).json()).length };
  };
  // A card made from a template, whose video gets its source before it is put in the page, and is played
  // `wait` ms after that.
  const card = async (wait) => {
    const t = document.createElement('template');
    t.innerHTML = '<div><video muted></video></div>';
    const made = t.content.cloneNode(true), v = made.querySelector('video');
    v.src = filled('first');
    await sleep(200);
    const { order, play } = told(v), there = v.error && v.error.code;
    document.body.append(made);
    if (wait) await sleep(wait);
    play('p');
    return { there, ...await settled(v, order, (l) => l.startsWith('p ')) };
  };
  return {
    a_video_in_a_template: () => elsewhere(() => template(MARKUP).querySelector('video')),
    a_video_made_for_a_template: () => elsewhere(() => written(template('').ownerDocument)),
    a_video_of_createHTMLDocument: () => elsewhere(() => written(document.implementation.createHTMLDocument(''))),
    a_video_in_createHTMLDocument: () => elsewhere(() => { const d = document.implementation.createHTMLDocument(''), v = written(d); d.body.appendChild(v); return v; }),
    a_video_of_DOMParser: () => elsewhere(() => new DOMParser().parseFromString(MARKUP, 'text/html').querySelector('video')),
    a_video_of_a_template_moved: () => moved(template(MARKUP).querySelector('video')),
    a_video_of_createHTMLDocument_moved: () => moved(written(document.implementation.createHTMLDocument(''))),
    a_video_of_a_template_moved_and_played: () => card(0),
    a_video_of_a_template_played_later: () => card(300),
    a_source_taken_back_then_another: async () => {
      const v = document.createElement('video');
      v.muted = true;
      document.body.appendChild(v);
      await sleep(100);
      const { order } = told(v);
      v.src = blob('first');
      v.removeAttribute('src');
      const at_once = read(v);
      await sleep(200);
      const later = read(v);
      order.push('another');
      v.src = filled('second');
      return { at_once, later, ...await settled(v, order, (l) => l.startsWith('canplaythrough')) };
    },
    two_loads_of_nothing: () => nothing(() => {}, (l) => l.startsWith('canplaythrough')),
    two_loads_of_nothing_and_a_play: () => nothing((v, play) => play('p'), (l) => l.startsWith('p ')),
    another_source_when_it_aborts: async () => { const v = await attached(); return again(v, 'abort', () => { v.src = blob('second'); }); },
    another_source_when_it_empties: async () => { const v = await attached(); return again(v, 'emptied', () => { v.src = blob('second'); }); },
    another_source_when_it_pauses: async () => { const v = await attached(); await v.play(); return again(v, 'pause', () => { v.pause(); v.play(); }); },
    another_source_when_it_empties_after_two: async () => { const v = await attached(); return again(v, 'emptied', () => { v.src = blob('second'); v.volume = 0.5; v.src = blob('other'); }); },
    two_sources_before_the_first_is_taken: async () => {
      const v = document.createElement('video');
      v.muted = true;
      document.body.appendChild(v);
      await sleep(100);
      const { order, play } = told(v);
      v.src = blob('first');
      play('p');
      v.src = filled('second');
      play('q');
      return settled(v, order, (l) => l.startsWith('q '));
    },
    two_sources_and_a_play_of_the_first: async () => {
      const v = document.createElement('video');
      v.muted = true;
      document.body.appendChild(v);
      await sleep(100);
      const { order, play } = told(v);
      v.src = blob('first');
      play('p');
      v.src = filled('second');
      return settled(v, order, (l) => l.startsWith('canplaythrough'));
    },
    a_first_source_outside_the_document: async () => after(document.createElement('video'), { another, seek: (v) => { v.currentTime = 1.5; } }),
    another_source: async () => after(await attached(), { another }),
    the_same_source: async () => after(await file(), { again: (v) => { v.src = v.src; } }),
    a_source_by_attribute: async () => after(await attached(), { set: (v) => v.setAttribute('src', blob('second')) }),
    an_empty_source: async () => after(await attached(), { empty: (v) => { v.src = ''; } }),
    the_source_removed: async () => after(await attached(), { remove }),
    the_source_removed_and_a_load: async () => after(await attached(), { remove, load }),
    a_load: async () => after(await file(), { load }),
    a_file_and_a_source: async () => after(await file(), { another }),
    a_source_while_it_seeks: async () => after(await attached(), { seek: (v) => { v.currentTime = 1.5; }, another }),
    a_source_while_it_plays: async () => { const v = await attached(); await v.play(); return after(v, { stop: (x) => { x.currentTime = 1; }, another }); },
    a_source_at_the_end: async () => {
      const v = await attached();
      window.__rig.ms.endOfStream();
      v.currentTime = v.duration;
      await v.play().catch(() => 0);
      for (let i = 0; i < 100 && !v.ended; i++) await sleep(20);
      return after(v, { another });
    },
    the_end_of_the_stream: async () => after(await attached(), { end: () => window.__rig.ms.endOfStream(), seek: (v) => { v.currentTime = v.duration; } }),
    another_duration: async () => after(await attached(), {
      longer: () => { window.__rig.ms.duration = 30; }, shorter: () => { window.__rig.ms.duration = 3.5; },
      seek: (v) => { v.currentTime = 9; }, endless: () => { window.__rig.ms.duration = Infinity; },
    }),
    a_duration_before_the_data: async () => {
      const r = new Rig();
      window.__rig = r;
      await r.open();
      names.set(r.v.src, 'first');
      r.add(AV);
      return after(r.v, { set: () => { r.ms.duration = 30; } });
    },
    a_source_after_an_error: async () => {
      const v = document.createElement('video');
      document.body.appendChild(v);
      v.src = '/none.mp4';
      for (let i = 0; i < 100 && !v.error; i++) await sleep(50);
      return after(v, { another });
    },
    the_first_source: async () => {
      const v = document.createElement('video');
      document.body.appendChild(v);
      await sleep(100);
      return after(v, { another });
    },
    a_load_of_nothing: async () => {
      const v = document.createElement('video');
      document.body.appendChild(v);
      await sleep(100);
      return after(v, { load });
    },
    a_position_after_the_source: async () => after(await attached(), { another, seek: (v) => { v.currentTime = 1.5; } }),
    start_set_with_the_source: () => start((v, url) => { v.src = url; v.currentTime = 1.5; }),
    start_set_when_open: () => start(async (v, url, open) => { v.src = url; await open; v.currentTime = 1.5; }),
    start_set_with_the_source_and_play: () => start((v, url) => { v.src = url; v.currentTime = 1.5; v.play(); }),
    start_set_with_another_source: () => start(async (v, url) => { v.src = blob('empty'); await sleep(100); v.src = url; v.currentTime = 1.5; v.play(); }),
    start_set_before_another_source: () => start(async (v, url) => { v.src = blob('empty'); await sleep(100); v.currentTime = 1.5; v.src = url; }),
    start_set_past_the_end: () => start((v, url) => { v.src = url; v.currentTime = 60; }, 3, true),
    start_set_past_the_end_after_the_init: () => start((v, url) => { v.src = url; }, 3, true, 60),
    start_set_after_the_init_of_an_endless_source: () => start((v, url) => { v.src = url; }, 0, false, 1.5),
    start_set_with_an_endless_source: () => start((v, url) => { v.src = url; v.currentTime = 1.5; }, 0),
    play_after_the_source_was_removed: () => start(async (v, url) => {
      v.src = blob('empty');
      await sleep(100);
      v.pause();
      v.removeAttribute('src');
      v.load();
      await sleep(100);
      v.src = url;
      v.currentTime = 1.5;
      v.play();
    }),
  };
})();
