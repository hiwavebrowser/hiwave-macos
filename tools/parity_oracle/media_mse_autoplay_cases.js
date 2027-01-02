// `autoplay` on a <video> attached to a MediaSource. media_mse_autoplay_log.mjs runs these in the pinned
// Chrome and rustkit-engine's media_mse_autoplay_tests in the engine, after media_mse_rig.js.
window.AUTOPLAY_CASES = (() => {
  const AV = 'video/mp4; codecs="avc1.42E01E, mp4a.40.2"';
  const fill = async (r) => {
    await r.append(0, '/av/init.mp4');
    for (const s of ['seg1', 'seg2', 'seg3']) await r.append(0, `/av/${s}.m4s`);
  };
  const end = async (r) => {
    await sleep(700);
    const v = r.v, t = v.currentTime;
    await sleep(300);
    const kinds = r.log.filter((l) => /^v:(play|playing|pause|canplay|canplaythrough|loadeddata):/.test(l)).map((l) => l.split(':')[1]);
    return { kinds, paused: v.paused, rs: v.readyState, moved: v.currentTime > t && t > 0, gesture: navigator.userActivation ? navigator.userActivation.hasBeenActive : null };
  };
  const run = async (muted, when) => {
    const r = new Rig();
    window.__rig = r;
    r.v.muted = muted;
    if (when === 'before') r.v.autoplay = true;
    await r.open();
    r.add(AV);
    if (when === 'attached') r.v.autoplay = true;
    await fill(r);
    if (when === 'ready') {
      await sleep(400);
      r.v.autoplay = true;
      await sleep(200);
    }
    if (when === 'ready_play') {
      await sleep(400);
      const played = await r.v.play().then(() => 'ok', (e) => e.name);
      return { played, ...(await end(r)) };
    }
    return end(r);
  };
  // play() before there is data: the events, and how each promise ended, in order.
  const early = async (start) => {
    const r = new Rig();
    window.__rig = r;
    const open = new Promise((done) => r.ms.addEventListener('sourceopen', done, { once: true }));
    document.body.appendChild(r.v);
    const play = (name) => r.v.play().then(() => r.mark(`${name} resolved`), (e) => r.mark(`${name} ${e.name}`));
    await start(r, URL.createObjectURL(r.ms), play, open);
    await open;
    await sleep(150);
    r.mark('data');
    r.add(AV);
    await fill(r);
    await sleep(700);
    const t = r.v.currentTime;
    await sleep(300);
    const order = r.log.filter((l) => /^(v:(abort|emptied|loadstart|play|waiting|playing|pause|loadeddata|canplay):|<(play|data))/.test(l)).map((l) => (l[0] === '<' ? l : l.split(':')[1]));
    return { order, paused: r.v.paused, rs: r.v.readyState, moved: r.v.currentTime > t && t > 0 };
  };
  // One that plays: script changes it and takes it out of the page in one task, and puts it back in that
  // task or later (`back`).
  const left = async (change, back) => {
    const r = new Rig();
    window.__rig = r;
    await r.open();
    r.add(AV);
    await fill(r);
    await r.v.play();
    await sleep(200);
    const v = r.v, play = (name) => v.play().then(() => r.mark(`${name} resolved`), (e) => r.mark(`${name} ${e.name}`));
    const state = () => ({ paused: v.paused, rs: v.readyState, ns: v.networkState, at: v.currentTime, volume: v.volume, defaultRate: v.defaultPlaybackRate, first: r.ms.readyState });
    r.mark('play it');
    change(r, play);
    v.remove();
    if (back === 'at once') document.body.append(v);
    await sleep(400);
    const out = { state: state() };
    if (back === 'later') {
      r.mark('play back');
      document.body.append(v);
      await sleep(300);
      out.back = state();
    }
    const all = r.log.slice(r.log.indexOf('<play it>') + 1);
    out.order = all.filter((l) => /^(v:(abort|emptied|loadstart|error|play|waiting|playing|pause):|<play)/.test(l)).map((l) => (l[0] === '<' ? l : l.split(':')[1]));
    return out;
  };
  const another = (r) => { r.v.src = URL.createObjectURL(new MediaSource()); };
  return {
    left_after_another_source_and_play: () => left((r, play) => { another(r); play('play'); }),
    left_after_a_load_and_play: () => left((r, play) => { r.v.load(); play('play'); }),
    left_after_what_a_player_sets: () => left((r, play) => { another(r); r.v.volume = 0.5; r.v.defaultPlaybackRate = 1.5; play('play'); r.v.volume = 0.25; }),
    left_after_a_source_taken_back: () => left((r, play) => { const url = r.v.src; another(r); play('play'); r.v.src = url; }),
    left_and_put_back_at_once: () => left((r, play) => { another(r); play('play'); }, 'at once'),
    left_and_put_back_later: () => left((r, play) => { another(r); play('play'); }, 'later'),
    play_with_the_source: () => early((r, url, play) => { r.v.src = url; play('play'); }),
    play_before_the_source: () => early(async (r, url, play) => { play('play'); await sleep(150); r.v.src = url; }),
    play_when_open: () => early(async (r, url, play, open) => { r.v.src = url; await open; play('play'); await sleep(50); }),
    // A player that changes its mind: a first MediaSource, played, then the one with the data.
    play_then_another_source: () => early(async (r, url, play) => {
      r.v.src = URL.createObjectURL(new MediaSource());
      play('play');
      await sleep(150);
      r.v.src = url;
      play('play again');
    }),
    play_then_the_source: () => early((r, url, play) => { play('play'); r.v.src = url; }),
    load_between_the_source_and_play: () => early(async (r, url, play) => {
      r.v.src = URL.createObjectURL(new MediaSource());
      play('play');
      await sleep(150);
      r.v.src = url;
      r.v.load();
      play('play again');
    }),
    play_a_while_after_another_source: () => early(async (r, url, play) => {
      r.v.src = URL.createObjectURL(new MediaSource());
      play('play');
      await sleep(150);
      r.v.src = url;
      await sleep(100);
      play('play again');
    }),
    // An element that was on the page without a source: emptied, then given one and played, in one task.
    load_then_the_source_and_play: () => early(async (r, url, play) => {
      await sleep(150);
      r.v.load();
      r.v.load();
      r.v.src = url;
      play('play');
    }),
    the_source_and_play_on_an_empty_element: () => early(async (r, url, play) => {
      await sleep(150);
      r.v.src = url;
      play('play');
    }),
    // Loaded and never played, then another source and play() in one task.
    another_source_before_the_first_play: () => early(async (r, url, play) => {
      r.v.src = URL.createObjectURL(new MediaSource());
      await sleep(150);
      r.v.src = url;
      play('play');
      play('play twice');
    }),
    pause_after_another_source_and_play: () => early(async (r, url, play) => {
      r.v.src = URL.createObjectURL(new MediaSource());
      play('play');
      await sleep(150);
      r.v.src = url;
      play('play again');
      r.v.pause();
    }),
    // A load after the play() ends it, whichever way script asks for that load.
    a_load_after_another_source_and_play: () => early(async (r, url, play) => {
      r.v.src = URL.createObjectURL(new MediaSource());
      await sleep(150);
      r.v.src = url;
      play('play');
      r.v.load();
    }),
    a_play_between_a_load_and_another_source: () => early(async (r, url, play) => {
      r.v.src = URL.createObjectURL(new MediaSource());
      await sleep(150);
      r.v.load();
      play('play');
      r.v.src = url;
      r.v.load();
    }),
    two_sources_and_a_load: () => early(async (r, url, play) => {
      r.v.src = URL.createObjectURL(new MediaSource());
      await sleep(150);
      r.v.src = URL.createObjectURL(new MediaSource());
      play('play');
      r.v.src = url;
      r.v.load();
    }),
    what_a_load_after_the_calls_keeps: () => early(async (r, url, play) => {
      r.v.src = URL.createObjectURL(new MediaSource());
      await sleep(150);
      r.v.src = url;
      play('play');
      r.v.volume = 0.5;
      r.v.muted = true;
      r.v.defaultPlaybackRate = 1.5;
      r.v.playbackRate = 2;
      r.v.load();
    }).then((x) => { const v = window.__rig.v; return { ...x, volume: v.volume, muted: v.muted, rate: v.playbackRate, defaultRate: v.defaultPlaybackRate }; }),
    // The new source is taken back before the task ends, on one that plays.
    a_source_taken_back: async () => {
      const r = new Rig();
      window.__rig = r;
      await r.open();
      r.add(AV);
      await fill(r);
      const play = (name) => r.v.play().then(() => r.mark(`${name} resolved`), (e) => r.mark(`${name} ${e.name}`));
      await r.v.play();
      await sleep(200);
      r.mark('play it');
      const url = r.v.src;
      r.v.src = URL.createObjectURL(new MediaSource());
      play('play');
      r.v.src = url;
      play('play again');
      await sleep(400);
      play('play later');
      await sleep(200);
      const all = r.log.slice(r.log.indexOf('<play it>') + 1);
      const order = all.filter((l) => /^(v:(abort|emptied|loadstart|error|play|waiting|playing|pause):|<play)/.test(l)).map((l) => (l[0] === '<' ? l : l.split(':')[1]));
      return { order, paused: r.v.paused, rs: r.v.readyState, ns: r.v.networkState, error: r.v.error && r.v.error.code, ms: r.ms.readyState };
    },
    // One that plays, then the next, as a player goes on to another video.
    another_source_while_it_plays: () => early(async (r, url, play) => {
      const one = new Rig();
      one.v = r.v;
      await one.open();
      one.add(AV);
      play('play');
      await fill(one);
      await sleep(300);
      r.v.src = url;
      play('play again');
    }),
    muted: () => run(true, 'before'),
    muted_set_when_attached: () => run(true, 'attached'),
    muted_set_when_ready: () => run(true, 'ready'),
    sound: () => run(false, 'before'),
    sound_play: () => run(false, 'ready_play'),
    paused_by_script: async () => {
      const r = new Rig();
      r.v.muted = true;
      r.v.autoplay = true;
      await r.open();
      r.add(AV);
      await r.append(0, '/av/init.mp4');
      r.v.pause();
      for (const s of ['seg1', 'seg2', 'seg3']) await r.append(0, `/av/${s}.m4s`);
      return end(r);
    },
    // A new element's pause() before it has a source.
    paused_before_the_source: async () => {
      const r = new Rig();
      r.v.muted = true;
      r.v.autoplay = true;
      r.v.pause();
      await r.open();
      r.add(AV);
      await fill(r);
      return end(r);
    },
    // As a live stream starts: the data is not at 0, and a seek reaches it.
    seek_to_the_data: async () => {
      const r = new Rig();
      r.v.muted = true;
      r.v.autoplay = true;
      await r.open();
      r.add(AV);
      await r.append(0, '/av/init.mp4');
      for (const s of ['seg2', 'seg3']) await r.append(0, `/av/${s}.m4s`);
      await sleep(100);
      r.v.currentTime = 1.2;
      return end(r);
    },
    // Started by play() before its data, played to its end, then a seek back: it stays paused.
    ended_then_seek: async () => {
      const r = new Rig();
      r.v.muted = true;
      r.v.autoplay = true;
      await r.open();
      r.add(AV);
      r.v.play().catch(() => {});
      await fill(r);
      r.ms.endOfStream();
      const ended = await r.until('ended', 6000);
      r.v.currentTime = 0.3;
      return { ended, ...(await end(r)) };
    },
    // Run from a click.
    sound_after_a_gesture: () => run(false, 'before'),
    // The same with a file: `file` is its address.
    file_paused_before_the_source: async (file) => {
      const v = document.createElement('video');
      v.muted = true;
      v.autoplay = true;
      v.pause();
      v.src = file;
      document.body.append(v);
      await sleep(1000);
      return { paused: v.paused, rs: v.readyState, moved: v.currentTime > 0, gesture: navigator.userActivation.hasBeenActive };
    },
  };
})();
