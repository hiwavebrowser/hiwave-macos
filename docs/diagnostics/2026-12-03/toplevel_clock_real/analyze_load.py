import json, sys
for line in open(sys.argv[1]):
    o = json.loads(line)
    if 'deadline' not in o: continue
    dl, rf, bo = o['deadline'], o['raf'], o['backoff']
    print('%-22s deadline(1000 ms of perf, setTimeout 16): %4d iterations, perf %7.1f, real %5d ms | raf 60 frames: ts %7.1f ms vs real %5d ms, dt %.1f..%.1f (real dt %d..%d) | setTimeout(500): perf %6.1f, real %4d | whole: perf %7.1f, real %5d'
          % (sys.argv[2] if len(sys.argv) > 2 else o['label'], dl['iterations'], dl['perf_ms'], dl['real_ms'], rf['ts_ms'], rf['real_ms'], rf['dt_min'], rf['dt_max'], rf['real_dt_min'], rf['real_dt_max'], bo['perf_ms'], bo['real_ms'], o['p_end'] - o['p_load'], o['d_end']))
