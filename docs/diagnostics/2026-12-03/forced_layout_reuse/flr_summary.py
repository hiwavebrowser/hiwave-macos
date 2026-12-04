"""FORCED-LAYOUT-REUSE: the c2x elements mutate phases per run (page ms, build/layout ms) and their
work counters, plus each run's forced_reuse outcomes. Usage: flr_summary.py <run dir>..."""
import re, subprocess, sys, os
here = os.path.dirname(os.path.abspath(__file__))
PH = ['mutate-toggle', 'mutate-append', 'mutate-text', 'mutate-remove']
for d in sys.argv[1:]:
    out = subprocess.run([sys.executable, os.path.join(here, 'analyze_profile.py'), d, d], capture_output=True, text=True).stdout
    rows = {}
    for line in out.splitlines():
        parts = line.split()
        if parts and parts[0] in PH:
            if '|' in parts:
                rows.setdefault(parts[0], {})['stage'] = (float(parts[1]), float(parts[7]), float(parts[8]))
            elif len(parts) == 15:
                rows.setdefault(parts[0], {})['ctr'] = tuple(int(x) for x in (parts[7], parts[8], parts[9], parts[10]))
    reuse = re.findall(r'forced_reuse=([a-z_:]+)', open(os.path.join(d, 'stderr.jsonl')).read())
    print('==', os.path.basename(d), 'reuse:', ','.join(reuse))
    for p in PH:
        r = rows.get(p, {})
        st = r.get('stage', ('-', '-', '-')); c = r.get('ctr', ('-',) * 4)
        print(f'  {p:14} page={st[0]:>7} build={st[1]:>6} layout={st[2]:>6} | recalcs={c[0]} restyled={c[1]} passes={c[2]} boxes={c[3]}')
