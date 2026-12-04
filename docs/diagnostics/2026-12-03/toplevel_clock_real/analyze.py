"""Skew per phase from a stamps.jsonl: page clock (p) against Date.now (d) and server arrival."""
import json, sys
lines = [l for l in (json.loads(x) for x in open(sys.argv[1])) if 'phase' in l]
for label in sorted({l['label'] for l in lines}):
    ls = [l for l in lines if l['label'] == label]
    s0 = ls[0]
    print('== %s' % label)
    print('  server check: %-8s %9s %9s %9s  %s' % ('stamp', 'page p', 'Date d', 'server', 'p - server'))
    for l in ls:
        srv = l['arrived_ms'] - s0['arrived_ms']
        print('                %-8s %9.1f %9.1f %9.1f  %+8.1f' % (l['phase'], l['p'] - s0['p'], l['d'] - s0['d'], srv, (l['p'] - s0['p']) - srv))
    last = [l for l in ls if l.get('last')]
    if not last: print('  (no final rows)'); continue
    rows = last[0]['rows']
    def span(rs):
        return rs[-1]['p'] - rs[0]['p'], rs[-1]['d'] - rs[0]['d']
    for phase in ('early', 'frames', 'heavy'):
        rs = [r for r in rows if r['phase'] == phase]
        if len(rs) < 2: continue
        dp, dd = span(rs)
        ts = rs[-1]['ts'] - rs[0]['ts']
        n = len(rs) - 1
        print('  %-7s %3d frames: perf %8.1f ms, rAF ts %8.1f, Date %7.0f ms; perf-Date %+7.1f ms (%+.2f ms/frame), ratio %.3f'
              % (phase, n, dp, ts, dd, dp - dd, (dp - dd) / n, dp / dd if dd else float('nan')))
    b0 = [r for r in rows if r['phase'] == 'busy']; b1 = [r for r in rows if r['phase'] == 'busy-end']
    dps = [e['p'] - s['p'] for s, e in zip(b0, b1)]; dds = [e['d'] - s['d'] for s, e in zip(b0, b1)]
    if dps: print('  busy    100 ms spins: perf %s; Date %s' % (['%.1f' % x for x in dps], dds))
    t = [r for r in rows if r['phase'] == 'timeout']
    if len(t) > 1:
        print('  timeout setTimeout(100) gaps: perf %s; Date %s' % (['%.1f' % (b['p'] - a['p']) for a, b in zip(t, t[1:])], [b['d'] - a['d'] for a, b in zip(t, t[1:])]))
    print('  whole run: perf %.1f ms vs Date %d ms (perf-Date %+.1f)' % (rows[-1]['p'] - rows[0]['p'], rows[-1]['d'] - rows[0]['d'], (rows[-1]['p'] - rows[0]['p']) - (rows[-1]['d'] - rows[0]['d'])))
