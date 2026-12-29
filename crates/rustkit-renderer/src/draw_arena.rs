//! Pooled vertex/index [`DrawArena`] reusing GPU buffers across frames via `queue.write_buffer`.
//!
//! Previously `DrawArena::upload` allocated fresh Metal `wgpu::Buffer`s with `create_buffer_init`
//! and `clear()` dropped every one after submit. Retaining capacity-sized `COPY_DST | VERTEX |
//! INDEX` buffers in a reusable pool drops steady-state per-frame buffer allocations to zero while
//! trimming unused excess slots after `IDLE_TRIM_FRAMES`.

/// Bytes in the frame's draw arena: buffer `chunk`, `range` within it.
#[derive(Clone)]
pub(crate) struct ArenaSlice {
    pub(crate) chunk: usize,
    pub(crate) range: std::ops::Range<u64>,
}

const MIN_BUFFER_BYTES: u64 = 64 * 1024;
const IDLE_TRIM_FRAMES: u32 = 120;

struct PoolSlot {
    buffer: wgpu::Buffer,
    capacity: u64,
    idle_frames: u32,
}

#[derive(Default)]
pub(crate) struct DrawArena {
    pub(crate) open: Vec<u8>,
    pub(crate) buffers: Vec<wgpu::Buffer>,
    pool: Vec<PoolSlot>,
    /// Number of pool slots already referenced by the currently open (unsubmitted) CommandEncoder.
    /// Incremented per uploaded buffer and reset to 0 only after `queue.submit()` (or discard) so
    /// subsequent passes in the same CommandEncoder never overwrite earlier passes' vertex/index data.
    in_flight_used: usize,
}

impl DrawArena {
    pub(crate) fn push(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bytes: &[u8],
        cap: u64,
    ) -> ArenaSlice {
        // Align each sub-allocation to 4 bytes (wgpu vertex/index buffer alignment requirement).
        let aligned_open = (self.open.len() + 3) & !3;
        if !self.open.is_empty() && (aligned_open + bytes.len()) as u64 > cap {
            self.upload(device, queue);
        } else if aligned_open > self.open.len() {
            self.open.resize(aligned_open, 0);
        }
        let start = self.open.len() as u64;
        self.open.extend_from_slice(bytes);
        ArenaSlice {
            chunk: self.buffers.len(),
            range: start..start + bytes.len() as u64,
        }
    }

    pub(crate) fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        if self.open.is_empty() {
            return;
        }
        // wgpu::Queue::write_buffer requires data length to be a multiple of COPY_BUFFER_ALIGNMENT (4).
        let aligned_len = (self.open.len() + 3) & !3;
        if aligned_len > self.open.len() {
            self.open.resize(aligned_len, 0);
        }
        let needed = self.open.len() as u64;
        let idx = self.in_flight_used;
        self.in_flight_used += 1;

        let reuse = self
            .pool
            .get(idx)
            .is_some_and(|slot| slot.capacity >= needed);
        let buffer = if reuse {
            let slot = &mut self.pool[idx];
            slot.idle_frames = 0;
            queue.write_buffer(&slot.buffer, 0, &self.open);
            slot.buffer.clone()
        } else {
            let alloc_size = needed
                .max(MIN_BUFFER_BYTES)
                .next_power_of_two()
                .max(needed);
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Draw Arena Pooled Buffer"),
                size: alloc_size,
                usage: wgpu::BufferUsages::VERTEX
                    | wgpu::BufferUsages::INDEX
                    | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            queue.write_buffer(&buffer, 0, &self.open);
            let slot = PoolSlot {
                buffer: buffer.clone(),
                capacity: alloc_size,
                idle_frames: 0,
            };
            if idx < self.pool.len() {
                self.pool[idx] = slot;
            } else {
                self.pool.push(slot);
            }
            buffer
        };
        self.buffers.push(buffer);
        self.open.clear();
    }

    /// Clear current pass chunk indices without recycling pool slots (the CommandEncoder is still
    /// open and referencing earlier slots until `queue.submit()`).
    pub(crate) fn clear_pass(&mut self) {
        self.open.clear();
        self.buffers.clear();
    }

    /// Reset after `queue.submit()` (or encoder discard), recycling all pooled GPU buffers for the
    /// next CommandBuffer.
    pub(crate) fn clear(&mut self) {
        let used = self.in_flight_used;
        self.open.clear();
        self.buffers.clear();
        self.in_flight_used = 0;
        for slot in self.pool.iter_mut().skip(used) {
            slot.idle_frames = slot.idle_frames.saturating_add(1);
        }
        while self
            .pool
            .last()
            .is_some_and(|slot| slot.idle_frames >= IDLE_TRIM_FRAMES)
        {
            self.pool.pop();
        }
    }
}
