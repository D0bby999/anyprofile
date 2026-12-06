//! Shared-memory frame header & JSON-lines IPC protocol matching `avo-vmm`
//! (`frames.rs`) and AnyProfile's `internal/mobile/avo/view_ipc.go`.
//! Kept OS-independent so unit tests run on macOS, Linux, and Windows.

#![allow(dead_code)]

/// Frame ring header layout at offset 0 of the `Local\avo.<pid>.0.*` SHM mapping.
pub const FRAME_HEADER_BYTES: usize = 64;
pub const FRAME_RING_SLOTS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameHeader {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub format: u32,
    pub seq: u64,
    pub slot: u32,
}

impl FrameHeader {
    /// Parses the leading 32 bytes of `frames.rs`'s 64-byte SHM header.
    pub fn parse(buf: &[u8]) -> Option<Self> {
        if buf.len() < FRAME_HEADER_BYTES {
            return None;
        }
        let width = u32::from_le_bytes(buf[0..4].try_into().ok()?);
        let height = u32::from_le_bytes(buf[4..8].try_into().ok()?);
        let stride = u32::from_le_bytes(buf[8..12].try_into().ok()?);
        let format = u32::from_le_bytes(buf[12..16].try_into().ok()?);
        let seq = u64::from_le_bytes(buf[16..24].try_into().ok()?);
        let slot = u32::from_le_bytes(buf[24..28].try_into().ok()?);
        if width == 0 || height == 0 || stride < width * 4 {
            return None;
        }
        Some(Self { width, height, stride, format, seq, slot })
    }

    pub fn slot_offset(&self) -> usize {
        let frame_bytes = (self.stride as usize) * (self.height as usize);
        FRAME_HEADER_BYTES + ((self.slot as usize) % FRAME_RING_SLOTS) * frame_bytes
    }

    pub fn frame_bytes(&self) -> usize {
        (self.stride as usize) * (self.height as usize)
    }
}

/// Formats a normalized touch/click IPC JSON line expected by `view_ipc.go`.
pub fn format_touch_event(phase: &str, rx: f64, ry: f64) -> String {
    let rx = rx.clamp(0.0, 1.0);
    let ry = ry.clamp(0.0, 1.0);
    format!(r#"{{"ev":"touch","phase":"{phase}","rx":{rx:.4},"ry":{ry:.4}}}"#)
}

/// Formats a window-bounds update IPC JSON line.
pub fn format_bounds_event(x: i32, y: i32, w: i32, h: i32) -> String {
    format!(r#"{{"ev":"bounds","x":{x},"y":{y},"w":{w},"h":{h}}}"#)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_shm_frame_header_and_computes_slot_offset() {
        let mut buf = [0u8; 64];
        buf[0..4].copy_from_slice(&1080u32.to_le_bytes());
        buf[4..8].copy_from_slice(&2400u32.to_le_bytes());
        buf[8..12].copy_from_slice(&(1080u32 * 4).to_le_bytes());
        buf[12..16].copy_from_slice(&1u32.to_le_bytes());
        buf[16..24].copy_from_slice(&42u64.to_le_bytes());
        buf[24..28].copy_from_slice(&2u32.to_le_bytes());

        let hdr = FrameHeader::parse(&buf).unwrap();
        assert_eq!(hdr.width, 1080);
        assert_eq!(hdr.height, 2400);
        assert_eq!(hdr.seq, 42);
        assert_eq!(hdr.slot, 2);
        assert_eq!(hdr.slot_offset(), 64 + 2 * (1080 * 4 * 2400));
    }

    #[test]
    fn rejects_short_or_corrupt_header() {
        assert!(FrameHeader::parse(&[0u8; 32]).is_none());
        assert!(FrameHeader::parse(&[0u8; 64]).is_none());
    }

    #[test]
    fn formats_clamped_touch_and_bounds_events() {
        assert_eq!(
            format_touch_event("down", 1.5, -0.2),
            r#"{"ev":"touch","phase":"down","rx":1.0000,"ry":0.0000}"#
        );
        assert_eq!(
            format_bounds_event(100, 50, 400, 820),
            r#"{"ev":"bounds","x":100,"y":50,"w":400,"h":820}"#
        );
    }
}
