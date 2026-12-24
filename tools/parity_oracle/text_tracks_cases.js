// Text tracks made by script (`addTextTrack`), as the pinned Chrome answers and as the engine's
// text_tracks_tests.rs does. The cases that play use media_mse_rig.js and 3 s of the video-only fixtures.
const tried = (f) => { try { f(); return 'ok'; } catch (e) { return e.name + ': ' + e.message; } };
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const video = () => { const v = document.createElement('video'); document.body.appendChild(v); return v; };
const until = (v, type) => new Promise((r) => v.addEventListener(type, r, { once: true }));
const cue = (a, b, text, id) => { const c = new VTTCue(a, b, text); if (id) c.id = id; return c; };
const texts = (list) => list && Array.from(list, (c) => c.text);
// A muted video at its first frame, with one hidden track of `cues`; `log` gets the cue events.
async function playing(cues, mode) {
  const rig = new Rig(), v = rig.v, log = [], t = v.addTextTrack('metadata');
  if (mode) t.mode = mode;
  v.muted = true;
  t.oncuechange = () => log.push('cuechange [' + texts(t.activeCues) + ']');
  for (const c of cues) {
    c.onenter = () => log.push('enter ' + c.text);
    c.onexit = () => log.push('exit ' + c.text);
    t.addCue(c);
  }
  await rig.open();
  rig.add('video/mp4; codecs="avc1.42E01E"');
  const ready = until(v, 'canplay');
  for (const f of ['init.mp4', 'seg1.m4s', 'seg2.m4s', 'seg3.m4s']) await rig.append(0, '/v64/' + f);
  await ready;
  return { v, t, log };
}
window.TEXT_TRACK_CASES = {
  async empty_list() {
    const v = video(), l = v.textTracks;
    return {
      kind: Object.prototype.toString.call(l), length: l.length, same: v.textTracks === l, first: String(l[0]), item: String(l.item),
      by_id: l.getTrackById('x'), on: [l.onchange, l.onaddtrack, l.onremovetrack], in_video: 'textTracks' in v,
      on_audio: new Audio().textTracks.length, listed: Array.from(l).length, make: tried(() => new TextTrackList()),
    };
  },
  async add_track() {
    const v = video(), l = v.textTracks, log = [];
    l.onaddtrack = (e) => log.push(['addtrack', e.constructor.name, e.track === l[log.length], e.track.label]);
    const a = v.addTextTrack('captions', 'English', 'en'), b = v.addTextTrack('metadata');
    const now = { length: l.length, first: l[0] === a, second: l[1] === b, events: log.length };
    await wait(50);
    const say = (t) => [Object.prototype.toString.call(t), t.kind, t.label, t.language, t.id, t.mode, t.inBandMetadataTrackDispatchType, t.cues.length, t.activeCues.length];
    return {
      now, log, a: say(a), b: say(b), bad: tried(() => v.addTextTrack('words')), none: tried(() => v.addTextTrack()),
      make: tried(() => new TextTrack()), keys: Object.keys(l), each: [...l].length,
    };
  },
  async modes() {
    const v = video(), t = v.addTextTrack('subtitles'), log = [];
    v.textTracks.onchange = (e) => log.push(e.constructor.name + ' ' + t.mode);
    t.addCue(cue(0, 1, 'a'));
    const cues = t.cues, out = { hidden: [t.mode, t.cues.length] };
    t.mode = 'bogus'; out.bogus = t.mode;
    t.mode = 'showing'; t.mode = 'disabled'; out.disabled = [t.mode, t.cues, t.activeCues];
    out.at_once = log.length; await wait(50); out.after_two = log.slice();
    t.mode = 'disabled'; await wait(50); out.after_same = log.length;
    t.mode = 'hidden'; out.back = [t.cues === cues, t.cues.length]; await wait(50); out.log = log;
    return out;
  },
  async cue_lists() {
    const v = video(), t = v.addTextTrack('metadata'), u = v.addTextTrack('metadata'), l = t.cues;
    const late = cue(3, 4, 'late', 'x'), long = cue(1, 5, 'long'), short = cue(1, 2, 'short', 'x'), twin = cue(1, 2, 'twin');
    for (const c of [late, short, twin, long]) t.addCue(c);
    const out = { kind: Object.prototype.toString.call(l), order: texts(l), track: late.track === t, by_id: l.getCueById('x').text, by_none: l.getCueById(''), at: l[0].text, past: String(l[9]) };
    late.startTime = 0; out.moved = texts(l);
    t.addCue(short); out.again = texts(l);
    u.addCue(twin); out.other = [texts(l), texts(u.cues), twin.track === u];
    t.removeCue(long); out.removed = [texts(l), long.track, String(l[l.length])];
    out.twice = tried(() => t.removeCue(long)); out.wrong = tried(() => t.addCue({})); out.none = tried(() => t.addCue());
    return out;
  },
  async vtt_cue() {
    const c = new VTTCue(1, 2.5, 'hi');
    const out = {
      kind: Object.prototype.toString.call(c), is_cue: c instanceof TextTrackCue, length: VTTCue.length, track: c.track,
      start: [c.id, c.startTime, c.endTime, c.pauseOnExit, c.text, c.vertical, c.snapToLines, c.line, c.lineAlign, c.position, c.positionAlign, c.size, c.align, c.region],
      few: tried(() => new VTTCue(1, 2)), nan: tried(() => new VTTCue(NaN, 2, '')), endless: tried(() => new VTTCue(0, Infinity, '')),
      base: tried(() => new TextTrackCue(0, 1, '')), size: tried(() => { c.size = 101; }), position: tried(() => { c.position = -1; }), start_nan: tried(() => { c.startTime = NaN; }),
    };
    c.align = 'left'; c.align = 'nowhere'; c.line = 5; c.line = 'auto'; c.line = -2; c.position = 10; c.size = 50; c.vertical = 'rl'; c.lineAlign = 'end'; c.positionAlign = 'center'; c.id = 7; c.text = null;
    out.set = [c.align, c.line, c.position, c.size, c.vertical, c.lineAlign, c.positionAlign, c.id, c.text];
    return out;
  },
  async cue_html() {
    const html = (s) => { const d = document.createElement('div'); d.append(new VTTCue(0, 1, s).getCueAsHTML()); return d.innerHTML; };
    return ['plain & bare', 'a &amp; b &lt;i&gt; &nbsp;', '<b>bold <i>both</i></b> x', '<v Mary Ann>hello', '<v.loud.first Bob>hey</v> you', '<c.red>r</c>', '<lang en-GB>colour</lang>',
      '<ruby>a<rt>b</ruby>c', '<script>x</script>y', '<b>open', '</b>x', 'two\nlines', '<b.a>x</b>'].map((s) => [s, html(s)]);
  },
  async cues_while_playing() {
    const { v, t, log } = await playing([cue(0, 0.3, 'a'), cue(0.2, 0.6, 'b'), cue(0.6, 0.8, 'c'), cue(9, 10, 'never')]);
    await v.play();
    while (v.currentTime < 1.2) await wait(20);
    v.pause(); await wait(50);
    return { log, active: texts(t.activeCues), listed: texts(t.cues) };
  },
  async cues_after_a_seek() {
    const { v, t, log } = await playing([cue(0, 1, 'a'), cue(1.2, 1.4, 'jumped'), cue(2, 3, 'b')]);
    await wait(100); const start = [log.slice(), texts(t.activeCues)]; log.length = 0;
    v.currentTime = 2.5; await until(v, 'seeked'); await wait(100);
    return { start, log, active: texts(t.activeCues) };
  },
  async a_disabled_track_is_silent() {
    const { v, t, log } = await playing([cue(0, 0.3, 'a'), cue(0.4, 9, 'b')], 'disabled');
    await v.play();
    while (v.currentTime < 0.7) await wait(20);
    v.pause(); await wait(50); const silent = log.slice();
    t.mode = 'hidden'; await wait(100);
    return { silent, log, active: texts(t.activeCues) };
  },
  async a_cue_added_or_removed_now() {
    const { v, t, log } = await playing([]);
    const c = cue(0, 2, 'now'); c.onenter = () => log.push('enter now'); c.onexit = () => log.push('exit now');
    t.addCue(c); await wait(100); const added = [log.slice(), texts(t.activeCues)]; log.length = 0;
    t.removeCue(c); const gone = texts(t.activeCues); await wait(100);
    return { added, gone, log };
  },
  async pause_on_exit() {
    const c = cue(0, 0.4, 'a'); c.pauseOnExit = true;
    const { v, log } = await playing([c]);
    await v.play(); await wait(1200);
    return { paused: v.paused, near: v.currentTime >= 0.4 && v.currentTime < 0.9, log };
  },
};
