# ruzstd 0.9.1: dependency admission (ACCEPT-ENCODING 4b)

The new dependency is `ruzstd = { version = "0.9.1", default-features = false, features = ["std"] }`, in
`rustkit-http`, for decoding `Content-Encoding: zstd`.

| Check | Finding |
|---|---|
| What it does | zstd decoder (RFC 8878), pure Rust; decode only, as we use it |
| Licence | MIT; `LICENSE` in the published crate, copyright 2019 Moritz Borcherding. The entry is in THIRD_PARTY_NOTICES.md |
| Source | crates.io `ruzstd-0.9.1.crate`, sha256 `69e4ce4a039f42bf25920b95667e4d789e98749ab11bbb8d2c2936f788421bb5` (matches the index checksum); upstream KillingSpark/zstd-rs |
| Dependencies added | none with these features. `hash` (twox-hash) and `dict_builder` (fastrand) are off |
| Build-time code | no `build.rs`, no procedural macros |
| `unsafe` | 40 lines, all in `decoding/ringbuffer.rs` and `decoding/decode_buffer.rs` (the window's ring buffer copies) |
| Known advisories | RUSTSEC-2024-0400: uninitialised and out-of-bounds read in the ring buffer, patched in 0.7.3. RUSTSEC-2026-0344: decompression bomb, where one block could expand to gigabytes, patched in 0.9.1. 0.9.1 is the floor, so both are fixed |
| MSRV | 1.87, below the pinned toolchain (1.91.0) |
| Use | as part of the Rust standard library's own dependency tree (`rustc-dep-of-std`); 9.1 M downloads for 0.9.1 |

## Bounds in our use (`decode_zstd`, `crates/rustkit-http/src/lib.rs`)

- **Window:** each frame's window is held to 8 MiB (`ZSTD_MAX_WINDOW`, RFC 9659 §3). The decoder checks it
  against the frame header before it allocates. A 16 MiB frame is refused (test
  `content_encoding_decodes_zstd`).
- **Output:** the decoded size is capped by the caller's `max_body` through `take()`, as for gzip and brotli.
  An over-cap body is `BodyTooLarge`.
- **Frames:** frames that follow one another are all decoded, and skippable frames are skipped with a
  bounds check.
- **Checksum:** the content checksum is not verified. The `hash` feature is off, and the same holds for
  the other codings we accept.

## Not done

- No `cargo-deny`, `cargo-audit` or `cargo-vet` on aftermath; none is installed. The advisory check above
  was made by hand against rustsec/advisory-db on 2026-12-16.
- No fuzzing here. Upstream's fuzz targets were not run.
