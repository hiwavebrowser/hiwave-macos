// Only the eight bytes within each view form a valid module.
(function () {
    const w = WebAssembly;
    const data = new Uint8Array([255,255,0,97,115,109,1,0,0,0,255,255]);
    const buf = data.buffer;
    const view = new Uint8Array(buf, 2, 8);
    const dv = new DataView(buf, 2, 8);
    const wide = new Uint16Array(buf, 2, 4);
    const plain = buf.slice(2, 10);
    let copies = 0;
    function unexpected() { copies++; throw new Error('slice'); }
    buf.slice = unexpected;
    plain.slice = unexpected;
    function attempt(f) {
        try { return f(); } catch (e) { return e.name; }
    }
    const results = [plain, view, dv, wide].map(x => attempt(() =>
        w.validate(x) && new w.Module(x) instanceof w.Module));
    results.push(copies, attempt(() => w.validate(data)));
    results.push(attempt(() => w.validate(dv)), attempt(() => new w.Module(dv) instanceof w.Module));
    const module = attempt(() => new w.Module(view));
    data.fill(0);
    results.push(attempt(() => w.validate(view)), attempt(() => new w.Instance(module) instanceof w.Instance));
    buf.transfer();
    results.push(attempt(() => w.validate(view)), attempt(() => w.validate(dv)), attempt(() => w.validate(buf)), attempt(() => new w.Module(view)), attempt(() => new w.Module(buf)));
    return JSON.stringify(results);
})
