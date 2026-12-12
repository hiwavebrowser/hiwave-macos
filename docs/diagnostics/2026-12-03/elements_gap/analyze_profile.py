"""Per Census2x phase: the engine's stage split (Frame stages lines), host call rows, hold lines,
and (hooks run) the page's per-phase work counters.

    python3 analyze_profile.py <timed run dir> [<hooks run dir>]
"""
import json, re, sys

FS = re.compile(r'Frame stages ((?:[a-z_]+=[-0-9.]+ ?)+)')
HOST = re.compile(r'Host calls turn=([0-9]+) rows=([A-Za-z0-9_/?:.,-]*)')
HOLD = re.compile(r'(\w+) thread hold entry=(\S+) ms=([0-9]+) (.*)')
KEYS = ['busy_ms', 'script_ms', 'host_ms', 'build_ms', 'layout_ms', 'display_list_ms', 'snapshot_ms', 'svg_ms', 'render_ms', 'other_ms']


def load(d):
    meta = json.load(open(d + '/meta.json'))
    lines = [json.loads(l) for l in open(d + '/stderr.jsonl')]
    return meta, lines


def phases(meta):
    spans = {}
    for e in meta['events']:
        if e.get('event') == 'c2x-edge':
            spans.setdefault(e['span'], {})[e['edge']] = (e['t_abs'], e.get('ms'))
    out = [(k, v['start'][0], v['end'][0], v['end'][1]) for k, v in spans.items() if 'start' in v and 'end' in v]
    return sorted(out, key=lambda x: x[1])


def turns(lines):
    out = []
    for t, line in lines:
        m = FS.search(line)
        if m:
            kv = dict(x.split('=') for x in m.group(1).split())
            out.append((t, {k: float(v) for k, v in kv.items()}))
    return out


def host_rows(lines):
    """[(t, {name: (calls, ms)})] cumulative."""
    out = []
    for t, line in lines:
        m = HOST.search(line)
        if m:
            rows = {}
            for r in m.group(2).split(','):
                if not r:
                    continue
                name, calls, ms = r.rsplit(':', 2)
                rows[name] = (int(calls), float(ms))
            out.append((t, rows))
    return out


def assign(ph, ts):
    """Each turn to the phase whose (start, end] holds its arrival; a turn between one phase's end
    and the next one's start is the tail of the earlier phase. Turns before the first phase: 'pre'."""
    got = {}
    for t, d in ts:
        name = 'pre'
        for k, s, e, ms in ph:
            if t > s:
                name = k
        if ph and t > ph[-1][2] + 0.5:
            name = 'post'
        acc = got.setdefault(name, {'turns': 0})
        acc['turns'] += 1
        for k in KEYS + ['host_calls', 'renders']:
            acc[k] = acc.get(k, 0) + d.get(k, 0)
    return got


def main():
    d = sys.argv[1]
    meta, lines = load(d)
    ph = phases(meta)
    ts = turns(lines)
    got = assign(ph, ts)
    print('== %s (%d turns, %d phases)' % (meta['file'], len(ts), len(ph)))
    print('%-14s %9s %6s | %s' % ('phase', 'page ms', 'turns', ' '.join('%9s' % k.replace('_ms', '') for k in KEYS)))
    for k, s, e, ms in ph + [('post', 0, 0, None)]:
        g = got.get(k)
        if not g:
            print('%-14s %9s %6s' % (k, '%.1f' % ms if ms is not None else '-', 0))
            continue
        print('%-14s %9s %6d | %s' % (k, '%.1f' % ms if ms is not None else '-', g['turns'], ' '.join('%9.1f' % g.get(x, 0) for x in KEYS)))
    if 'pre' in got:
        g = got['pre']
        print('%-14s %9s %6d | %s' % ('pre', '-', g['turns'], ' '.join('%9.1f' % g.get(x, 0) for x in KEYS)))
    for t, line in lines:
        m = HOLD.search(line)
        if m:
            print('HOLD', m.group(1), m.group(2), m.group(3), m.group(4)[:300])
    hr = host_rows(lines)
    if hr:
        # host rows per phase: cumulative snapshot at or after each phase's end less the one before its start
        def snap(t):
            best = None
            for tt, rows in hr:
                if tt <= t:
                    best = rows
            return best or {}
        print('-- host calls by phase (cumulative rows are printed every 5 turns: phase bounds are approximate)')
        for k, s, e, ms in ph:
            a, b = snap(s), snap(e + 0.3)
            diff = sorted(((n, b[n][0] - a.get(n, (0, 0))[0], b[n][1] - a.get(n, (0, 0))[1]) for n in b), key=lambda x: -x[2])
            top = [x for x in diff if x[2] >= 1.0][:8]
            if top:
                print('  %-14s %s' % (k, ', '.join('%s %d calls %.0f ms' % x for x in top)))
    if len(sys.argv) > 2:
        hm, _ = load(sys.argv[2])
        rec = None
        for e in hm['events']:
            if e.get('event') == 'c2x-run' or (isinstance(e.get('record'), dict)):
                rec = e.get('record', e)
        rec = rec or hm.get('result')
        c = (rec or {}).get('counters')
        print('-- work counters by phase (hooks run)')
        if not c:
            print('  none found; record keys: %s' % (sorted((rec or {}).keys())))
        else:
            keys = list(next(iter(c.values())).keys())
            print('  %-14s %s' % ('phase', ' '.join('%14s' % k[:14] for k in keys)))
            for p, v in c.items():
                print('  %-14s %s' % (p, ' '.join('%14d' % v.get(k, 0) for k in keys)))


if __name__ == '__main__':
    main()
