(function () {
    const m = new WebAssembly.Memory({initial: 1, maximum: 1});
    const other = new WebAssembly.Memory({initial: 1});
    const untouched = other.buffer;
    const old = m.buffer;
    const view = new Uint8Array(old);
    view[0] = 42;
    const result = [m.grow(0), old.byteLength, view.length, m.buffer === old,
        new Uint8Array(m.buffer)[0], untouched === other.buffer, untouched.byteLength];
    for (const args of [[], [undefined], [-1], [4294967296], [1], [0]]) {
        const before = m.buffer;
        try { result.push(m.grow(...args)); } catch (e) { result.push(e.name); }
        result.push(m.buffer === before, before.byteLength);
    }
    const zero = new WebAssembly.Memory({initial: 0, maximum: 0});
    const first = zero.buffer;
    result.push(zero.grow(0), first === zero.buffer, first.detached);
    return JSON.stringify(result);
})
