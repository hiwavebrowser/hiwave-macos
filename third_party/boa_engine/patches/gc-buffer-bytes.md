# Patch: an ArrayBuffer's bytes are charged to the collector (`gc-buffer-bytes`)

**Why.** The bytes of an `ArrayBuffer` are malloc outside the collector's boxes. The collector
counted the box (about a hundred bytes) and not the bytes, so dropped buffers waited until a page's
small objects alone passed the threshold. `gc-external-bytes` gave boa_gc a charge for such memory
and used it for compiled code and source text; this adds one for buffers, with a limit of its own.

**What.**
- `builtins/array_buffer/mod.rs`: `ArrayBuffer::data` is `ChargedBytes`, the bytes and their
  `boa_gc::BufferBytes` in one value, so no path can part them. Every maker goes through
  `ChargedBytes::new` (`allocate`, `from_data`); `resize` raises the charge; `transfer` moves bytes
  and charge to the new buffer; `detach` hands the bytes to the host and gives the charge back; a
  swept buffer drops both. `ArrayBuffer::vec_mut` is gone: nothing outside may resize the bytes.
- The charge is the longest the buffer has been. A resizable buffer's unused reserve
  (`maxByteLength`) is address space the system has not backed yet, and a shrink returns nothing.
- `builtins/array_buffer/shared.rs`: a `SharedArrayBuffer` object charges its whole block to its
  thread's collector (`SharedArrayBuffer::charged`), since any object on a block can keep it alive.
  Two objects on one block in one thread count it twice; that only makes a collection come sooner.
  A clone (what travels to another thread) is not charged, because the count is per thread and a
  charge has to be given back where it was made.

Typed arrays, `structuredClone`, messages between workers (rebuilt from text on the receiving
thread), response bodies (`__rk.takeBytes`), Blob results and canvas pixels all end in these makers
and need nothing of their own.

**The limit.** Buffers do not count toward the collector's threshold. After a collection that left
`boxes` bytes of boxes and `buffers` bytes of buffers, the next one for buffers runs at `buffers` plus
the larger of 8 x `boxes` (64 to 512 MiB) and half of `buffers` (`buffer_limit` in boa_gc). A
collection walks every live object, so its time follows the boxes. Measured on aftermath (release, CPU
time of the thread) with buffers in the shared threshold, 100 `getImageData` calls of 1920x1080 (830 MB)
in recorded pages: 1.5 ms a collection on an empty page (3 MB of boxes), 9 ms on wikipedia (8 MB), 25 to
57 ms on five others (28 to 63 MB), 5 to 25 collections; a higher floor for the shared threshold (128,
256 MiB) helped the two small heaps and hardly the large ones, whose threshold boxes and compiled code set. So a large heap
lets more dropped bytes wait, and a small one, where a collection is cheap, does not. Kept
buffers do not raise what object garbage may pile up.

**Not charged, on purpose.** Bytes the host owns (`arraybuffer-external-bytes`, a
`WebAssembly.Memory`): they live in the realm's wasm store until the realm is dropped, so a
collection cannot free them, and counting them as live would only raise the limit. The host's
own stores (blob URLs, canvas bitmaps) are not collected memory either.

**Tests.** `crates/rustkit-js/tests/array_buffer_peak.rs` (24 dropped buffers of 15 MiB stay under a
120 MiB peak; 200 kept ones cause at most 8 collections), `array_buffer_charge.rs` (each operation's
charge), `array_buffer_limit.rs` (the limit follows the heap; kept buffers leave the threshold alone) and `crates/rustkit-bindings/tests/buffer_charge.rs` (the web APIs).
