//! Multi-slot asynchronous GPU-to-CPU staging readback ring buffer.
//!
//! Cycles `1..=4` `MAP_READ | COPY_DST` staging buffers in FIFO order so GPU
//! command execution and PCIe/unified-memory readback overlap with CPU scene
//! evaluation and PNG/WebP/video encoding on subsequent frames.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use animatix::timeline::SceneDimensions;

use super::RenderedFrame;

/// Default number of staging buffers in the offscreen readback ring.
pub const DEFAULT_READBACK_RING_SLOTS: usize = 3;

/// Minimum supported staging ring depth (strictly synchronous single-slot mode).
pub const MIN_READBACK_RING_SLOTS: usize = 1;

/// Maximum supported staging ring depth.
pub const MAX_READBACK_RING_SLOTS: usize = 4;

struct RingSlot {
    buffer: wgpu::Buffer,
    in_flight: Arc<AtomicBool>,
}

/// FIFO ring of `MAP_READ` staging buffers with per-slot in-flight tracking.
pub(super) struct ReadbackRing {
    capacity: usize,
    slots: Vec<RingSlot>,
    next_slot: usize,
    dims: SceneDimensions,
    bytes_per_row: u32,
}

/// RAII reservation of a single staging ring slot before submission commits.
///
/// If encoding or submission fails before [`ReadbackRing::commit`], dropping
/// this guard releases the slot immediately so the ring stays usable.
pub(super) struct AcquiredSlot {
    #[allow(dead_code)]
    slot_index: usize,
    buffer: wgpu::Buffer,
    in_flight: Arc<AtomicBool>,
    committed: bool,
}

impl AcquiredSlot {
    pub(super) fn buffer(&self) -> &wgpu::Buffer {
        &self.buffer
    }
}

impl Drop for AcquiredSlot {
    fn drop(&mut self) {
        if !self.committed {
            self.in_flight.store(false, Ordering::Release);
        }
    }
}

/// Committed GPU readback occupying one slot of [`ReadbackRing`].
#[derive(Debug)]
pub(super) struct PendingGpuReadback {
    buffer: wgpu::Buffer,
    submission: wgpu::SubmissionIndex,
    rx: Receiver<Result<(), wgpu::BufferAsyncError>>,
    in_flight: Arc<AtomicBool>,
    dims: SceneDimensions,
    bytes_per_row: u32,
    #[allow(dead_code)]
    slot_index: usize,
    completed: bool,
}

impl PendingGpuReadback {
    #[cfg(test)]
    pub(super) fn slot_index(&self) -> usize {
        self.slot_index
    }

    /// Wait (if needed) for the eagerly-issued `map_async`, copy pixels into a
    /// CPU RGBA8 buffer, unmap the staging buffer, and release its ring slot.
    pub(super) fn complete(
        mut self,
        device: &wgpu::Device,
        readback_pool: &mut Vec<Arc<Vec<u8>>>,
        max_pool_slots: usize,
    ) -> Result<RenderedFrame, String> {
        let map_result = match self.rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => {
                device
                    .poll(wgpu::PollType::Wait {
                        submission_index: Some(self.submission.clone()),
                        timeout: None,
                    })
                    .map_err(|err| format!("Failed to poll GPU device: {err}"))?;
                self.rx.recv().map_err(|err| format!("Failed to receive mapped frame: {err}"))?
            },
            Err(TryRecvError::Disconnected) => {
                return Err("Failed to receive mapped frame: callback channel disconnected".into());
            },
        };
        map_result.map_err(|err| format!("Failed to map preview frame: {err}"))?;

        let dims = self.dims;
        let data = self
            .buffer
            .slice(..)
            .get_mapped_range()
            .map_err(|err| format!("Failed to map preview frame: {err}"))?;

        let byte_len = (dims.width as usize)
            .checked_mul(dims.height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| "Readback frame buffer size overflow".to_string())?;
        // Reuse any unreferenced CPU allocation from the bounded pool.
        let mut rgba =
            if let Some(idx) = readback_pool.iter().position(|buf| Arc::strong_count(buf) == 1) {
                let mut prev = readback_pool.swap_remove(idx);
                let vec = Arc::get_mut(&mut prev).expect("strong_count == 1 checked above");
                vec.resize(byte_len, 0);
                prev
            } else {
                Arc::new(vec![0; byte_len])
            };

        {
            let rgba_mut = Arc::get_mut(&mut rgba).expect("unique allocation");
            let row_bytes = dims.width as usize * 4;
            let stride = self.bytes_per_row as usize;
            if stride == row_bytes {
                rgba_mut.copy_from_slice(&data[..byte_len]);
            } else {
                for y in 0..dims.height as usize {
                    let src_row = &data[y * stride..y * stride + row_bytes];
                    let dst_row = &mut rgba_mut[y * row_bytes..(y + 1) * row_bytes];
                    dst_row.copy_from_slice(src_row);
                }
            }
        }
        drop(data);

