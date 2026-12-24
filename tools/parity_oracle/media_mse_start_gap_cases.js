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
window.START_GAP_CASES = {
  over_30ms: () => HOLE(0.03), over_67ms: () => HOLE(0.0667), over_120ms: () => HOLE(0.12), over_250ms: () => HOLE(0.25), over_half: () => HOLE(0.5),
  into_30ms: () => HOLE(0.03, true), into_67ms: () => HOLE(0.0667, true), into_120ms: () => HOLE(0.12, true), into_half: () => HOLE(0.5, true),
  over_30ms_25fps: () => HOLE(0.03, false, 25), over_50ms_25fps: () => HOLE(0.05, false, 25), over_67ms_25fps: () => HOLE(0.0667, false, 25),
  into_30ms_25fps: () => HOLE(0.03, true, 25), into_120ms_25fps: () => HOLE(0.12, true, 25), into_250ms_25fps: () => HOLE(0.25, true, 25),
  none: () => START_GAP(0), b_frames: () => START_GAP(0.0667), b_frames_ended: () => START_GAP(0.0667, undefined, true),
  half: () => START_GAP(0.5), nearly_one: () => START_GAP(0.95), one: () => START_GAP(1), more_than_one: () => START_GAP(1.05),
  seek_before_the_start: () => START_GAP(0.5, 0.2), seek_back_to_zero: async () => {
    const r = new Rig(); await r.open(); const sb = r.add('video/mp4; codecs="avc1.42E01E"');
    await r.append(0, '/v64/init.mp4'); sb.timestampOffset = 0.0667; await r.append(0, '/v64/seg1.m4s');
    await sleep(100); r.v.currentTime = 0.5; await r.until('seeked', 1500); const p = r.until('seeked', 1500); r.v.currentTime = 0;
    return { seeked: await p, rs: r.v.readyState, t: r.v.currentTime };
  },
};
