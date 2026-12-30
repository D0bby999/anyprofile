// SPDX-License-Identifier: AGPL-3.0-or-later
use crate::CoreService;
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{ImageFormat, codecs::jpeg::JpegEncoder};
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
        let png = adb.screencap_png().await?;
        tokio::task::spawn_blocking(move || thumbnail(&png, &previous))
            .await
            .map_err(|e| e.to_string())?
    }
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
