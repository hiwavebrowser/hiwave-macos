//! Borrow only the visible bytes of a live BufferSource, without invoking user properties.
use crate::HeapStore;
use sg_vm::{Class, Halt, Local, Scope};

impl HeapStore {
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
            Class::ArrayBuffer => {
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
