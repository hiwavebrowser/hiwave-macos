/**
 * IN-SITE-NAV-SWEEP Chrome-side pacing (chrome_clicks.mjs), kept apart so the sweep's tests can
 * check it without a browser.
 *
 * settleAfterHomeMs: how long a hop waits after its home load before clicking. Without a
 * recording the home load was live, and the click's page loads live from the same host, so the
 * wait is the sweep's full per-host gap (at least 500 ms). With a recording the home came from
 * the HAR, and 500 ms lets the page settle.
 */
export function settleAfterHomeMs(input) {
  return input.har ? 500 : Math.max(500, input.gap_ms || 0);
}
