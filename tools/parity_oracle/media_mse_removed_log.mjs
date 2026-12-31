// What `buffered` says in the pinned Chrome after a part of a video with B-frames is removed or replaced
// (fixtures/media/mse/m128: its first segment is decoded in the order 0 4 2 1 3 8 6 5 7 9, 10 frames/s).
// The receipt holds the steps too: rustkit-media's `mse` tests do the same ones.
//   PARITY_CHROME_PATH=<pinned Chrome for Testing> node tools/parity_oracle/media_mse_removed_log.mjs
import { chromium } from 'playwright';
import { readFileSync, writeFileSync, mkdirSync } from 'fs';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
import { getDeterministicLaunchOptions, getPinnedExecutablePath } from './deterministic.mjs';

const PIN = '148.0.7778.216';
const ROOT = join(dirname(fileURLToPath(import.meta.url)), '../..');
const RECEIPT = join(ROOT, 'docs/diagnostics/2026-12-31/media_mse_removed_cft148.json');
// Each case starts with seg1 and seg2 (0 to 2 s). A step: [remove, from, to], or [append, segment, where it starts].
const CASES = {
  a_frame_others_refer_to: [['remove', 0.4, 0.5]],
  a_frame_nothing_refers_to: [['remove', 0.3, 0.4]],
  the_start_of_the_second_half: [['remove', 0.5, 0.6]],
  the_last_frame: [['remove', 0.9, 1]],
  over_the_next_sync_frame: [['remove', 0.85, 1.05]],
  up_to_the_next_sync_frame: [['remove', 0.7, 1]],
  from_the_start: [['remove', 0, 0.15]],
  replaced_from_the_middle: [['append', 'seg3', 0.4]],
  // What is left of the range goes on in the new frames, over a hole too (0.1 to 0.2, 0.5 to 0.7), but not
  // where the first frame decoded of those that go is shown at the very start of the new ones (0.4, 0.8).
  replaced_near_the_start: [['append', 'seg3', 0.2]],
  replaced_near_the_end: [['append', 'seg3', 0.7]],
  replaced_just_before_a_frame_others_refer_to: [['append', 'seg3', 0.79]],
  replaced_at_a_frame_others_refer_to: [['append', 'seg3', 0.8]],
  replaced_between_two_frames: [['append', 'seg3', 0.85]],
  put_after_a_removal: [['remove', 0.8, 5], ['append', 'seg3', 0.7]],
  put_into_what_a_removal_left: [['remove', 0.9, 5], ['append', 'seg3', 0.7]],
  replaced_from_the_next_sync_frame: [['append', 'seg3', 1]],
};

const browser = await chromium.launch({ ...getDeterministicLaunchOptions(), headless: true, executablePath: getPinnedExecutablePath({ required: true }) });
if (browser.version() !== PIN) throw new Error(`expected ${PIN}, got ${browser.version()}`);
const page = await browser.newPage();
await page.route('http://media.test/**', (route) => {
  const path = new URL(route.request().url()).pathname;
  if (path === '/') return route.fulfill({ contentType: 'text/html', body: '<!doctype html><body></body>' });
  return route.fulfill({ contentType: 'application/octet-stream', body: readFileSync(join(ROOT, 'fixtures/media/mse', path)) });
});
await page.goto('http://media.test/');
const cases = {};
for (const [name, steps] of Object.entries(CASES)) {
  const buffered = await page.evaluate(async (steps) => {
    const ms = new MediaSource(), v = document.createElement('video');
    const event = (on, type) => new Promise((done) => on.addEventListener(type, done, { once: true }));
    const open = event(ms, 'sourceopen');
    v.src = URL.createObjectURL(ms);
    await open;
    const sb = ms.addSourceBuffer('video/mp4; codecs="avc1.640028"');
    const append = async (name) => {
      const bytes = await (await fetch(`/m128/${name}`)).arrayBuffer();
      const done = event(sb, 'updateend');
      sb.appendBuffer(bytes);
      await done;
    };
    for (const name of ['init.mp4', 'seg1.m4s', 'seg2.m4s']) await append(name);
    for (const [what, a, b] of steps) {
      if (what === 'remove') {
        const done = event(sb, 'updateend');
        sb.remove(a, b);
        await done;
      } else {
        sb.timestampOffset = b - (a.slice(3) - 1);
        await append(`${a}.m4s`);
      }
    }
    return Array.from({ length: sb.buffered.length }, (_, i) => [sb.buffered.start(i), sb.buffered.end(i)].map((t) => +t.toFixed(4)));
  }, steps);
  cases[name] = { steps, buffered };
}
await browser.close();
mkdirSync(dirname(RECEIPT), { recursive: true });
writeFileSync(RECEIPT, JSON.stringify({ chrome: PIN, cases }, null, 1) + '\n');
for (const [name, c] of Object.entries(cases)) console.log(name, JSON.stringify(c.steps), JSON.stringify(c.buffered));
