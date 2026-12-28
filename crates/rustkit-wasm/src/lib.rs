//! WebAssembly for RustKit, on wasmi (WASM W1; see docs/design/WASM-W1.md).
//!
//! Engine configuration, limits and module metadata shared by JS bindings.

// With no JS binding the interpreter helpers are compiled for standalone tests only.
#![cfg_attr(not(any(feature = "boa", feature = "sg")), expect(dead_code, reason = "no JS binding selected"))]

use std::collections::HashMap;
use wasmi::{TrapCode, ValType};

#[cfg(feature = "boa")]
mod boa;
#[cfg(feature = "boa")]
pub use boa::{natives, HostData, WasmRealm};

#[cfg(feature = "sg")]
mod sg;
#[cfg(feature = "sg")]
pub use sg::{sg_natives, SgWasmRealm};

/// The deepest JS <-> wasm nesting before a call throws `RangeError`, as
/// Chrome's stack overflow does (Chrome 148: an unbounded JS <-> wasm
/// recursion is a catchable `RangeError: Maximum call stack size exceeded`).
pub const MAX_NESTING: usize = 256;

/// The most linear memory one realm may allocate (docs/design/WASM-W1.md):
/// past it, `new Memory` is a `RangeError`, as Chrome's is when its own
/// reservation fails.
pub const MAX_REALM_MEMORY: usize = 1 << 30;

/// One page of linear memory.
const PAGE: usize = 65536;

/// Fuel per slice: between slices the turn's interrupt word is checked. About
/// a millisecond of wasmi's loop dispatch at a few hundred million
/// instructions a second, so a stop lands within the watchdog's slack.
const FUEL_SLICE: u64 = 1_000_000;

/// The store's `ResourceLimiter`. W1 memories do not grow
/// (docs/design/WASM-W1.md): the `ArrayBuffer` script holds views a JS-made
/// memory's bytes by pointer, and those must not move while the store lives.
/// Any growth past the current size is refused, which wasm sees as -1; a memory's first allocation
/// (from 0) is allowed within the realm's cap (`MAX_REALM_MEMORY`), which so
/// also bounds the memories wasmi allocates for module-defined memories.
struct Limits {
    allocated: usize,
}

impl wasmi::ResourceLimiter for Limits {
    fn memory_growing(
        &mut self,
        current: usize,
        desired: usize,
        _maximum: Option<usize>,
    ) -> Result<bool, wasmi_core::LimiterError> {
        if current != 0 || desired <= current {
            return Ok(desired <= current);
        }
        if self.allocated.saturating_add(desired) > MAX_REALM_MEMORY {
            return Ok(false);
        }
        self.allocated += desired;
        Ok(true)
    }

    fn table_growing(
        &mut self,
        current: usize,
        desired: usize,
        _maximum: Option<usize>,
    ) -> Result<bool, wasmi_core::LimiterError> {
        // Tables are Vec-backed in wasmi and may grow (within their maximum,
        // which wasmi checks first).
        let _ = (current, desired);
        Ok(true)
    }

    fn instances(&self) -> usize {
        10_000
    }

    fn tables(&self) -> usize {
        10_000
    }

    fn memories(&self) -> usize {
        10_000
    }
}

fn engine() -> wasmi::Engine {
    let mut config = wasmi::Config::default();
    config.consume_fuel(true);
    // Eager compilation keeps compilation costs outside resumable call fuel.
    config.compilation_mode(wasmi::CompilationMode::Eager);
    wasmi::Engine::new(&config)
}

fn validate(engine: &wasmi::Engine, bytes: &[u8]) -> bool {
    wasmi::Module::validate(engine, bytes).is_ok()
}

/// Each exported function's index in the module's function space (its JS
/// `name`, as in Chrome), from the export section (id 7). wasmi 2.0.0 keeps
/// that index private (`ExportType` has only `name` and `ty`), so the section
/// is read here. The bytes were validated by wasmi first; even so every step
/// is bounds-checked, and anything malformed just ends the walk.
fn export_func_indices(bytes: &[u8]) -> HashMap<String, u32> {
    fn leb(b: &[u8], i: &mut usize) -> Option<u32> {
        let (mut r, mut shift) = (0u32, 0u32);
        loop {
            let x = *b.get(*i)?;
            *i += 1;
            if shift >= 32 {
                return None;
            }
            r |= u32::from(x & 0x7f).checked_shl(shift)?;
            if x & 0x80 == 0 {
                return Some(r);
            }
            shift += 7;
        }
    }
    let mut out = HashMap::new();
    let mut i = 8usize;
    while i < bytes.len() {
        let id = bytes[i];
        i += 1;
        let Some(size) = leb(bytes, &mut i) else { break };
        let Some(end) = i.checked_add(size as usize).filter(|&e| e <= bytes.len()) else { break };
        if id == 7 {
            let section = &bytes[i..end];
            let mut j = 0usize;
            let n = leb(section, &mut j).unwrap_or(0);
            for _ in 0..n {
                let Some(len) = leb(section, &mut j) else { break };
                let Some(stop) = j.checked_add(len as usize).filter(|&e| e <= section.len()) else { break };
                let Ok(name) = std::str::from_utf8(&section[j..stop]) else { break };
                j = stop;
                let Some(&kind) = section.get(j) else { break };
                j += 1;
                let Some(index) = leb(section, &mut j) else { break };
                if kind == 0 {
                    out.insert(name.to_string(), index);
                }
            }
            break;
        }
        i = end;
    }
    out
}

