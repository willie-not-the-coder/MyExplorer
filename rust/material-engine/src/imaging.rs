//! Image decoding helpers tuned for speed:
//! * JPEG uses DCT-domain downscaling (decodes at 1/2, 1/4 or 1/8 size), which
//!   makes thumbnails of 24 MP photos ~10x faster than a full decode,
//! * EXIF orientation is honored like Explorer does,
//! * other formats go through the `image` crate,
//! * on Windows, anything else falls back to the shell thumbnail provider.

use image::{imageops, RgbaImage};
use std::io::BufReader;
use std::path::Path;

pub fn decode_scaled(path: &Path, ext: &str, max_side: u32) -> Option<RgbaImage> {
    let img = if matches!(ext, "jpg" | "jpeg" | "jfif") {
        decode_jpeg(path, max_side).or_else(|| decode_generic(path))
    } else {
        decode_generic(path)
    }?;
    Some(fit(img, max_side))
}

/// Downscale (never upscale) so the largest side is `max_side`.
pub fn fit(img: RgbaImage, max_side: u32) -> RgbaImage {
    let (w, h) = img.dimensions();
    if w <= max_side && h <= max_side {
        return img;
    }
    let scale = max_side as f32 / w.max(h) as f32;
    let nw = ((w as f32 * scale).round() as u32).max(1);
    let nh = ((h as f32 * scale).round() as u32).max(1);
    imageops::thumbnail(&img, nw, nh)
}

fn decode_generic(path: &Path) -> Option<RgbaImage> {
    let reader = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let img = reader.decode().ok()?;
    Some(img.to_rgba8())
}

fn decode_jpeg(path: &Path, max_side: u32) -> Option<RgbaImage> {
    let file = std::fs::File::open(path).ok()?;
    let mut dec = jpeg_decoder::Decoder::new(BufReader::new(file));
    dec.read_info().ok()?;
    let info = dec.info()?;
    let orientation = dec.exif_data().map(exif_orientation).unwrap_or(1);
    let req = max_side.min(u16::MAX as u32) as u16;
    let (w, h) = if info.width.max(info.height) as u32 > max_side {
        // Request a size so that the larger side is >= max_side.
        let (rw, rh) = if info.width >= info.height {
            (req, ((info.height as u32 * req as u32) / info.width.max(1) as u32).max(1) as u16)
        } else {
            (((info.width as u32 * req as u32) / info.height.max(1) as u32).max(1) as u16, req)
        };
        dec.scale(rw, rh).ok()?
    } else {
        (info.width, info.height)
    };
    let pixels = dec.decode().ok()?;
    let (w, h) = (w as u32, h as u32);
    let n = (w * h) as usize;
    let mut rgba = Vec::with_capacity(n * 4);
    match info.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => {
            for px in pixels.chunks_exact(3).take(n) {
                rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        jpeg_decoder::PixelFormat::L8 => {
            for &l in pixels.iter().take(n) {
                rgba.extend_from_slice(&[l, l, l, 255]);
            }
        }
        jpeg_decoder::PixelFormat::L16 => {
            for px in pixels.chunks_exact(2).take(n) {
                let l = px[0];
                rgba.extend_from_slice(&[l, l, l, 255]);
            }
        }
        jpeg_decoder::PixelFormat::CMYK32 => {
            for px in pixels.chunks_exact(4).take(n) {
                let k = 255 - px[3] as u32;
                let c = |v: u8| (((255 - v as u32) * k) / 255) as u8;
                rgba.extend_from_slice(&[c(px[0]), c(px[1]), c(px[2]), 255]);
            }
        }
    }
    if rgba.len() != n * 4 {
        return None;
    }
    let img = RgbaImage::from_raw(w, h, rgba)?;
    Some(apply_orientation(img, orientation))
}

pub fn apply_orientation(img: RgbaImage, orientation: u16) -> RgbaImage {
    match orientation {
        2 => imageops::flip_horizontal(&img),
        3 => imageops::rotate180(&img),
        4 => imageops::flip_vertical(&img),
        5 => imageops::flip_horizontal(&imageops::rotate90(&img)),
        6 => imageops::rotate90(&img),
        7 => imageops::flip_horizontal(&imageops::rotate270(&img)),
        8 => imageops::rotate270(&img),
        _ => img,
    }
}

/// Reads the orientation tag (0x0112) from a raw EXIF (TIFF) block.
pub fn exif_orientation(exif: &[u8]) -> u16 {
    let data = exif.strip_prefix(b"Exif\0\0").unwrap_or(exif);
    if data.len() < 8 {
        return 1;
    }
    let le = match &data[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return 1,
    };
    let u16_at = |o: usize| -> Option<u16> {
        let b = data.get(o..o + 2)?;
        Some(if le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) })
    };
    let u32_at = |o: usize| -> Option<u32> {
        let b = data.get(o..o + 4)?;
        let a = [b[0], b[1], b[2], b[3]];
        Some(if le { u32::from_le_bytes(a) } else { u32::from_be_bytes(a) })
    };
    let Some(ifd) = u32_at(4) else { return 1 };
    let ifd = ifd as usize;
    let Some(count) = u16_at(ifd) else { return 1 };
    for i in 0..count as usize {
        let e = ifd + 2 + i * 12;
        if u16_at(e) == Some(0x0112) {
            return u16_at(e + 8).filter(|v| (1..=8).contains(v)).unwrap_or(1);
        }
    }
    1
}

/// Fast header-only dimension probe.
pub fn dimensions(path: &Path) -> Option<(u32, u32)> {
    image::image_dimensions(path).ok()
}

/// QOI is used for the SQLite thumbnail cache: lossless with alpha and very
/// fast to encode/decode.
pub fn encode_qoi(img: &RgbaImage) -> Option<Vec<u8>> {
    use image::ImageEncoder;
    let mut out = Vec::new();
    image::codecs::qoi::QoiEncoder::new(&mut out)
        .write_image(img.as_raw(), img.width(), img.height(), image::ExtendedColorType::Rgba8)
        .ok()?;
    Some(out)
}

pub fn decode_qoi(data: &[u8]) -> Option<RgbaImage> {
    image::load_from_memory_with_format(data, image::ImageFormat::Qoi)
        .ok()
        .map(|i| i.to_rgba8())
}
