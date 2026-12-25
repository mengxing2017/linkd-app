use std::{ffi::CStr, time::Instant};

pub const SYNTHETIC_WIDTH: u32 = 1280;
pub const SYNTHETIC_HEIGHT: u32 = 720;
pub const MAX_WIDTH: u32 = 4096;
pub const MAX_HEIGHT: u32 = 2160;
pub const MAX_PACKED_BYTES: usize = 32 * 1024 * 1024;

pub struct Frame {
    pub run: u64,
    pub sequence: u64,
    pub sampled_at: Instant,
    pub image: PackedBgra,
}

#[derive(Debug, PartialEq, Eq)]
pub struct PackedBgra {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl PackedBgra {
    pub fn into_parts(self) -> (u32, u32, Vec<u8>) {
        (self.width, self.height, self.pixels)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum FrameError {
    UnsupportedFormat,
    InvalidDimensions,
    CapacityExceeded,
    InvalidStride,
    TruncatedBuffer,
}

#[derive(Default)]
pub struct LatestFrame {
    run: Option<u64>,
    pending: Option<Frame>,
    newest_sequence: Option<u64>,
    replaced: u64,
}

impl LatestFrame {
    pub fn start(&mut self, run: u64) {
        self.run = Some(run);
        self.pending = None;
        self.newest_sequence = None;
        self.replaced = 0;
    }

    pub fn stop(&mut self, run: u64) {
        if self.run == Some(run) {
            self.run = None;
            self.pending = None;
        }
    }

    pub fn publish(&mut self, frame: Frame) {
        if self.run != Some(frame.run)
            || self
                .newest_sequence
                .is_some_and(|sequence| frame.sequence <= sequence)
        {
            return;
        }
        self.newest_sequence = Some(frame.sequence);
        if self.pending.replace(frame).is_some() {
            self.replaced += 1;
        }
    }

    pub fn take(&mut self, run: u64) -> Option<(Frame, u64)> {
        if self.run != Some(run) {
            return None;
        }
        self.pending.take().map(|frame| (frame, self.replaced))
    }
}

pub fn pack_bgra(
    format: &CStr,
    width: u32,
    height: u32,
    stride: i32,
    bytes: &[u8],
) -> Result<PackedBgra, FrameError> {
    let rgba = match format.to_bytes() {
        b"BGRA" => false,
        b"RGBA" => true,
        _ => return Err(FrameError::UnsupportedFormat),
    };
    if width == 0 || height == 0 {
        return Err(FrameError::InvalidDimensions);
    }
    if width > MAX_WIDTH || height > MAX_HEIGHT {
        return Err(FrameError::CapacityExceeded);
    }
    let row = width as usize * 4;
    let stride = usize::try_from(stride)
        .ok()
        .filter(|stride| *stride >= row)
        .ok_or(FrameError::InvalidStride)?;
    let rows = height as usize;
    let packed_size = row * rows;
    if packed_size > MAX_PACKED_BYTES {
        return Err(FrameError::CapacityExceeded);
    }
    let required = stride
        .checked_mul(rows - 1)
        .and_then(|prefix| prefix.checked_add(row))
        .ok_or(FrameError::InvalidStride)?;
    if bytes.len() < required {
        return Err(FrameError::TruncatedBuffer);
    }
    let mut pixels = Vec::with_capacity(packed_size);
    for row_index in 0..rows {
        let offset = row_index * stride;
        pixels.extend_from_slice(&bytes[offset..offset + row]);
    }
    if rgba {
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
    }
    Ok(PackedBgra {
        width,
        height,
        pixels,
    })
}
