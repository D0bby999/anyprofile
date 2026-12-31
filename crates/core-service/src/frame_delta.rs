// SPDX-License-Identifier: AGPL-3.0-or-later
use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
use mobile_engine::capture::RgbFrame;
use sha2::{Digest, Sha256};

const ROWS: u32 = 128;

pub struct FrameDelta {
    pub token: String,
    pub y: u32,
    pub rows: u32,
    pub png: Vec<u8>,
}

pub fn frame_delta(frame: &RgbFrame, previous: &str) -> Result<FrameDelta, String> {
    let (w, h) = (frame.width, frame.height);
    if !(1..=8192).contains(&w)
        || !(1..=8192).contains(&h)
        || frame.rgb.len() != (w * h * 3) as usize
    {
        return Err("invalid screenshot dimensions".into());
    }
    let stride = w as usize * 3;
    let mut token = format!("rgb1:{w}x{h}:");
    let old = previous
        .strip_prefix(&token)
        .filter(|s| {
            s.len() == 32 * h.div_ceil(ROWS) as usize && s.bytes().all(|b| b.is_ascii_hexdigit())
        })
        .unwrap_or_default();
    let (mut y, mut end) = (h, 0);
    for (i, band) in frame.rgb.chunks(stride * ROWS as usize).enumerate() {
        let hash = format!("{:x}", Sha256::digest(band));
        token.push_str(&hash[..32]);
        if old.get(i * 32..i * 32 + 32) != Some(&hash[..32]) {
            y = y.min(i as u32 * ROWS);
            end = h.min((i as u32 + 1) * ROWS);
        }
    }
    let mut png = Vec::new();
    if end > 0 {
        PngEncoder::new(&mut png)
            .write_image(
                &frame.rgb[y as usize * stride..end as usize * stride],
                w,
                end - y,
                ExtendedColorType::Rgb8,
            )
            .map_err(|e| e.to_string())?;
    } else {
        y = 0;
    }
    Ok(FrameDelta {
        token,
        y,
        rows: end - y,
        png,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconstruct_partial_last_band_and_resync() {
        let mut f = RgbFrame {
            width: 32,
            height: 265,
            native_width: 32,
            native_height: 265,
            rgb: vec![0; 32 * 265 * 3],
        };
        let full = frame_delta(&f, "").unwrap();
        assert_eq!(full.rows, 265);
        assert!(frame_delta(&f, &full.token).unwrap().png.is_empty());
        *f.rgb.last_mut().unwrap() = 255;
        let patch = frame_delta(&f, &full.token).unwrap();
        assert_eq!((patch.y, patch.rows), (256, 9));
        let mut restored = image::load_from_memory(&full.png)
            .unwrap()
            .into_rgb8()
            .into_raw();
        restored[256 * 32 * 3..]
            .copy_from_slice(&image::load_from_memory(&patch.png).unwrap().into_rgb8());
        assert_eq!(restored, f.rgb);
        for bad in ["rgb1:32x265:xx", &full.token.replace("32x265", "265x32")] {
            assert_eq!(frame_delta(&f, bad).unwrap().rows, 265);
        }
    }
}
