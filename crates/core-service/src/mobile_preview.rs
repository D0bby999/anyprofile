// SPDX-License-Identifier: AGPL-3.0-or-later
use crate::CoreService;
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{ImageFormat, RgbImage, codecs::jpeg::JpegEncoder};
use mobile_engine::{
    capture::{RgbFrame, frame_fingerprint},
    ui_reader::ReaderPreview,
};
use sha2::{Digest, Sha256};

impl CoreService {
    pub async fn mobile_thumbnail(
        &self,
        id: &str,
        previous: String,
    ) -> Result<(String, String), String> {
        static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
        let _slot = SLOTS.acquire().await.map_err(|e| e.to_string())?;
        let adb = self.avo.adb_for(id).ok_or("device is not running")?;

        // Fast path 1: MUT4 in-guest scaled PNG with FNV-1a dirty check.
        let prev_reader_hash = previous
            .strip_prefix("mr4-")
            .and_then(|h| u64::from_str_radix(h, 16).ok());
        if let Some(preview) = adb.reader_preview(320, prev_reader_hash).await {
            match preview {
                ReaderPreview::Unchanged => return Ok((previous, String::new())),
                ReaderPreview::Frame { hash, png, .. } => {
                    let tag = format!("mr4-{hash:016x}");
                    return Ok((tag, format!("data:image/png;base64,{}", STANDARD.encode(png))));
                }
                ReaderPreview::Unavailable => {}
            }
        }

        // Fast path 2: raw `exec-out screencap` (no guest PNG compression) + bilinear RGB24 downscale.
        if let Ok(raw) = adb.screencap_raw().await {
            return tokio::task::spawn_blocking(move || thumbnail_raw(raw, &previous))
                .await
                .map_err(|e| e.to_string())?;
        }

        // Fallback: standard PNG screencap.
        let png = adb.screencap_png().await?;
        tokio::task::spawn_blocking(move || thumbnail(&png, &previous))
            .await
            .map_err(|e| e.to_string())?
    }
}

fn thumbnail_raw(frame: RgbFrame, previous: &str) -> Result<(String, String), String> {
    let hash = format!(
        "raw-{:016x}",
        frame_fingerprint(frame.native_width, frame.native_height, &frame.rgb)
    );
    if hash == previous {
        return Ok((hash, String::new()));
    }
    let scaled = frame.downscale(320, 448);
    let img = RgbImage::from_raw(scaled.width, scaled.height, scaled.rgb)
        .ok_or("invalid RGB24 thumbnail buffer")?;
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 75)
        .encode_image(&img)
        .map_err(|e| e.to_string())?;
    Ok((
        hash,
        format!("data:image/jpeg;base64,{}", STANDARD.encode(jpeg)),
    ))
}

fn thumbnail(png: &[u8], previous: &str) -> Result<(String, String), String> {
    let hash = format!("{:x}", Sha256::digest(png));
    if hash == previous {
        return Ok((hash, String::new()));
    }
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(png), ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(96 << 20);
    reader.limits(limits);
    let img = reader
        .decode()
        .map_err(|e| e.to_string())?
        .thumbnail(320, 448)
        .into_rgb8();
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 75)
        .encode_image(&img)
        .map_err(|e| e.to_string())?;
    Ok((
        hash,
        format!("data:image/jpeg;base64,{}", STANDARD.encode(jpeg)),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "manual CPU benchmark, synthetic image only"]
    fn benchmark_studio_thumbnail() {
        let image = image::RgbImage::from_fn(780, 1688, |x, y| {
            image::Rgb([(x / 3) as u8, (y / 7) as u8, ((x ^ y) / 4) as u8])
        });
        let mut data = std::io::Cursor::new(Vec::new());
        image.write_to(&mut data, ImageFormat::Png).unwrap();
        let png = data.into_inner();
        let (hash, url) = thumbnail(&png, "").unwrap();
        let jpeg = STANDARD
            .decode(url.strip_prefix("data:image/jpeg;base64,").unwrap())
            .unwrap();
        let frame = image::load_from_memory(&jpeg).unwrap();
        assert_eq!(frame.height(), 448);
        assert!(frame.width() <= 320);
        for (mode, previous, expected) in [("new", "", url.as_str()), ("repeat", hash.as_str(), "")]
        {
            assert_eq!(thumbnail(&png, previous).unwrap().1, expected);
            let mut samples = [0; 11];
            for elapsed in &mut samples {
                let start = std::time::Instant::now();
                let result = thumbnail(&png, previous).unwrap();
                *elapsed = start.elapsed().as_micros();
                assert_eq!(result.0, hash);
                assert_eq!(result.1, expected);
            }
            samples.sort_unstable();
            println!(
                "studio {mode} png={} url={} n=11 us min={} median={} max={}",
                png.len(),
                expected.len(),
                samples[0],
                samples[5],
                samples[10]
            );
        }
    }

    #[test]
    fn raw_thumbnail_scales_and_skips_unchanged_frames() {
        let frame = RgbFrame {
            width: 640,
            height: 320,
            native_width: 640,
            native_height: 320,
            rgb: vec![120u8; 640 * 320 * 3],
        };
        let (hash, url) = thumbnail_raw(frame.clone(), "").unwrap();
        assert!(hash.starts_with("raw-"));
        let jpeg = STANDARD
            .decode(url.strip_prefix("data:image/jpeg;base64,").unwrap())
            .unwrap();
        let decoded = image::load_from_memory(&jpeg).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (320, 160));
        assert!(thumbnail_raw(frame, &hash).unwrap().1.is_empty());
    }

    #[test]
    fn scales_once_and_omits_unchanged_images() {
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(640, 320)
            .write_to(&mut png, ImageFormat::Png)
            .unwrap();
        let (hash, url) = thumbnail(png.get_ref(), "").unwrap();
        let jpeg = STANDARD
            .decode(url.strip_prefix("data:image/jpeg;base64,").unwrap())
            .unwrap();
        let frame = image::load_from_memory(&jpeg).unwrap();
        assert_eq!((frame.width(), frame.height()), (320, 160));
        assert!(thumbnail(png.get_ref(), &hash).unwrap().1.is_empty());
        assert!(thumbnail(b"not a png", "").is_err());
    }
}
