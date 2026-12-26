// Run the same cases in a browser or a fresh JsRuntime. Modules are supplied by the harness.
(function (imported, own, callback) {
    if (typeof WebAssembly === 'undefined') return 'disabled';
    const W = WebAssembly;
    function attempt(f) {
        try { return f(); } catch (e) { return e.name; }
    }
    const memory = new W.Memory({initial: 1, maximum: 2});
    const ex = new W.Instance(new W.Module(imported), {env: {memory}}).exports;
    const moduleMemory = new W.Instance(new W.Module(own)).exports.mem;
    const view = new Uint8Array(memory.buffer);
    view[0] = 42;
    const before = memory.buffer;
    const zero = memory.grow(0);
    const afterZero = memory.buffer;
    const nested = new W.Instance(new W.Module(callback), {
        env: {f: n => memory.grow(n)}
    }).exports;
    const grow = attempt(() => nested.g(1));
    const current = memory.buffer;
    const failed = attempt(() => memory.grow(2));
    const empty = new W.Memory({initial: 0, maximum: 1});
    const second = new W.Memory({initial: 1, maximum: 2});
    const wasm = new W.Instance(new W.Module(imported), {env: {memory: second}}).exports;
    const old = second.buffer;
    return JSON.stringify({
        exported: attempt(() => moduleMemory.buffer.byteLength),
        zero: [zero, before === afterZero, view.length],
        callback: [grow, afterZero.byteLength, current.byteLength, ex.load(0)],
        failed: [failed, current === memory.buffer, ex.grow(2)],
        empty: [attempt(() => empty.grow(1)), empty.buffer.byteLength],
        instruction: [wasm.grow(1), old.byteLength, second.buffer.byteLength]
    });
})