fn val_type(name: &str) -> Option<ValType> {
    Some(match name {
        "i32" => ValType::I32,
        "i64" => ValType::I64,
        "f32" => ValType::F32,
        "f64" => ValType::F64,
        _ => return None,
    })
}

/// V8's wording for a trap (Chrome 148: `unreachable` for the instruction).
fn trap_message(code: TrapCode) -> &'static str {
    match code {
        TrapCode::UnreachableCodeReached => "unreachable",
        TrapCode::MemoryOutOfBounds => "memory access out of bounds",
        TrapCode::TableOutOfBounds => "table index is out of bounds",
        // Chrome 148: a null table entry is "null function".
        TrapCode::IndirectCallToNull => "null function",
        TrapCode::BadSignature => "null function or function signature mismatch",
        TrapCode::IntegerDivisionByZero => "divide by zero",
        TrapCode::IntegerOverflow => "divide result unrepresentable",
        TrapCode::BadConversionToInteger => "float unrepresentable in integer range",
        _ => "trap",
    }
}

fn kind_name(ty: &wasmi::ExternType) -> &'static str {
    match ty {
        wasmi::ExternType::Func(_) => "function",
        wasmi::ExternType::Table(_) => "table",
        wasmi::ExternType::Memory(_) => "memory",
        wasmi::ExternType::Global(_) => "global",
    }
}

/// The JS half: a script that evaluates to a function taking the natives
/// object (`natives`) and defining `WebAssembly` on the global object.
/// The embedder evaluates it in the destination realm.
pub const PRELUDE: &str = include_str!("web_wasm.js");

#[cfg(test)]
mod tests {
    use super::export_func_indices;

    const HEADER: [u8; 8] = [0, 97, 115, 109, 1, 0, 0, 0];

    #[test]
    fn validation_uses_the_interpreter_configuration() {
        let engine = super::engine();
        assert!(super::validate(&engine, &HEADER));
        assert!(!super::validate(&engine, &HEADER[..7]));
    }

    #[test]
    fn memory_limit_is_cumulative_and_rejects_relocation() {
        use super::{Limits, MAX_REALM_MEMORY, PAGE};
        use wasmi::ResourceLimiter;

        let mut limits = Limits { allocated: 0 };
        assert!(limits.memory_growing(0, PAGE, None).unwrap());
        assert!(!limits.memory_growing(PAGE, PAGE * 2, None).unwrap());
        assert!(limits.memory_growing(0, MAX_REALM_MEMORY - PAGE, None).unwrap());
        assert!(!limits.memory_growing(0, PAGE, None).unwrap());
    }

    fn with_sections(sections: &[(u8, &[u8])]) -> Vec<u8> {
        let mut out = HEADER.to_vec();
        for (id, body) in sections {
            out.push(*id);
            out.push(body.len() as u8);
            out.extend_from_slice(body);
        }
        out
    }

    #[test]
    fn no_export_section_gives_nothing() {
        assert!(export_func_indices(&with_sections(&[(1, &[1, 0x60, 0, 0])])).is_empty());
    }

    #[test]
    fn a_function_export_and_a_multi_byte_index() {
        // two exports: "a" -> func 3; "bb" -> func 200 (LEB 0xc8 0x01); a memory export skipped
        let exports: &[u8] = &[3, 1, b'a', 0, 3, 2, b'b', b'b', 0, 0xc8, 0x01, 1, b'm', 2, 0];
        let got = export_func_indices(&with_sections(&[(7, exports)]));
        assert_eq!(got.get("a"), Some(&3));
        assert_eq!(got.get("bb"), Some(&200));
        assert_eq!(got.get("m"), None);
    }

    #[test]
    fn a_truncated_section_stops_cleanly() {
        let mut bytes = with_sections(&[(7, &[1, 5, b'a'])]);
        bytes.truncate(bytes.len() - 1);
        assert!(export_func_indices(&bytes).is_empty());
        // A section size past the end.
        let mut lying = HEADER.to_vec();
        lying.extend_from_slice(&[7, 0x7f, 1]);
        assert!(export_func_indices(&lying).is_empty());
    }
}
