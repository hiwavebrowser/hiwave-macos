// P4 counter gate input (tools/work_counters/README.md), for #1532 / #1544 (IC-POLY-REGRESS): dead
// prototypes seen by long-lived inline-cache read sites. A JetStream-style workload for
// `jsbench --work-counters` (crates/rustkit-js/examples/jsbench.rs). HiWave's own; no page content.
//
// 64 read sites, each its own function (its own code block and cache), live as long as the
// benchmark. Each round, every site reads one object whose prototype is fresh and carries a
// payload, then the object and its prototype are dropped; 300 prototype transitions follow (a
// prune of the root shape's transition table, as in crates/rustkit-js/tests/ic_site_retention.rs).
// A site that holds the first shape it saw strongly (#1532) keeps that prototype and its payload
// alive for good: gc_survivor_bytes and gc_peak_survivor_bytes rise. Holding it weakly (#1544, and
// develop before #1532) lets the prune and the next collection free it; `gc_final_live_bytes`
// (one collection after the iterations, the benchmark and its sites still alive) shows the rest.
class Benchmark {
    constructor() {
        this.readers = [];
        for (let i = 0; i < 64; i++)
            this.readers.push(new Function("o", "return o.x;"));
    }

    runIteration() {
        let sum = 0;
        for (let round = 0; round < 4; round++) {
            for (let i = 0; i < this.readers.length; i++) {
                const payload = [];
                for (let k = 0; k < 2000; k++)
                    payload.push({ k: k });
                const o = Object.create({ payload: payload });
                o.x = i;
                sum += this.readers[i](o);
            }
            for (let j = 0; j < 300; j++)
                Object.create({ j: j });
        }
        if (sum !== 4 * (63 * 64 / 2))
            throw new Error("bad sum " + sum);
    }
}
