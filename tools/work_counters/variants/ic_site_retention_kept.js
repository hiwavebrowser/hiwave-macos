// SENSITIVITY VARIANT of ../ic_site_retention.js (not in the gate's input set): each of the 64
// read sites keeps, on purpose and strongly, the prototype of the first object it read, as #1532's
// sites kept their first shape and with it that shape's prototype. Same rounds, same sum. Run it
// through `jsbench --work-counters` beside the input itself: gc_final_live_bytes must rise by about
// the 64 kept prototypes and their 2,000-object payloads. If it does not, the input cannot see a
// #1532-class leak. HiWave's own; no page content.
class Benchmark {
    constructor() {
        this.readers = [];
        for (let i = 0; i < 64; i++) {
            const read = new Function("o", "return o.x;");
            let first = null;   // what this site keeps: the first prototype it saw
            this.readers.push(function (o) {
                if (first === null)
                    first = Object.getPrototypeOf(o);
                return read(o);
            });
        }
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
