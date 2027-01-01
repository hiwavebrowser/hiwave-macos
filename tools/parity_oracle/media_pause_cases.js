// What `currentTime` reads around `pause()` at the end of a task that holds the page for 0.7 s: how far it is
// from what it read before the task, in tenths of a second of the file. media_pause_log.mjs runs these in the
// pinned Chrome and rustkit-engine's media_mse_pause_tests in the engine, after media_mse_rig.js.
window.PAUSE_CASES = (() => {
  const SOUND = ['audio/mp4; codecs="mp4a.40.2"', '/a/'], PICTURE = ['video/mp4; codecs="avc1.42E01E"', '/v64/'];
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const busy = (ms) => { const t = performance.now(); while (performance.now() - t < ms); };
  // `seconds` of the file, playing for a while.
  const playing = async ([type, dir], seconds, rate) => {
    const r = new Rig();
    window.__rig = r;
    await r.open();
    r.add(type);
    await r.append(0, dir + 'init.mp4');
    for (let at = 0; at < seconds; at += 4) {
      r.sbs[0].timestampOffset = at;
      for (const s of [1, 2, 3, 4]) await r.append(0, `${dir}seg${s}.m4s`);
    }
    r.v.playbackRate = rate;
    await r.v.play();
    await wait(600);
    return r.v;
  };
  // `act` at the end of a long task; `from` is what the task read at its beginning.
  const held = (v, act, ms = 700) => new Promise((done) => setTimeout(() => {
    const from = v.currentTime, out = {}, moved = () => Math.round((v.currentTime - from) * 10) / 10;
    busy(ms);
    out.before = moved();
    act(v, out, moved);
    setTimeout(() => { out.later = moved(); done(out); }, 200);
  }, 0));
  const pause = (v, out, moved) => { v.pause(); out.paused = moved(); };
  const of = (track, seconds, rate, act, ms) => async () => held(await playing(track, seconds, rate), act, ms);
  const cases = {};
  for (const [name, track] of [['sound', SOUND], ['picture', PICTURE]]) {
    cases[`${name}_pause`] = of(track, 12, 1, pause);
    cases[`${name}_pause_at_twice_the_rate`] = of(track, 12, 2, pause);
    cases[`${name}_pause_twice`] = of(track, 12, 1, (v, out, moved) => { pause(v, out, moved); busy(300); v.pause(); out.again = moved(); });
    cases[`${name}_pause_and_play`] = of(track, 12, 1, (v, out, moved) => { pause(v, out, moved); v.play(); out.playing = moved(); v.pause(); out.again = moved(); });
    // The data ends in the task: the position is its end.
    cases[`${name}_pause_past_the_data`] = async () => {
      const v = await playing(track, 4, 1);
      const out = await held(v, pause, 4500);
      return { paused: Math.round(v.currentTime * 10) / 10, end: Math.round(v.buffered.end(0) * 10) / 10, ready: v.readyState };
    };
    // The position is another one by then.
    cases[`${name}_seek_and_pause`] = async () => {
      const v = await playing(track, 12, 1);
      const at = () => Math.round(v.currentTime * 10) / 10;
      const { paused } = await held(v, (v, out) => { v.currentTime = 5; busy(300); v.pause(); out.paused = at(); });
      return { paused, later: at() };
    };
  }
  return cases;
})();
