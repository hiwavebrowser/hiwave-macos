# Portable HiWave math kernels: before and after

Measured on 2026-12-28 on an Apple M2 Max, rustc 1.91.0, `--release` (`opt-level = 3`, no LTO).
Chrome for Testing 148.0.7778.216 is the language oracle for the `sg_chrome148` Math lists.
Accuracy is against mpmath 1.4.1 at 220 bits.

**Before** is `develop` at `070055471`: landed HiWave `sin`/`cos`, V8/fdlibm translations for the
other approximated `Math` functions, the platform library for `tanh` and `pow`, Rust's `f64::parse`
for `StringToNumber`, and `powf` for sRGB.

**After** is this branch: every one of those paths is an original `hiwave-math` kernel. No FMA.
Same bits on aarch64 and x86_64 by construction (plain `f64` arithmetic).

## Speed

Median of 3 interleaved runs. Each call walks a 1999-value table. Times are nanoseconds per call.

| Kernel | Before (ns) | After (ns) | Before path |
|---|---:|---:|---|
| `sin` | 16.10 | 16.12 | landed HiWave |
| `cos` | 15.58 | 15.44 | landed HiWave |
| `tan` | 14.25 | 29.92 | fdlibm |
| `exp` | 5.83 | 12.37 | fdlibm |
| `log` | 6.12 | 13.42 | fdlibm |
| `atan` | 5.60 | 7.12 | fdlibm |
| `asin` | 6.33 | 11.77 | fdlibm |
| `sinh` | 10.68 | 15.62 | fdlibm |
| `tanh` | 3.30 | 15.80 | platform |
| `cbrt` | 3.61 | 15.76 | fdlibm |
| `hypot` | 3.52 | 7.13 | fdlibm |
| `pow` | 8.40 | 38.82 | platform |
| parse `"123.456789"` | 9.50 | 16.07 | Rust `parse` |
| parse `"12345678901234567890"` | 31.30 | 37.71 | Rust `parse` |
| sRGB to linear (`0.5`) | 7.68 | 40.78 | `powf` |

`sin`/`cos` stay in the same band. The new kernels are original and portable; on this microbench
they are slower than the fdlibm translations and the platform library. Continuous sRGB uses
`pow`, so it pays that cost; the 8-bit table is unchanged in size (256 `f32`s).

A later parse-check run (200 000 calls) agreed with Rust `parse` on the listed edge cases and
5 000 random `:.17e` strings (`bad 0`):

| Input | HiWave (ns) | Rust `parse` (ns) |
|---|---:|---:|
| `"1"` | 5.8 | 4.5 |
| `"1.5"` | 8.5 | 6.5 |
| `"123.456789"` | 16.8 | 9.8 |
| `"1e2"` | 7.8 | 6.3 |
| `"0.1"` | 8.7 | 6.3 |
| `"12345678901234567890"` | 37.5 | 33.5 |

## Accuracy

415 samples: `i * 0.017 - 3.4` for `i = 1..400`, plus `±{1e-20, 1e-8, 0.1, 0.5, 1, 2, 10, 100}`.
`asin` is taken on arguments in `[-1, 1]`. `log` uses `|x|` (and `1e-300` at zero). `pow` is
`(|x|+1)^1.7`. Max ULP is against the correctly rounded exact value.

| Kernel | Before max ULP | After max ULP |
|---|---:|---:|
| `sin` | 0.516 | 0.516 |
| `cos` | 0.500 | 0.500 |
| `tan` | 0.618 | 1.429 |
| `exp` | 0.663 | 0.920 |
| `log` | 0.691 | 0.584 |
| `atan` | 0.679 | 1.539 |
| `asin` | 0.596 | 1.574 |
| `sinh` | 1.169 | 2.585 |
| `tanh` | 0.499 | 1.523 |
| `cbrt` | 0.637 | 1.205 |
| `pow` | 1.886 | 2.457 |

`sin`/`cos` keep the landed ~0.5 ULP bound. `log` is slightly closer to correctly rounded than
fdlibm on this sample. The other new kernels sit within about 1–3 ULP. Chrome 148 Math lists
compare with `near` (a few ULP) and all five lists passed on this Mac.

## Memory

| | Bytes |
|---|---:|
| `develop` fdlibm + glibc sources (including tests) | 121 678 |
| `hiwave-math` crate (sources + `Cargo.toml`) | 103 659 |
| of which `tables.rs` | 47 080 |
| runtime tables: `POW10` 651 × 24 B | 15 624 |
| `LOG_TAB` 65 × 16 B | 1 040 |
| `SRGB8_TO_LINEAR` 256 × 4 B | 1 024 |
| `TWO_OVER_PI` 24 × 8 B | 192 |

The fdlibm folder and the old glibc `sin`/`cos` sources are gone. `StringToNumber` no longer
allocates a `String` to trim ASCII whitespace.

## What was not changed

- `Number.prototype.toFixed` / `toExponential` / `toPrecision` still use the existing exact
  digit expander.
- SVG `getTotalLength` still uses Chrome/Skia chord lengths.
- Layout Bezier flatten already used Wang's formula.
- `ryu-js` `toString`, `Math.sumPrecise`, BigInt Karatsuba, canvas unpremultiply.

## Tests run on this Mac

- `cargo test -p hiwave-math`
- `cargo test -p sg-builtins --lib glibc` (correctly rounded `sin`/`cos` vectors)
- `cargo test -p sg-vm --test vm`
- `cargo test -p sg-vm --test number_text`
- `cargo test -p sg-engine --test sg_chrome148 math`
- `cargo test -p rustkit-css --lib`
- `cargo test -p rustkit-renderer --lib`
- gate 0: `cargo check -p rustkit-engine --features headless` and `cargo check -p hiwave-app`
- `python3 scripts/tests/test_chrome_derived_code.py`
- `python3 scripts/third_party_notices.py --check`

Not run here: the full crate suites, the chrome board, the 19-site A/B, WPT, the real-window
driver, and an x86_64 bit-identity run.
