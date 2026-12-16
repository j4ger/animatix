//! Pure-Rust GPU readback validation, compaction, summary, JSON error escaping,
//! and in-flight RAII guard. Compiled on all targets so unit tests run natively.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Alignment requirement for `wgpu::CommandEncoder::copy_texture_to_buffer`.
pub const COPY_BYTES_PER_ROW_ALIGNMENT: u32 = 256;

/// RAII guard preventing overlapping async GPU readbacks on one player.
#[derive(Debug)]
pub struct ReadbackFlightGuard {
    in_flight: Arc<AtomicBool>,
}

impl ReadbackFlightGuard {
    /// Acquire the in-flight slot if idle, returning `None` when another
    /// readback is already active.
    pub fn try_acquire(in_flight: &Arc<AtomicBool>) -> Option<Self> {
        in_flight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Self {
                in_flight: Arc::clone(in_flight),
            })
    }
}

impl Drop for ReadbackFlightGuard {
    fn drop(&mut self) {
        self.in_flight.store(false, Ordering::Release);
    }
}

/// Checked buffer geometry for an RGBA8 offscreen readback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadbackGeometry {
    pub width: u32,
    pub height: u32,
    pub bytes_per_row: u32,
    pub buffer_size: u64,
}

/// Validate readback timestamp before rendering.
pub fn validate_readback_time(time_s: f64) -> Result<(), String> {
    if !time_s.is_finite() {
        return Err("readback time must be a finite number".to_string());
    }
    Ok(())
}

/// Validate scene dimensions and compute aligned staging-buffer geometry using
/// checked arithmetic so malformed sizes never overflow or panic.
pub fn validate_readback_geometry(width: u32, height: u32) -> Result<ReadbackGeometry, String> {
    if width == 0 || height == 0 {
        return Err(format!("invalid readback dimensions: {width}x{height}"));
    }
    let unpadded = width
        .checked_mul(4)
        .ok_or_else(|| format!("readback row stride overflow for width {width}"))?;
    let align_minus_one = COPY_BYTES_PER_ROW_ALIGNMENT - 1;
    let bytes_per_row = unpadded
        .checked_add(align_minus_one)
        .map(|v| v & !align_minus_one)
        .ok_or_else(|| format!("readback alignment overflow for width {width}"))?;
    let buffer_size = u64::from(bytes_per_row)
        .checked_mul(u64::from(height))
        .filter(|&size| size > 0)
        .ok_or_else(|| format!("readback buffer size overflow for {width}x{height}"))?;
    Ok(ReadbackGeometry {
        width,
        height,
        bytes_per_row,
        buffer_size,
    })
}

fn validate_mapped_slice(
    data_len: usize,
    width: u32,
    height: u32,
    bytes_per_row: u32,
) -> Result<(usize, usize, usize), String> {
    if width == 0 || height == 0 {
        return Err(format!("invalid readback dimensions: {width}x{height}"));
    }
    let row_bytes = (width as usize)
        .checked_mul(4)
        .ok_or_else(|| "readback row size overflow".to_string())?;
    let stride = bytes_per_row as usize;
    if stride < row_bytes {
        return Err(format!(
            "readback bytes_per_row ({stride}) is smaller than row bytes ({row_bytes})"
        ));
    }
    let height_usize = height as usize;
    let min_required = stride
        .checked_mul(height_usize - 1)
        .and_then(|offset| offset.checked_add(row_bytes))
        .ok_or_else(|| "readback buffer length overflow".to_string())?;
    if data_len < min_required {
        return Err(format!(
            "mapped readback buffer too small: got {data_len} bytes, need at least {min_required}"
        ));
    }
    Ok((row_bytes, stride, height_usize))
}

/// Drop 256-byte row alignment padding so the caller receives tightly packed
/// `width * height * 4` RGBA bytes without any panicking slice indexing.
pub fn compact_rgba(
    data: &[u8],
    width: u32,
    height: u32,
    bytes_per_row: u32,
) -> Result<Vec<u8>, String> {
    let (row_bytes, stride, height_usize) =
        validate_mapped_slice(data.len(), width, height, bytes_per_row)?;
    let total = row_bytes
        .checked_mul(height_usize)
        .ok_or_else(|| "compacted RGBA buffer size overflow".to_string())?;
    let mut out = Vec::with_capacity(total);
    for y in 0..height_usize {
        let start = y * stride;
        let end = start + row_bytes;
        let row = data.get(start..end).ok_or_else(|| format!("readback row {y} out of bounds"))?;
        out.extend_from_slice(row);
    }
    Ok(out)
}

