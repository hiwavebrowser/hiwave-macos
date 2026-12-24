/**
 * stay_offline.mjs - keeps a page's stray traffic in, and a replay off the network.
 *
 * A proxy or a HAR route carries HTTP only. A page's WebRTC opens UDP sockets itself, on every
 * interface, asks for names itself, and answers on the local network (mDNS), for which macOS asks
 * the person at the screen for permission in the name of whatever started Chrome.
 *
 * quietLaunch(launch): for every page, live or replayed. WebRTC keeps its constructors but opens
 *   no route to anywhere: no UDP outside a proxy, and no mDNS names for local addresses.
 * replayLaunch(launch): for a replay. As above, no name or address but this machine's resolves, no
 *   QUIC, and Chrome logs its connections. After browser.close(), call finish(): it throws if the
 *   log shows anything sent, connected or looked up elsewhere, or if the log is not whole.
 *
 * finish() cannot see mDNS: Chrome 148 opens WebRTC's mDNS sockets (port 5353) without its network
 * log, and what the browser process itself sends is not in it for certain either. Only the feature
 * names below keep those off, and Chrome ignores a name it does not know. After a new Chrome, run
 * `stay_offline_check.mjs --browser`: it looks at the sockets themselves.
 */
import { existsSync, mkdtempSync, readFileSync, rmSync } from 'fs';
import { createRequire } from 'module';
import { tmpdir } from 'os';
import { join } from 'path';

// Hiding local addresses behind mDNS names, and the search for cast devices.
const LOCAL_NETWORK = ['WebRtcHideLocalIpsWithMdns', 'MediaRouter', 'DialMediaRouteProvider'];
const UDP_POLICY = 'webrtc-ip-handling-policy=disable_non_proxied_udp';

const HERE = /^(127\.\d+\.\d+\.\d+|\[::1\]|\[::ffff:127\.\d+\.\d+\.\d+\]):\d+$/;

// Chrome reads one --disable-features. Playwright passes its own list; ours replaces it, so ours has to hold it.
function playwrightFeatures() {
  const root = createRequire(import.meta.url).resolve('playwright-core/package.json');
  const { chromiumSwitches } = createRequire(root)('./lib/server/chromium/chromiumSwitches.js');
  const own = chromiumSwitches().find((a) => a.startsWith('--disable-features='));
  return own ? own.slice('--disable-features='.length) : '';
}

export function quietLaunch(launch = {}) {
  const args = launch.args || [];
  const off = args.filter((a) => a.startsWith('--disable-features=')).map((a) => a.slice('--disable-features='.length));
  const features = [...new Set([...(off.length ? off : [playwrightFeatures()]), ...LOCAL_NETWORK].join(',').split(',').filter(Boolean))];
  return {
    ...launch,
    // Chrome reads the first name of the switch, its headless shell (Playwright's default browser) only the second.
    args: [...args.filter((a) => !a.startsWith('--disable-features=') && !a.endsWith(UDP_POLICY)), `--disable-features=${features.join(',')}`,
      `--${UDP_POLICY}`, `--force-${UDP_POLICY}`],
  };
}

/** What a Chrome network log says was sent, connected or looked up outside this machine. */
export function strayTraffic(text) {
  let log;
  try { log = JSON.parse(text); } catch { throw new Error('stay_offline: the network log was cut short, so the replay cannot be checked'); }
  const names = new Map(Object.entries(log.constants.logEventTypes).map(([name, id]) => [id, name]));
  const known = new Set(names.values());
  for (const need of ['TCP_CONNECT_ATTEMPT', 'UDP_BYTES_SENT', 'UDP_SEND_ERROR', 'HOST_RESOLVER_SYSTEM_TASK', 'DNS_TRANSACTION']) {
    if (!known.has(need)) throw new Error(`stay_offline: this Chrome's network log has no ${need}`);
  }
  const begin = log.constants.logEventPhase?.PHASE_BEGIN;
  if (begin === undefined) throw new Error("stay_offline: this Chrome's network log does not say where an event begins");
  const stray = new Set();
  for (const event of log.events) {
    const name = names.get(event.type);
    const address = event.params?.address;
    // UDP_CONNECT is left out: Chrome points a socket at a public address to see whether there is a route and sends nothing.
    // Only where it begins: the end of an attempt never has the address.
    if (name === 'TCP_CONNECT_ATTEMPT' && event.phase === begin && !(address && HERE.test(address))) stray.add(`connection to ${address || 'an address not logged'}`);
    if (name === 'UDP_BYTES_SENT' && !(address && HERE.test(address))) stray.add(`UDP to ${address || 'a connected address'}`);
    if (name === 'UDP_SEND_ERROR') stray.add('UDP that failed to send');
    if (name === 'HOST_RESOLVER_SYSTEM_TASK' || name === 'DNS_TRANSACTION') stray.add(`name lookup ${event.params?.hostname || event.params?.host || ''}`.trim());
  }
  return [...stray];
}

export function replayLaunch(launch = {}) {
  const dir = mkdtempSync(join(tmpdir(), 'stay-offline-'));
  const file = join(dir, 'net.json');
  const drop = () => rmSync(dir, { recursive: true, force: true });
  process.once('exit', drop); // when something throws before finish()
  const quiet = quietLaunch(launch);
  return {
    launch: { ...quiet, args: [...quiet.args.filter((a) => a !== '--disable-quic'), '--disable-quic',
      '--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1, EXCLUDE localhost, EXCLUDE [::1]', `--log-net-log=${file}`] },
    finish() {
      try {
        if (!existsSync(file)) throw new Error('stay_offline: Chrome wrote no network log, so the replay cannot be checked');
        const stray = strayTraffic(readFileSync(file, 'utf8'));
        if (stray.length) throw new Error(`stay_offline: the replay reached for the network: ${stray.slice(0, 8).join('; ')}`);
      } finally { drop(); process.off('exit', drop); }
    },
  };
}