        self.buffer.unmap();
        self.in_flight.store(false, Ordering::Release);
        self.completed = true;

        // Keep a bounded pool of recent allocations so pipelined consumers recycle buffers.
        if readback_pool.len() < max_pool_slots {
            readback_pool.push(Arc::clone(&rgba));
        }

        Ok(RenderedFrame {
            width: dims.width,
            height: dims.height,
            rgba,
        })
    }
}

impl Drop for PendingGpuReadback {
    fn drop(&mut self) {
        if !self.completed {
            // Unmapping cancels any pending `map_async` or releases a completed
            // mapping so the staging buffer can be reused cleanly after errors
            // or cancellation.
            self.buffer.unmap();
            self.in_flight.store(false, Ordering::Release);
        }
    }
}

impl ReadbackRing {
    pub(super) fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.clamp(MIN_READBACK_RING_SLOTS, MAX_READBACK_RING_SLOTS),
            slots: Vec::new(),
            next_slot: 0,
            dims: SceneDimensions {
                width: 0,
                height: 0,
            },
            bytes_per_row: 0,
        }
    }

    pub(super) fn capacity(&self) -> usize {
        self.capacity
    }

    pub(super) fn set_capacity(&mut self, slots: usize) -> bool {
        let clamped = slots.clamp(MIN_READBACK_RING_SLOTS, MAX_READBACK_RING_SLOTS);
        if clamped == self.capacity {
            return false;
        }
        self.capacity = clamped;
        self.slots.clear();
        self.next_slot = 0;
        true
    }

    pub(super) fn matches(&self, dims: SceneDimensions, bytes_per_row: u32) -> bool {
        self.dims == dims
            && self.bytes_per_row == bytes_per_row
            && self.slots.len() == self.capacity
    }

    pub(super) fn in_flight_count(&self) -> usize {
        self.slots.iter().filter(|slot| slot.in_flight.load(Ordering::Acquire)).count()
    }

    pub(super) fn ensure_allocated(
        &mut self,
        device: &wgpu::Device,
        dims: SceneDimensions,
        bytes_per_row: u32,
    ) {
        if self.matches(dims, bytes_per_row) {
            return;
        }
        if self.in_flight_count() > 0 {
            self.drain(device);
        }
        let byte_size = u64::from(bytes_per_row) * u64::from(dims.height);
        self.slots = (0..self.capacity)
            .map(|i| RingSlot {
                buffer: device.create_buffer(&wgpu::BufferDescriptor {
                    size: byte_size,
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    label: Some(&format!("Animatix Offscreen Readback Ring Slot {i}")),
                    mapped_at_creation: false,
                }),
                in_flight: Arc::new(AtomicBool::new(false)),
            })
            .collect();
        self.next_slot = 0;
        self.dims = dims;
        self.bytes_per_row = bytes_per_row;
    }

    /// Reserve the next FIFO slot in the ring. Returns an error if all slots
    /// are still occupied by uncompleted [`PendingGpuReadback`] handles.
    pub(super) fn acquire(&mut self) -> Result<AcquiredSlot, String> {
        if self.slots.is_empty() {
            return Err("Missing offscreen readback buffer".to_string());
        }
        let slot_index = self.next_slot % self.slots.len();
        let slot = &self.slots[slot_index];
        if slot
            .in_flight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(format!(
                "Readback ring slot {slot_index} is still in flight (capacity {})",
                self.capacity
            ));
        }
        Ok(AcquiredSlot {
            slot_index,
            buffer: slot.buffer.clone(),
            in_flight: Arc::clone(&slot.in_flight),
            committed: false,
        })
    }

    /// Finalize a submitted readback: advance the FIFO cursor, eagerly request
    /// `MapMode::Read`, and issue a non-blocking poll so readback overlaps with
    /// subsequent CPU/GPU work.
    pub(super) fn commit(
        &mut self,
        mut acquired: AcquiredSlot,
        submission: wgpu::SubmissionIndex,
        device: &wgpu::Device,
        dims: SceneDimensions,
        bytes_per_row: u32,
    ) -> PendingGpuReadback {
        acquired.committed = true;
        let slot_index = acquired.slot_index;
        if !self.slots.is_empty() {
            self.next_slot = (slot_index + 1) % self.slots.len();
        }
        let buffer = acquired.buffer.clone();
        let in_flight = Arc::clone(&acquired.in_flight);

        let (tx, rx) = mpsc::channel();
        buffer.slice(..).map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
        let _ = device.poll(wgpu::PollType::Poll);

        PendingGpuReadback {
            buffer,
            submission,
            rx,
            in_flight,
            dims,
            bytes_per_row,
            slot_index,
            completed: false,
        }
    }

    /// Wait for all submitted GPU work on `device` to complete.
    pub(super) fn drain(&self, device: &wgpu::Device) {
        let _ = device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });
    }
}
