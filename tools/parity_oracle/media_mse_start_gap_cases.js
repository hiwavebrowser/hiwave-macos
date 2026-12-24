// Small holes in a MediaSource's data, on the video-only fixtures: before the first frame (`gap`
// seconds, as B-frames or a timestampOffset leave it) and between two segments. Is the element ready
// at 0, does it play over the hole, does a seek into it end? `picture`: the frame's centre pixel.
// Used by media_mse_start_gap_log.mjs in the pinned Chrome and by the engine's media_mse_start_gap_tests.rs.
window.START_GAP = async (gap, at, ended) => {
  const r = new Rig();
  await r.open();
  const sb = r.add('video/mp4; codecs="avc1.42E01E"');
  await r.append(0, '/v64/init.mp4');
  sb.timestampOffset = gap;
  await r.append(0, '/v64/seg1.m4s');
  await r.append(0, '/v64/seg2.m4s');
  if (ended) r.ms.endOfStream();
  await sleep(200);
  if (at !== undefined) { const p = r.until('seeked', 1500); r.v.currentTime = at; await p; }
  const ready = { rs: r.v.readyState, t: +r.v.currentTime.toFixed(3), seeking: r.v.seeking, buffered: ranges(r.v.buffered) };
  let played = 'pending';
  r.v.play().then(() => { played = 'resolved'; }, (e) => { played = e.name; });
  let updates = 0;
  r.v.addEventListener('timeupdate', () => updates++);
  await sleep(700);
  r.v.pause();
  return { ready, played, moved: r.v.currentTime > (at || 0) + 0.2, updated: updates > 1, picture: r.centre(), rs: r.v.readyState, waited: r.log.some((e) => e.startsWith('v:waiting')) };
};
// The fixtures' init segment with its track's timescale (600, in `mdhd`) changed: 10 frames/s become `fps`.
window.INIT_AT = async (r, fps) => {
  const b = await r.bytes('/v64/init.mp4'), v = new DataView(b.buffer);
  for (let i = 0; i < b.length - 20; i++) if (String.fromCharCode(b[i], b[i + 1], b[i + 2], b[i + 3]) === 'mdhd') v.setUint32(i + 16, 60 * fps);
  return b;
};
// seg1 is ten frames, 0 to 1 s at 10 frames/s; seg2 starts `hole` seconds after it. `seek`: go into the middle of the hole; else play over it.
window.HOLE = async (hole, seek, fps = 10) => {
  const end = 10 / fps;
  const r = new Rig();
  await r.open();
  const sb = r.add('video/mp4; codecs="avc1.42E01E"');
  await r.append(0, await INIT_AT(r, fps), 'init');
  await r.append(0, '/v64/seg1.m4s');
  sb.timestampOffset = hole;
  await r.append(0, '/v64/seg2.m4s');
  const p = r.until('seeked', 1500);
  r.v.currentTime = seek ? end + hole / 2 : 0.6 * end;
  const seeked = await p, at = { seeked, rs: r.v.readyState, t: +r.v.currentTime.toFixed(3), buffered: ranges(r.v.buffered) };
  if (seek && seeked) at.picture = r.centre();
  let updates = 0;
  r.v.addEventListener('timeupdate', () => updates++);
  r.v.play().catch(() => {});
  await sleep(1200);
  r.v.pause();
  const t = r.v.currentTime;
  return { at, over: t > end + hole, stopped_at: t > end + hole ? null : +t.toFixed(2), updated: updates > 2, picture: r.centre(), rs: r.v.readyState, waited: r.log.some((e) => e.startsWith('v:waiting')) };
};
// One frame of 2 s among frames of 40 ms: frame `long` of seg1's ten. seg2 starts `hole` seconds after seg1's end; the seek goes `back` seconds before it.
// `removed`: seg1 with the long frame is taken out, and the usual seg1 put in, before seg2 comes.
window.LONG_FRAME = async (long, hole, removed, back = 0.3) => {
  const r = new Rig(), b = await r.bytes('/v64/seg1.m4s'), v = new DataView(b.buffer), SCALE = 1500, end = removed ? 0.4 : 0.36 + 2;
  // `trun` (at 80, ten sizes) with each frame's duration too.
  const run = new Uint8Array(100), w = new DataView(run.buffer);
  run.set(b.subarray(80, 100)); w.setUint32(0, 100); w.setUint32(8, 0x301); w.setUint32(16, v.getUint32(96) + 40);
  for (let i = 0; i < 10; i++) { w.setUint32(20 + 8 * i, i === long ? 2 * SCALE : 60); w.setUint32(24 + 8 * i, v.getUint32(100 + 4 * i)); }
  v.setUint32(0, v.getUint32(0) + 40); v.setUint32(24, v.getUint32(24) + 40);
  const seg = new Uint8Array(b.length + 40); seg.set(b.subarray(0, 80)); seg.set(run, 80); seg.set(b.subarray(140), 180);
  await r.open();
  const sb = r.add('video/mp4; codecs="avc1.42E01E"');
  await r.append(0, await INIT_AT(r, 25), 'init');
  await r.append(0, seg, 'long');
  if (removed) { const done = new Promise((f) => sb.addEventListener('updateend', f, { once: true })); sb.remove(0, 60); await done; await r.append(0, '/v64/seg1.m4s'); }
  sb.timestampOffset = end + hole - 0.4;
  await r.append(0, '/v64/seg2.m4s');
  const p = r.until('seeked', 1500);
  r.v.currentTime = end + hole - back;
  return { at: { seeked: await p, rs: r.v.readyState, t: +r.v.currentTime.toFixed(3), buffered: ranges(r.v.buffered) } };
};
window.START_GAP_CASES = {
  over_30ms: () => HOLE(0.03), over_67ms: () => HOLE(0.0667), over_120ms: () => HOLE(0.12), over_250ms: () => HOLE(0.25), over_half: () => HOLE(0.5),
  into_30ms: () => HOLE(0.03, true), into_67ms: () => HOLE(0.0667, true), into_120ms: () => HOLE(0.12, true), into_half: () => HOLE(0.5, true),
  over_30ms_25fps: () => HOLE(0.03, false, 25), over_50ms_25fps: () => HOLE(0.05, false, 25), over_67ms_25fps: () => HOLE(0.0667, false, 25),
  into_30ms_25fps: () => HOLE(0.03, true, 25), into_120ms_25fps: () => HOLE(0.12, true, 25), into_250ms_25fps: () => HOLE(0.25, true, 25),
  long_last_half: () => LONG_FRAME(9, 0.5), long_last_1500ms: () => LONG_FRAME(9, 1.5), long_last_3s: () => LONG_FRAME(9, 3), long_last_5s: () => LONG_FRAME(9, 5),
  long_first_half: () => LONG_FRAME(0, 0.5), long_first_1500ms: () => LONG_FRAME(0, 1.5), long_first_3s: () => LONG_FRAME(0, 3), long_first_5s: () => LONG_FRAME(0, 5),
  long_removed_half: () => LONG_FRAME(9, 0.5, true), long_removed_5s: () => LONG_FRAME(9, 5, true),
  long_seek_3s_before: () => LONG_FRAME(9, 5, false, 3), long_seek_4500ms_before: () => LONG_FRAME(9, 5, false, 4.5),
  none: () => START_GAP(0), b_frames: () => START_GAP(0.0667), b_frames_ended: () => START_GAP(0.0667, undefined, true),
  half: () => START_GAP(0.5), nearly_one: () => START_GAP(0.95), one: () => START_GAP(1), more_than_one: () => START_GAP(1.05), more_than_one_half_before: () => START_GAP(1.05, 0.55),
  late_900ms_before: () => START_GAP(10, 9.1), late_half_before: () => START_GAP(10, 9.5), late_100ms_before: () => START_GAP(10, 9.9),
  seek_before_the_start: () => START_GAP(0.5, 0.2), seek_back_to_zero: async () => {
    const r = new Rig(); await r.open(); const sb = r.add('video/mp4; codecs="avc1.42E01E"');
    await r.append(0, '/v64/init.mp4'); sb.timestampOffset = 0.0667; await r.append(0, '/v64/seg1.m4s');
    await sleep(100); r.v.currentTime = 0.5; await r.until('seeked', 1500); const p = r.until('seeked', 1500); r.v.currentTime = 0;
    return { seeked: await p, rs: r.v.readyState, t: r.v.currentTime };
  },
};
