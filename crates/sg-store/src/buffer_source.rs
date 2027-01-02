//! Borrow only the visible bytes of a live BufferSource, without invoking user properties, and create
//! non-transferable borrowed bytes views over externally owned storage (such as `WebAssembly.Memory`).
use crate::{HeapStore, BYTES_KIND};
use sg_heap::BorrowedSpan;
use sg_vm::{Class, Halt, Local, Scope};

impl HeapStore {
    /// Creates a non-transferable `BYTES_KIND` value viewing externally owned storage in `span` (for example,
    /// `WebAssembly.Memory.buffer`). Automatically appears detached once `span`'s [`sg_heap::BorrowedGuard`] is
    /// dropped or detached.
    pub fn borrow_bytes<'s>(cx: &'s Scope<'_, Self>, span: BorrowedSpan) -> Result<Local<'s>, Halt> {
        let value = {
            let scope = cx.store().heap.scope();
            let bytes = scope.borrow_bytes(BYTES_KIND, span).map_err(|_| Halt::Unsupported("out of memory"))?;
            scope.get(bytes)
        };
        cx.root_value(value)
    }

    /// No SG allocation, mutation, collection or JS re-entry inside the callback.
    /// The slice cannot escape the borrow. Non-buffers and unavailable views return None.
    pub fn with_buffer_source<R>(
        cx: &Scope<'_, Self>,
        value: Local,
        read: impl FnOnce(&[u8]) -> R,
    ) -> Result<Option<R>, Halt> {
        if !cx.is_object(value) {
            return Ok(None);
        }
        let class = cx.class(value);
        let (bytes, offset, length) = match class {
            Class::ArrayBuffer | Class::SharedArrayBuffer => {
                let bytes = cx.slot(value, 0)?;
                let info = cx.bytes_info(bytes);
                if info.detached {
                    return Ok(None);
                }
                (bytes, 0, info.length)
            }
            Class::DataView => {
                let Some(view) = cx.data_view(value) else { return Ok(None) };
                (cx.slot(value, sg_vm::typed::slots::BYTES)?, view.offset, view.length)
            }
            _ => {
                let Some(view) = cx.view(value) else { return Ok(None) };
                let Some(width) = class.element_size() else { return Ok(None) };
                (cx.slot(value, sg_vm::typed::slots::BYTES)?, view.offset, view.length * u64::from(width))
            }
        };
        cx.charge((length / 64 + 1) as u32)?;
        Ok(cx.store().heap.lend_bytes(cx.peek(bytes), offset, length, read))
    }
}
