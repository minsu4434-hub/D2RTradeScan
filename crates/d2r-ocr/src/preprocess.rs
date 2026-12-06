//! Pure-Rust Pillow/OpenCV-compatible image preprocessing using `image` and SIMD `fast_image_resize`.

use fast_image_resize as fir;
use image::{DynamicImage, GrayImage, ImageDecoder, ImageReader, Rgb, RgbImage};
use std::io::Cursor;
use std::path::Path;
use thiserror::Error;

pub const MAX_PIXELS: u64 = 28_000_000;

#[derive(Debug, Error)]
pub enum ImageErr {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Image decode error: {0}")]
    Decode(#[from] image::ImageError),
    #[error("28MP보다 큰 이미지입니다. 툴팁 부분만 잘라서 다시 시도해 주세요.")]
    TooLarge,
}

pub fn load_rgb_image(path: impl AsRef<Path>) -> Result<RgbImage, ImageErr> {
    let bytes = std::fs::read(path)?;
    decode_rgb_bytes(&bytes)
}

pub fn decode_rgb_bytes(bytes: &[u8]) -> Result<RgbImage, ImageErr> {
    let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let (w, h) = reader.into_dimensions()?;
    if (w as u64) * (h as u64) > MAX_PIXELS {
        return Err(ImageErr::TooLarge);
    }
    // Camera photos store rotation in EXIF; apply it so Rust sees the same upright image as the
    // WebView preview (crop coordinates come from that preview).
    let mut decoder = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()?
        .into_decoder()?;
    let orientation = decoder.orientation()?;
    let mut dyn_img = DynamicImage::from_decoder(decoder)?;
    dyn_img.apply_orientation(orientation);
    Ok(dyn_img.to_rgb8())
}

pub fn resize_rgb(src: &RgbImage, dst_w: u32, dst_h: u32, lanczos: bool) -> RgbImage {
    let dst_w = dst_w.max(1);
    let dst_h = dst_h.max(1);
    if src.width() == dst_w && src.height() == dst_h {
        return src.clone();
    }
    let src_img = fir::images::ImageRef::new(
        src.width(),
        src.height(),
        src.as_raw(),
        fir::PixelType::U8x3,
    )
    .expect("valid rgb image");
    let mut dst_img = fir::images::Image::new(dst_w, dst_h, fir::PixelType::U8x3);
    let mut resizer = fir::Resizer::new();
    let filter = if lanczos {
        fir::FilterType::Lanczos3
    } else {
        fir::FilterType::Bilinear
    };
    let opts = fir::ResizeOptions::new().resize_alg(fir::ResizeAlg::Convolution(filter));
    resizer.resize(&src_img, &mut dst_img, &opts).expect("resize rgb");
    RgbImage::from_raw(dst_w, dst_h, dst_img.into_vec()).expect("valid dst rgb")
}

pub fn resize_luma(src: &GrayImage, dst_w: u32, dst_h: u32, lanczos: bool) -> GrayImage {
    let dst_w = dst_w.max(1);
    let dst_h = dst_h.max(1);
    if src.width() == dst_w && src.height() == dst_h {
        return src.clone();
    }
    let src_img = fir::images::ImageRef::new(
        src.width(),
        src.height(),
        src.as_raw(),
        fir::PixelType::U8,
    )
    .expect("valid gray image");
    let mut dst_img = fir::images::Image::new(dst_w, dst_h, fir::PixelType::U8);
    let mut resizer = fir::Resizer::new();
    let filter = if lanczos {
        fir::FilterType::Lanczos3
    } else {
        fir::FilterType::Bilinear
    };
    let opts = fir::ResizeOptions::new().resize_alg(fir::ResizeAlg::Convolution(filter));
    resizer.resize(&src_img, &mut dst_img, &opts).expect("resize luma");
    GrayImage::from_raw(dst_w, dst_h, dst_img.into_vec()).expect("valid dst gray")
}

pub fn crop_rgb(src: &RgbImage, x0: u32, y0: u32, x1: u32, y1: u32) -> RgbImage {
    let x0 = x0.min(src.width().saturating_sub(1));
    let y0 = y0.min(src.height().saturating_sub(1));
    let x1 = x1.clamp(x0 + 1, src.width());
    let y1 = y1.clamp(y0 + 1, src.height());
    let w = x1 - x0;
    let h = y1 - y0;
    let mut out = RgbImage::new(w, h);
    let src_stride = (src.width() * 3) as usize;
    let dst_stride = (w * 3) as usize;
    let src_raw = src.as_raw();
    let dst_raw = out.as_mut();
    for y in 0..h as usize {
        let s_off = (y0 as usize + y) * src_stride + (x0 as usize) * 3;
        let d_off = y * dst_stride;
        dst_raw[d_off..d_off + dst_stride].copy_from_slice(&src_raw[s_off..s_off + dst_stride]);
    }
    out
}

/// Pillow `ImageOps.grayscale`: L = (299*R + 587*G + 114*B + 500) / 1000.
pub fn grayscale_luma(img: &RgbImage) -> GrayImage {
    let (w, h) = img.dimensions();
    let mut out = Vec::with_capacity((w * h) as usize);
    for px in img.pixels() {
        let [r, g, b] = px.0;
        let l = ((299u32 * r as u32 + 587u32 * g as u32 + 114u32 * b as u32 + 500) / 1000) as u8;
        out.push(l);
    }
    GrayImage::from_raw(w, h, out).unwrap()
}

/// Pillow `ImageChops.lighter(r, ImageChops.lighter(g, b))`.
pub fn max_rgb_channel(img: &RgbImage) -> GrayImage {
    let (w, h) = img.dimensions();
    let mut out = Vec::with_capacity((w * h) as usize);
    for px in img.pixels() {
        let [r, g, b] = px.0;
        out.push(r.max(g).max(b));
    }
    GrayImage::from_raw(w, h, out).unwrap()
}

/// Exact Pillow `ImageOps.autocontrast(gray, cutoff=cutoff_pct)`.
pub fn autocontrast_luma(gray: &GrayImage, cutoff_pct: f64) -> GrayImage {
    let raw = gray.as_raw();
    let mut hist = [0u64; 256];
    for &p in raw {
        hist[p as usize] += 1;
    }
    if cutoff_pct > 0.0 {
        let total: u64 = raw.len() as u64;
        let cut = ((total as f64) * cutoff_pct / 100.0) as u64;
        let mut lo_cut = cut;
        for h in &mut hist {
            if lo_cut == 0 {
                break;
            }
            if *h > lo_cut {
                *h -= lo_cut;
                lo_cut = 0;
            } else {
                lo_cut -= *h;
                *h = 0;
            }
        }
        let mut hi_cut = cut;
        for h in hist.iter_mut().rev() {
            if hi_cut == 0 {
                break;
            }
            if *h > hi_cut {
                *h -= hi_cut;
                hi_cut = 0;
            } else {
                hi_cut -= *h;
                *h = 0;
            }
        }
    }
    let lo = hist.iter().position(|&c| c > 0).unwrap_or(0);
    let hi = hist.iter().rposition(|&c| c > 0).unwrap_or(255);
    if hi <= lo {
        return gray.clone();
    }
    let scale = 255.0 / (hi - lo) as f64;
    let offset = -(lo as f64) * scale;
    let mut lut = [0u8; 256];
    for i in 0..256 {
        let v = (i as f64 * scale + offset) as i32;
        lut[i] = v.clamp(0, 255) as u8;
    }
    let out: Vec<u8> = raw.iter().map(|&p| lut[p as usize]).collect();
    GrayImage::from_raw(gray.width(), gray.height(), out).unwrap()
}

pub fn invert_luma(gray: &GrayImage) -> GrayImage {
    let out: Vec<u8> = gray.as_raw().iter().map(|&p| 255 - p).collect();
    GrayImage::from_raw(gray.width(), gray.height(), out).unwrap()
}

pub fn threshold_luma(gray: &GrayImage, thresh: u8) -> GrayImage {
    let out: Vec<u8> = gray.as_raw().iter().map(|&p| if p >= thresh { 255 } else { 0 }).collect();
    GrayImage::from_raw(gray.width(), gray.height(), out).unwrap()
}

pub fn luma_to_rgb(gray: &GrayImage) -> RgbImage {
    let (w, h) = gray.dimensions();
    let mut out = Vec::with_capacity((w * h * 3) as usize);
    for &p in gray.as_raw() {
        out.push(p);
        out.push(p);
        out.push(p);
    }
    RgbImage::from_raw(w, h, out).unwrap()
}

pub fn expand_border_luma(gray: &GrayImage, pad: u32, fill: u8) -> GrayImage {
    let (w, h) = gray.dimensions();
    let nw = w + pad * 2;
    let nh = h + pad * 2;
    let mut out = vec![fill; (nw * nh) as usize];
    let src = gray.as_raw();
    for y in 0..h as usize {
        let s_off = y * w as usize;
        let d_off = (y + pad as usize) * nw as usize + pad as usize;
        out[d_off..d_off + w as usize].copy_from_slice(&src[s_off..s_off + w as usize]);
    }
    GrayImage::from_raw(nw, nh, out).unwrap()
}

/// Fast separable 2D BoxBlur matching Pillow `ImageFilter.BoxBlur(radius)`.
pub fn box_blur_luma(gray: &GrayImage, radius: u32) -> GrayImage {
    let (w, h) = (gray.width() as usize, gray.height() as usize);
    if radius == 0 || w == 0 || h == 0 {
        return gray.clone();
    }
    let r = radius as isize;
    let win = (2 * radius + 1) as u32;
    let src = gray.as_raw();
    let mut tmp = vec![0u8; w * h];
    // Horizontal pass
    for y in 0..h {
        let row = &src[y * w..(y + 1) * w];
        let mut acc: u32 = 0;
        for dx in -r..=r {
            let x = dx.clamp(0, (w - 1) as isize) as usize;
            acc += row[x] as u32;
        }
        tmp[y * w] = ((acc + win / 2) / win) as u8;
        for x in 1..w {
            let old_x = (x as isize - 1 - r).clamp(0, (w - 1) as isize) as usize;
            let new_x = (x as isize + r).clamp(0, (w - 1) as isize) as usize;
            acc = acc + row[new_x] as u32 - row[old_x] as u32;
            tmp[y * w + x] = ((acc + win / 2) / win) as u8;
        }
    }
    // Vertical pass
    let mut out = vec![0u8; w * h];
    for x in 0..w {
        let mut acc: u32 = 0;
        for dy in -r..=r {
            let y = dy.clamp(0, (h - 1) as isize) as usize;
            acc += tmp[y * w + x] as u32;
        }
        out[x] = ((acc + win / 2) / win) as u8;
        for y in 1..h {
            let old_y = (y as isize - 1 - r).clamp(0, (h - 1) as isize) as usize;
            let new_y = (y as isize + r).clamp(0, (h - 1) as isize) as usize;
            acc = acc + tmp[new_y * w + x] as u32 - tmp[old_y * w + x] as u32;
            out[y * w + x] = ((acc + win / 2) / win) as u8;
        }
    }
    GrayImage::from_raw(w as u32, h as u32, out).unwrap()
}

/// For dark semi-transparent D2R tooltips over bright stashes/gems/stack numbers,
/// smoothly suppress dark background clutter (< floor) while preserving anti-aliased bright text.
/// Returns `None` if the image does not look like a dark tooltip (e.g. bright/light screenshots).
pub fn suppress_dark_tooltip_bg(bright: &GrayImage) -> Option<GrayImage> {
    let raw = bright.as_raw();
    if raw.is_empty() {
        return None;
    }
    let mut hist = [0u64; 256];
    for &p in raw {
        hist[p as usize] += 1;
    }
    let total = raw.len() as u64;
    let percentile = |pct: f64| -> u8 {
        let target = ((total as f64) * pct) as u64;
        let mut acc = 0u64;
        for (v, &c) in hist.iter().enumerate() {
            acc += c;
            if acc >= target {
                return v as u8;
            }
        }
        255
    };
    let med = percentile(0.50);
    let p98 = percentile(0.98);
    if med >= 90 || p98 < 150 {
        return None;
    }
    // Background gems/stack-counts behind D2R's translucent tooltip sit below ~105;
    // tooltip text strokes sit at 135..255. Stretch [floor..255] -> [0..255] gently so thin
    // single-char strokes like "힘" stay crisp while background clutter fades to black.
    let floor = (med as u16 + 62).clamp(88, 108) as f64;
    let scale = 255.0 / (255.0 - floor).max(1.0);
    let mut lut = [0u8; 256];
    for i in 0..256 {
        let v = (((i as f64) - floor) * scale) as i32;
        lut[i] = v.clamp(0, 255) as u8;
    }
    let out: Vec<u8> = raw.iter().map(|&p| lut[p as usize]).collect();
    GrayImage::from_raw(bright.width(), bright.height(), out)
}

/// Produce 4 OCR variants optimized for D2R tooltips (including semi-transparent stash overlays).
pub fn ocr_variants(original: &RgbImage, limit: u32) -> [RgbImage; 4] {
    let resize_with_cap = |img: &RgbImage, max_upscale: f64| -> RgbImage {
        let max_dim = img.width().max(img.height()).max(1) as f64;
        let scale = (limit as f64 / max_dim).min(max_upscale);
        if (scale - 1.0).abs() < 1e-12 {
            img.clone()
        } else {
            let nw = (img.width() as f64 * scale).round_ties_even().max(1.0) as u32;
            let nh = (img.height() as f64 * scale).round_ties_even().max(1.0) as u32;
            resize_rgb(img, nw, nh, true)
        }
    };
    let resize_luma_cap = |img: &GrayImage, max_upscale: f64| -> GrayImage {
        let max_dim = img.width().max(img.height()).max(1) as f64;
        let scale = (limit as f64 / max_dim).min(max_upscale);
        if (scale - 1.0).abs() < 1e-12 {
            img.clone()
        } else {
            let nw = (img.width() as f64 * scale).round_ties_even().max(1.0) as u32;
            let nh = (img.height() as f64 * scale).round_ties_even().max(1.0) as u32;
            resize_luma(img, nw, nh, true)
        }
    };

    let regular = resize_with_cap(original, if original.width() < 1000 { 2.0 } else { 1.0 });
    let max_scale = if original.width() < 550 {
        3.0
    } else if original.width() < 1000 {
        2.0
    } else {
        1.0
    };
    let bright_orig = max_rgb_channel(original);
    let clean_fg = suppress_dark_tooltip_bg(&bright_orig).map(|fg| resize_luma_cap(&fg, max_scale));
    let v1 = if let Some(ref scaled) = clean_fg {
        luma_to_rgb(&invert_luma(scaled))
    } else {
        let gray = grayscale_luma(&regular);
        luma_to_rgb(&autocontrast_luma(&gray, 1.0))
    };

    let bright = resize_luma_cap(&bright_orig, max_scale);
    let bright_ac = autocontrast_luma(&bright, 0.15);
    let v2 = if let Some(ref scaled) = clean_fg {
        luma_to_rgb(scaled)
    } else {
        luma_to_rgb(&bright_ac)
    };
    let v3 = luma_to_rgb(&invert_luma(&bright_ac));

    [regular, v1, v2, v3]
}

/// Sample pixel color tone matching `paddle_pipeline.py:line_tone`.
pub fn sample_region_tone(original: &RgbImage, boxes: &[(f64, f64, f64, f64)], img_size: (u32, u32)) -> String {
    let mut yellow = 0usize;
    let mut orange = 0usize;
    let mut blue = 0usize;
    let mut set_v = 0usize;
    let mut unique_v = 0usize;
    let mut colored = 0usize;

    let sx = original.width() as f64 / img_size.0.max(1) as f64;
    let sy = original.height() as f64 / img_size.1.max(1) as f64;

    for &(bx, by, bw, bh) in boxes {
        let x0 = (bx * sx).max(0.0) as u32;
        let y0 = (by * sy).max(0.0) as u32;
        let x1 = (((bx + bw) * sx) as u32 + 1).min(original.width());
        let y1 = (((by + bh) * sy) as u32 + 1).min(original.height());
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        let mut region = crop_rgb(original, x0, y0, x1, y1);
        if region.width() > 160 || region.height() > 48 {
            let scale = (160.0 / region.width() as f64).min(48.0 / region.height() as f64);
            let nw = (region.width() as f64 * scale).round_ties_even().max(1.0) as u32;
            let nh = (region.height() as f64 * scale).round_ties_even().max(1.0) as u32;
            region = resize_rgb(&region, nw, nh, false);
        }
        for Rgb([r, g, b]) in region.pixels() {
            let (r, g, b) = (*r as i32, *g as i32, *b as i32);
            let mx = r.max(g).max(b);
            let mn = r.min(g).min(b);
            if mx >= 135 && mx - mn >= 32 {
                colored += 1;
                if r >= 168 && g >= 152 && (r - g).abs() <= 38 && r.min(g) - b >= 50 {
                    yellow += 1;
                }
                if r >= 175 && (70..=160).contains(&g) && r - g >= 65 && g - b >= 30 {
                    orange += 1;
                }
                if b >= 148 && b - r.max(g) >= 45 {
                    blue += 1;
                }
                if g >= 150 && g - r.max(b) >= 55 {
                    set_v += 1;
                }
                if r >= 145 && r > g && g > b && (13..=51).contains(&(r - g)) && (17..=65).contains(&(g - b)) {
                    unique_v += 1;
                }
            }
        }
    }

    let votes = [
        ("yellow", yellow),
        ("orange", orange),
        ("blue", blue),
        ("set", set_v),
        ("unique", unique_v),
    ];
    let (tone, best) = votes
        .into_iter()
        .max_by_key(|(_, v)| *v)
        .unwrap_or(("", 0));
    if best >= 12 && (best as f64) >= 0.68 * (colored as f64) {
        tone.to_string()
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// JPEG with an EXIF APP1 segment carrying Orientation=6 (rotate 90° CW), like a portrait phone photo.
    fn jpeg_with_orientation(w: u32, h: u32, orientation: u8) -> Vec<u8> {
        let img = RgbImage::from_pixel(w, h, Rgb([200, 30, 30]));
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg).encode_image(&img).unwrap();
        let mut tiff = b"II*\0\x08\0\0\0\x01\0".to_vec();
        tiff.extend_from_slice(&[0x12, 0x01, 0x03, 0x00, 0x01, 0, 0, 0, orientation, 0, 0, 0]);
        tiff.extend_from_slice(&[0, 0, 0, 0]);
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend_from_slice(&tiff);
        let len = (app1.len() + 2) as u16;
        let mut out = jpeg[..2].to_vec();
        out.extend_from_slice(&[0xFF, 0xE1]);
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(&app1);
        out.extend_from_slice(&jpeg[2..]);
        out
    }

    #[test]
    fn decode_applies_exif_orientation() {
        let rgb = decode_rgb_bytes(&jpeg_with_orientation(40, 16, 6)).unwrap();
        assert_eq!((rgb.width(), rgb.height()), (16, 40));
        let rgb = decode_rgb_bytes(&jpeg_with_orientation(40, 16, 1)).unwrap();
        assert_eq!((rgb.width(), rgb.height()), (40, 16));
    }
}