/// Compute per-pixel sample statistics over a mapped readback buffer as JSON
/// without panicking on short or malformed buffers.
pub fn summarize_pixels(
    data: &[u8],
    width: u32,
    height: u32,
    bytes_per_row: u32,
) -> Result<String, String> {
    let (_, stride, height_usize) =
        validate_mapped_slice(data.len(), width, height, bytes_per_row)?;
    let mut samples = 0u64;
    let mut sum = [0u64; 3];
    let mut distinct = HashSet::new();
    let sample_step = 8usize;
    let width_usize = width as usize;

    for y in (0..height_usize).step_by(sample_step) {
        let row_start = y * stride;
        for x in (0..width_usize).step_by(sample_step) {
            let px_start = row_start + x * 4;
            let px = data
                .get(px_start..px_start + 4)
                .ok_or_else(|| format!("readback pixel ({x}, {y}) out of bounds"))?;
            sum[0] += u64::from(px[0]);
            sum[1] += u64::from(px[1]);
            sum[2] += u64::from(px[2]);
            distinct.insert((px[0] >> 3, px[1] >> 3, px[2] >> 3));
            samples += 1;
        }
    }
    if samples == 0 {
        return Ok(format_readback_error("no samples"));
    }
    let avg = [sum[0] / samples, sum[1] / samples, sum[2] / samples];
    Ok(format!(
        "{{\"avg\":[{},{},{}],\"distinct\":{},\"samples\":{},\"width\":{},\"height\":{}}}",
        avg[0],
        avg[1],
        avg[2],
        distinct.len(),
        samples,
        width,
        height
    ))
}

/// Format an error message as a valid JSON payload `{"error":"..."}`.
pub fn format_readback_error(message: &str) -> String {
    let mut escaped = String::with_capacity(message.len() + 14);
    escaped.push_str("{\"error\":\"");
    for ch in message.chars() {
        match ch {
            '"' => escaped.push_str("\\\""),
            '\\' => escaped.push_str("\\\\"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write as _;
                let _ = write!(escaped, "\\u{:04x}", c as u32);
            },
            c => escaped.push(c),
        }
    }
    escaped.push_str("\"}");
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flight_guard_blocks_overlap_and_releases_on_drop() {
        let in_flight = Arc::new(AtomicBool::new(false));
        let guard = ReadbackFlightGuard::try_acquire(&in_flight).expect("first acquire succeeds");
        assert!(
            ReadbackFlightGuard::try_acquire(&in_flight).is_none(),
            "overlap must be blocked"
        );
        drop(guard);
        assert!(
            ReadbackFlightGuard::try_acquire(&in_flight).is_some(),
            "slot must be released on drop"
        );
    }

    #[test]
    fn geometry_validation_aligns_rows_and_rejects_invalid_sizes() {
        let g = validate_readback_geometry(10, 5).unwrap();
        assert_eq!(g.bytes_per_row, 256);
        assert_eq!(g.buffer_size, 1280);

        let g2 = validate_readback_geometry(64, 2).unwrap();
        assert_eq!(g2.bytes_per_row, 256);
        assert_eq!(g2.buffer_size, 512);

        assert!(validate_readback_geometry(0, 10).is_err());
        assert!(validate_readback_geometry(10, 0).is_err());
        assert!(validate_readback_geometry(u32::MAX, 1).is_err());
        assert!(validate_readback_time(f64::NAN).is_err());
        assert!(validate_readback_time(f64::INFINITY).is_err());
        assert!(validate_readback_time(0.5).is_ok());
    }

    #[test]
    fn compact_and_summarize_handle_padded_and_short_buffers_without_panicking() {
        let bytes_per_row = 256u32;
        let mut padded = vec![0u8; bytes_per_row as usize * 2];
        padded[0..8].copy_from_slice(&[10, 20, 30, 255, 40, 50, 60, 255]);
        padded[256..264].copy_from_slice(&[70, 80, 90, 255, 100, 110, 120, 255]);

        let compact = compact_rgba(&padded, 2, 2, bytes_per_row).unwrap();
        assert_eq!(
            compact,
            vec![
                10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 100, 110, 120, 255
            ]
        );

        let summary = summarize_pixels(&padded, 2, 2, bytes_per_row).unwrap();
        assert_eq!(summary, r#"{"avg":[10,20,30],"distinct":1,"samples":1,"width":2,"height":2}"#);

        // Short buffers and under-sized strides return Err instead of panicking.
        assert!(compact_rgba(&padded[..100], 2, 2, bytes_per_row).is_err());
        assert!(summarize_pixels(&padded[..100], 2, 2, bytes_per_row).is_err());
        assert!(compact_rgba(&padded, 2, 2, 4).is_err());
    }

    #[test]
    fn format_readback_error_escapes_json_special_chars() {
        assert_eq!(
            format_readback_error("bad \"quote\" \\ line\n\t\x07"),
            r#"{"error":"bad \"quote\" \\ line\n\t\u0007"}"#
        );
    }
}
