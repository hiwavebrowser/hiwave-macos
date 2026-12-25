# Patch: an ArrayBuffer's bytes are charged to the collector (`gc-buffer-bytes`)

**Why.** The bytes of an `ArrayBuffer` are malloc outside the collector's boxes. The collector
counted the box (about a hundred bytes) and not the bytes, so dropped buffers waited until a page's
small objects alone passed the threshold. `gc-external-bytes` gave boa_gc a charge for such memory
and used it for compiled code and source text; this uses it for buffers.

**What.**
- `builtins/array_buffer/mod.rs`: `ArrayBuffer::data` is `ChargedBytes`, the bytes and their
  `boa_gc::ExternalBytes` in one value, so no path can part them. Every maker goes through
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

**Not charged, on purpose.** Bytes the host owns (`arraybuffer-external-bytes`, a
`WebAssembly.Memory`): they live in the realm's wasm store until the realm is dropped, so a
collection cannot free them, and counting them as live would only raise the threshold. The host's
own stores (blob URLs, canvas bitmaps) are not collected memory either.

**Tests.** `crates/rustkit-js/tests/array_buffer_peak.rs` (24 dropped buffers of 15 MiB stay under a
96 MiB peak; 200 kept ones cause at most 8 collections), `array_buffer_charge.rs` (each operation's
charge) and `crates/rustkit-bindings/tests/buffer_charge.rs` (the web APIs).
