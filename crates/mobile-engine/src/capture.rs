// SPDX-License-Identifier: AGPL-3.0-or-later

//! Fast raw Android `screencap` parsing and fixed-point bilinear RGB24 downscaling.

pub const MAX_DIM: u32 = 8192;
pub const MAX_RAW_BYTES: usize = 96 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbFrame {
    pub width: u32,
    pub height: u32,
    pub native_width: u32,
    pub native_height: u32,
    pub rgb: Vec<u8>,
}

/// FNV-1a 64-bit hash over dimensions + pixel payload for fast static-frame dedup.
pub fn frame_fingerprint(w: u32, h: u32, pixels: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let dims = (u64::from(w) << 32) | u64::from(h);
    hash ^= dims;
    hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    // Stride by 16 bytes on large buffers to stay sub-millisecond while still detecting UI diffs.
    let step = if pixels.len() > 262_144 { 16 } else { 1 };
    let mut i = 0;
    while i < pixels.len() {
        hash ^= u64::from(pixels[i]);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        i += step;
    }
    hash
}

pub fn height_for(w: u32, h: u32, width: u32) -> u32 {
    ((u64::from(h) * u64::from(width) + u64::from(w / 2)) / u64::from(w)).max(1) as u32
}

pub fn fit_dimensions(w: u32, h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    if w == 0 || h == 0 || (w <= max_w && h <= max_h) {
        return (w.max(1), h.max(1));
    }
    let scale_w = f64::from(max_w) / f64::from(w);
    let scale_h = f64::from(max_h) / f64::from(h);
    let s = scale_w.min(scale_h);
    let nw = (f64::from(w) * s).round().clamp(1.0, f64::from(max_w)) as u32;
    let nh = (f64::from(h) * s).round().clamp(1.0, f64::from(max_h)) as u32;
    (nw, nh)
}

/// Parses raw `adb exec-out screencap` output (12-byte Android <= 11 or 16-byte Android 12+ header)
/// into a packed RGB24 buffer. Returns `Err` for unsupported pixel formats or truncated buffers.
pub fn parse_raw_screencap(raw: &[u8]) -> Result<RgbFrame, String> {
    if raw.len() < 12 || raw.len() > MAX_RAW_BYTES {
        return Err("invalid raw screencap buffer size".into());
    }
    let w = u32::from_le_bytes(raw[0..4].try_into().unwrap());
    let h = u32::from_le_bytes(raw[4..8].try_into().unwrap());
    let format = u32::from_le_bytes(raw[8..12].try_into().unwrap());
    if w == 0 || h == 0 || w > MAX_DIM || h > MAX_DIM {
        return Err(format!("invalid screencap dimensions {w}x{h}"));
    }
    // Android PixelFormat: 1 = RGBA_8888, 2 = RGBX_8888, 3 = RGB_888, 5 = BGRA_8888.
    let bpp: usize = match format {
        1 | 2 | 5 => 4,
        3 => 3,
        other => return Err(format!("unsupported screencap pixel format {other}")),
    };
    let pixel_bytes = (w as usize)
        .checked_mul(h as usize)
        .and_then(|n| n.checked_mul(bpp))
        .ok_or("screencap pixel byte overflow")?;
    let header_len = if raw.len() == 16 + pixel_bytes {
        16
    } else if raw.len() == 12 + pixel_bytes {
        12
    } else {
        return Err(format!(
            "raw screencap size mismatch: got {}, expected {} or {}",
            raw.len(),
            12 + pixel_bytes,
            16 + pixel_bytes
        ));
    };
    let src = &raw[header_len..header_len + pixel_bytes];
    let rgb = match format {
        3 => src.to_vec(),
        1 | 2 => {
            let mut out = Vec::with_capacity((w as usize) * (h as usize) * 3);
            for px in src.as_chunks::<4>().0 {
                out.extend_from_slice(&px[..3]);
            }
            out
        }
        5 => {
            let mut out = Vec::with_capacity((w as usize) * (h as usize) * 3);
            for px in src.as_chunks::<4>().0 {
                out.push(px[2]);
                out.push(px[1]);
                out.push(px[0]);
            }
            out
        }
        _ => unreachable!(),
    };
    Ok(RgbFrame {
        width: w,
        height: h,
        native_width: w,
        native_height: h,
        rgb,
    })
}

// Pixel centres using 8 fractional bits for bilinear interpolation weights.
fn sample(i: u32, src: u32, dst: u32) -> (usize, u32) {
    let pos = (2 * u64::from(i) + 1) * u64::from(src) * 128 / u64::from(dst);
    let shifted = pos.saturating_sub(128);
    ((shifted >> 8) as usize, (shifted & 255) as u32)
}

