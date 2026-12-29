// A module defines one memory, exports it twice and reads/writes i32 words.
(function () {
    const W = WebAssembly;
    const module = new W.Module(new Uint8Array([
        0,97,115,109,1,0,0,0,1,15,3,96,1,127,1,127,96,2,127,127,0,
        96,0,1,127,3,5,4,0,1,2,0,5,4,1,1,1,2,7,42,6,4,
        108,111,97,100,0,0,5,115,116,111,114,101,0,1,4,115,105,122,101,0,2,
        4,103,114,111,119,0,3,3,109,101,109,2,0,3,97,108,116,2,0,10,31,
        4,7,0,32,0,40,2,0,11,9,0,32,0,32,1,54,2,0,11,4,0,
        63,0,11,6,0,32,0,64,0,11
    ]));
    const ex = new W.Instance(module).exports;
    const buf = ex.mem.buffer;
    const words = new Int32Array(buf);
    words[0] = 42;
    ex.store(4, -3);
    let transfer;
    try { buf.transfer(); transfer = 'ok'; } catch (e) { transfer = e.name; }
    const other = new W.Instance(module).exports;
    const empty = new W.Instance(new W.Module(new Uint8Array([
        0,97,115,109,1,0,0,0,5,4,1,1,0,0,7,13,3,1,97,2,0,1,98,2,0,1,99,2,0
    ]))).exports;
    return JSON.stringify([ex.mem === ex.alt, buf === ex.alt.buffer, buf.byteLength,
        ex.load(0), words[1], transfer, other.load(0), other.mem !== ex.mem,
        empty.a === empty.b, empty.c.buffer.byteLength]);
})
