// SPDX-License-Identifier: AGPL-3.0-or-later

use std::io::Cursor;

use image::codecs::jpeg::JpegEncoder;
use image::{ImageFormat, Rgba, RgbaImage};

#[derive(Debug, Clone)]
pub struct MarkBox {
    pub label: String,
    pub x1: i32,
    pub y1: i32,
    pub x2: i32,
    pub y2: i32,
}

const PALETTE: [Rgba<u8>; 6] = [
    Rgba([220, 38, 38, 255]),
    Rgba([37, 99, 235, 255]),
    Rgba([22, 163, 74, 255]),
    Rgba([147, 51, 234, 255]),
    Rgba([217, 119, 6, 255]),
    Rgba([13, 148, 136, 255]),
];

pub fn annotate_jpeg(raw: &[u8], boxes: &[MarkBox], quality: u8) -> Result<Vec<u8>, String> {
    if boxes.is_empty() {
        return Ok(raw.to_vec());
    }
    let img = image::load_from_memory_with_format(raw, ImageFormat::Jpeg)
        .or_else(|_| image::load_from_memory(raw))
        .map_err(|e| format!("decode screenshot: {e}"))?;
    let mut dst: RgbaImage = img.to_rgba8();
    let (w, h) = (dst.width() as i32, dst.height() as i32);

    for (i, bx) in boxes.iter().enumerate() {
        let x1 = bx.x1.clamp(0, w.saturating_sub(1));
        let y1 = bx.y1.clamp(0, h.saturating_sub(1));
        let x2 = bx.x2.clamp(0, w.saturating_sub(1));
        let y2 = bx.y2.clamp(0, h.saturating_sub(1));
        if x2 <= x1 + 1 || y2 <= y1 + 1 {
            continue;
        }
        let col = PALETTE[i % PALETTE.len()];
        draw_rect_border(&mut dst, x1, y1, x2, y2, 2, col);
        if !bx.label.is_empty() {
            draw_badge(&mut dst, x1, y1, &bx.label, col);
        }
    }

    let q = if quality == 0 || quality > 100 { 75 } else { quality };
    let rgb = image::DynamicImage::ImageRgba8(dst).to_rgb8();
    let mut out = Cursor::new(Vec::new());
    let mut enc = JpegEncoder::new_with_quality(&mut out, q);
    enc.encode_image(&rgb).map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

fn fill_rect(dst: &mut RgbaImage, x1: i32, y1: i32, x2: i32, y2: i32, c: Rgba<u8>) {
    let w = dst.width() as i32;
    let h = dst.height() as i32;
    let x1 = x1.clamp(0, w);
    let x2 = x2.clamp(0, w);
    let y1 = y1.clamp(0, h);
    let y2 = y2.clamp(0, h);
    for y in y1..y2 {
        for x in x1..x2 {
            dst.put_pixel(x as u32, y as u32, c);
        }
    }
}

fn draw_rect_border(dst: &mut RgbaImage, x1: i32, y1: i32, x2: i32, y2: i32, thick: i32, c: Rgba<u8>) {
    fill_rect(dst, x1, y1, x2, y1 + thick, c);
    fill_rect(dst, x1, y2 - thick, x2, y2, c);
    fill_rect(dst, x1, y1, x1 + thick, y2, c);
    fill_rect(dst, x2 - thick, y1, x2, y2, c);
}

fn draw_badge(dst: &mut RgbaImage, x: i32, y: i32, label: &str, bg: Rgba<u8>) {
    const SCALE: i32 = 2;
    const GLYPH_W: i32 = 5;
    const GLYPH_H: i32 = 7;
    const GAP: i32 = 1;
    let label = label.to_ascii_uppercase();
    let bw = (label.chars().count() as i32) * (GLYPH_W + GAP) * SCALE + 6;
    let bh = GLYPH_H * SCALE + 6;

    let w = dst.width() as i32;
    let h = dst.height() as i32;
    let by_raw = if y - bh < 0 { y } else { y - bh };
    let bx = x.clamp(0, (w - bw).max(0));
    let by = by_raw.clamp(0, (h - bh).max(0));

    fill_rect(dst, bx, by, bx + bw, by + bh, bg);
    let white = Rgba([255, 255, 255, 255]);
    let mut cx = bx + 4;
    let cy = by + 3;
    for r in label.chars() {
        let g = glyph_5x7(r);
        for (row, &bits) in g.iter().enumerate() {
            for col in 0..GLYPH_W {
                if bits & (1 << (GLYPH_W - 1 - col)) != 0 {
                    fill_rect(
                        dst,
                        cx + col * SCALE,
                        cy + (row as i32) * SCALE,
                        cx + (col + 1) * SCALE,
                        cy + (row as i32 + 1) * SCALE,
                        white,
                    );
                }
            }
        }
        cx += (GLYPH_W + GAP) * SCALE;
    }
}

fn glyph_5x7(r: char) -> [u8; 7] {
    match r {
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        '3' => [0x1E, 0x01, 0x01, 0x0E, 0x01, 0x01, 0x1E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x12, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '_' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1F],
        _ => [0x0E, 0x11, 0x01, 0x06, 0x04, 0x00, 0x04],
    }
}

pub fn snapshot_diff(prev: &str, curr: &str) -> (String, bool) {
    if prev.is_empty() {
        return (curr.to_string(), false);
    }
    if prev == curr {
        return ("(no change since last snapshot)\n".to_string(), true);
    }
    let a: Vec<&str> = prev.trim_end_matches('\n').split('\n').collect();
    let b: Vec<&str> = curr.trim_end_matches('\n').split('\n').collect();

    let mut pre = 0usize;
    while pre < a.len() && pre < b.len() && a[pre] == b[pre] {
        pre += 1;
    }
    let mut suf = 0usize;
    while suf < a.len() - pre
        && suf < b.len() - pre
        && a[a.len() - 1 - suf] == b[b.len() - 1 - suf]
    {
        suf += 1;
    }
    let am = &a[pre..a.len() - suf];
    let bm = &b[pre..b.len() - suf];
    if am.len() * bm.len() > 400_000 {
        return (curr.to_string(), false);
    }

    let mut ops: Vec<(char, &str)> = Vec::new();
    if am.is_empty() {
        ops.extend(bm.iter().map(|&l| ('+', l)));
    } else if bm.is_empty() {
        ops.extend(am.iter().map(|&l| ('-', l)));
    } else {
        let (m, n) = (am.len(), bm.len());
        let mut dp = vec![vec![0usize; n + 1]; m + 1];
        for i in (0..m).rev() {
            for j in (0..n).rev() {
                dp[i][j] = if am[i] == bm[j] {
                    dp[i + 1][j + 1] + 1
                } else {
                    dp[i + 1][j].max(dp[i][j + 1])
                };
            }
        }
        let (mut i, mut j) = (0usize, 0usize);
        while i < m && j < n {
            if am[i] == bm[j] {
                ops.push((' ', am[i]));
                i += 1;
                j += 1;
            } else if dp[i + 1][j] >= dp[i][j + 1] {
                ops.push(('-', am[i]));
                i += 1;
            } else {
                ops.push(('+', bm[j]));
                j += 1;
            }
        }
        while i < m {
            ops.push(('-', am[i]));
            i += 1;
        }
        while j < n {
            ops.push(('+', bm[j]));
            j += 1;
        }
    }

    let added = ops.iter().filter(|(k, _)| *k == '+').count();
    let removed = ops.iter().filter(|(k, _)| *k == '-').count();
    if !b.is_empty() && (added as f64) / (b.len() as f64) > 0.65 {
        return (curr.to_string(), false);
    }

    let mut full = Vec::with_capacity(pre + ops.len() + suf);
    full.extend(a[..pre].iter().map(|&l| (' ', l)));
    full.extend(ops);
    full.extend(a[a.len() - suf..].iter().map(|&l| (' ', l)));

    let mut keep = vec![false; full.len()];
    for (i, (k, _)) in full.iter().enumerate() {
        if *k != ' ' {
            if i > 0 {
                keep[i - 1] = true;
            }
            keep[i] = true;
            if i + 1 < full.len() {
                keep[i + 1] = true;
            }
        }
    }

    let mut out = format!("Snapshot diff (+{added}/-{removed} lines):\n");
    let mut skipping = false;
    for (i, (k, line)) in full.iter().enumerate() {
        if !keep[i] {
            if !skipping {
                out.push_str("...\n");
                skipping = true;
            }
            continue;
        }
        skipping = false;
        out.push(*k);
        out.push(' ');
        out.push_str(line);
        out.push('\n');
    }
    (out, true)
}