pub fn resize_rgb(rgb: &[u8], w: u32, h: u32, dst_w: u32, dst_h: u32) -> Vec<u8> {
    if w == dst_w && h == dst_h {
        return rgb.to_vec();
    }
    let cols: Vec<(usize, u32)> = (0..dst_w).map(|x| sample(x, w, dst_w)).collect();
    let stride = w as usize * 3;
    let max_x = (w as usize).saturating_sub(1);
    let max_y = (h as usize).saturating_sub(1);
    let mut out = vec![0u8; dst_w as usize * dst_h as usize * 3];
    for (y, line) in out.chunks_exact_mut(dst_w as usize * 3).enumerate() {
        let (row, dy) = sample(y as u32, h, dst_h);
        let r0 = row.min(max_y);
        let r1 = (r0 + 1).min(max_y);
        let a = &rgb[r0 * stride..][..stride];
        let b = &rgb[r1 * stride..][..stride];
        for (px, &(col, dx)) in line.as_chunks_mut::<3>().0.iter_mut().zip(&cols) {
            let c0 = col.min(max_x) * 3;
            let c1 = (col + 1).min(max_x) * 3;
            for ch in 0..3 {
                let top = (256 - dx) * u32::from(a[c0 + ch]) + dx * u32::from(a[c1 + ch]);
                let bot = (256 - dx) * u32::from(b[c0 + ch]) + dx * u32::from(b[c1 + ch]);
                px[ch] = (((256 - dy) * top + dy * bot + 32768) >> 16) as u8;
            }
        }
    }
    out
}

impl RgbFrame {
    pub fn downscale(self, max_w: u32, max_h: u32) -> Self {
        let (dst_w, dst_h) = fit_dimensions(self.width, self.height, max_w, max_h);
        if dst_w == self.width && dst_h == self.height {
            return self;
        }
        let rgb = resize_rgb(&self.rgb, self.width, self.height, dst_w, dst_h);
        Self {
            width: dst_w,
            height: dst_h,
            native_width: self.native_width,
            native_height: self.native_height,
            rgb,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_raw(w: u32, h: u32, fmt: u32, header16: bool, fill: [u8; 4]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&w.to_le_bytes());
        out.extend_from_slice(&h.to_le_bytes());
        out.extend_from_slice(&fmt.to_le_bytes());
        if header16 {
            out.extend_from_slice(&1u32.to_le_bytes());
        }
        for _ in 0..(w * h) {
            if fmt == 3 {
                out.extend_from_slice(&fill[..3]);
            } else {
                out.extend_from_slice(&fill);
            }
        }
        out
    }

    #[test]
    fn parses_12_and_16_byte_headers_and_bgra_swap() {
        let raw12 = make_raw(4, 2, 1, false, [10, 20, 30, 255]);
        let f12 = parse_raw_screencap(&raw12).unwrap();
        assert_eq!((f12.width, f12.height), (4, 2));
        assert_eq!(&f12.rgb[..3], &[10, 20, 30]);

        let raw16 = make_raw(4, 2, 5, true, [30, 20, 10, 255]);
        let f16 = parse_raw_screencap(&raw16).unwrap();
        assert_eq!(&f16.rgb[..3], &[10, 20, 30]);
        assert_eq!(f12.rgb, f16.rgb);
    }

    #[test]
    fn rejects_bad_dimensions_or_truncated_buffers() {
        assert!(parse_raw_screencap(b"short").is_err());
        let mut bad = make_raw(4, 2, 1, true, [1, 2, 3, 4]);
        bad.pop();
        assert!(parse_raw_screencap(&bad).is_err());
        let huge = make_raw(0, 0, 1, false, [0, 0, 0, 0]);
        assert!(parse_raw_screencap(&huge).is_err());
    }

    #[test]
    fn downscales_bilinear_preserving_aspect_and_solid_color() {
        let raw = make_raw(640, 1280, 1, true, [44, 88, 132, 255]);
        let frame = parse_raw_screencap(&raw).unwrap().downscale(320, 448);
        assert_eq!((frame.width, frame.height), (224, 448));
        assert_eq!((frame.native_width, frame.native_height), (640, 1280));
        assert_eq!(frame.rgb.len(), 224 * 448 * 3);
        assert!(frame.rgb.as_chunks::<3>().0.iter().all(|p| *p == [44, 88, 132]));
    }
}
