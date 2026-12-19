//! Radiance RGBE and OpenEXR. Keep scene-linear values until the final
//! display transform so negative exposure can recover highlights.

use crate::archive::{self, CancelRead, CancelToken};
use half::f16;
use image::{DynamicImage, ImageDecoder, RgbaImage};
use std::io::{BufRead, BufReader, Cursor, Read, Seek};
use std::path::Path;

pub fn is_hdr(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "hdr" | "rgbe" | "exr"))
}

fn check(token: &CancelToken) -> Result<(), String> {
    if token.hit() {
        Err(archive::ERR_CANCELLED.into())
    } else {
        Ok(())
    }
}

pub fn load(path: &Path, pw: Option<&str>, token: &CancelToken) -> Result<DynamicImage, String> {
    check(token)?;
    let result = if let Some((arc, inner)) = archive::split_virtual(&path.to_string_lossy()) {
        let bytes = archive::read_entry(&arc, &inner, pw, token)?;
        decode(Cursor::new(bytes), token)
    } else {
        decode(std::fs::File::open(path).map_err(|e| e.to_string())?, token)
    };
    check(token)?;
    result
}

fn decode<R: Read + Seek>(input: R, token: &CancelToken) -> Result<DynamicImage, String> {
    let mut reader = BufReader::new(CancelRead::new(input, token.clone()));
    let header = reader.fill_buf().map_err(|e| e.to_string())?;
    if header.starts_with(b"#?RADIANCE") || header.starts_with(b"#?RGBE") {
        // The older RGBE signature is a comment to the non-strict parser.
        let strict = header.starts_with(b"#?RADIANCE");
        let decoder = image::codecs::hdr::HdrDecoder::with_strictness(reader, strict)
            .map_err(|e| e.to_string())?;
        read_float(decoder)
    } else {
        let decoder =
            image::codecs::openexr::OpenExrDecoder::new(reader).map_err(|e| e.to_string())?;
        read_float(decoder)
    }
}

fn read_float(decoder: impl ImageDecoder) -> Result<DynamicImage, String> {
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || decoder.total_bytes() > 512 * 1024 * 1024 {
        return Err("unsupported HDR dimensions".into());
    }
    DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())
}

// Bound the IPC payload even for large panoramas. The header carries both
// original and preview dimensions so zoom/rotation use the source geometry.
fn size(img: &DynamicImage, edge: u32) -> (u32, u32) {
    let (w, h) = (img.width() as f64, img.height() as f64);
    let scale = (edge as f64 / w.max(h))
        .min((8_388_608.0 / (w * h)).sqrt())
        .min(1.0);
    (
        (w * scale).round().max(1.0) as u32,
        (h * scale).round().max(1.0) as u32,
    )
}

/// Box-filter in linear light. The integer thumbnail routine would add a
/// rounding bias to floating-point values. EXR stores associated alpha.
fn sample(
    img: &DynamicImage,
    w: u32,
    h: u32,
    token: &CancelToken,
    mut emit: impl FnMut([f32; 4]),
) -> Result<(), String> {
    let (pixels, channels) = match img {
        DynamicImage::ImageRgb32F(buf) => (buf.as_raw(), 3),
        DynamicImage::ImageRgba32F(buf) => (buf.as_raw(), 4),
        _ => return Err("expected floating-point HDR pixels".into()),
    };
    let (sw, sh) = (img.width() as usize, img.height() as usize);
    let (w, h) = (w as usize, h as usize);
    for y in 0..h {
        check(token)?;
        let (top, bottom) = (y * sh / h, (y + 1) * sh / h);
        for x in 0..w {
            let (left, right) = (x * sw / w, (x + 1) * sw / w);
            let mut sum = [0.0f32; 4];
            for row in top..bottom {
                let start = (row * sw + left) * channels;
                let end = (row * sw + right) * channels;
                for p in pixels[start..end].chunks_exact(channels) {
                    for c in 0..3 {
                        sum[c] += p[c].max(0.0).min(f16::MAX.to_f32());
                    }
                    sum[3] += if channels == 4 {
                        p[3].max(0.0).min(1.0)
                    } else {
                        1.0
                    };
                }
            }
            let inv = if sum[3] >= f32::MIN_POSITIVE {
                1.0 / sum[3]
            } else {
                0.0
            };
            let alpha = sum[3] / ((right - left) * (bottom - top)) as f32;
            emit([sum[0] * inv, sum[1] * inv, sum[2] * inv, alpha]);
        }
    }
    Ok(())
}

/// Little-endian u32 source width/height and preview width/height, followed
/// by RGB binary16 (nonnegative) and one linear u16 opacity per pixel.
pub fn preview(img: &DynamicImage, token: &CancelToken) -> Result<Vec<u8>, String> {
    let (w, h) = size(img, 4096);
    let mut bytes = Vec::with_capacity(16 + w as usize * h as usize * 8);
    for v in [img.width(), img.height(), w, h] {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    sample(img, w, h, token, |p| {
        for &c in &p[..3] {
            bytes.extend_from_slice(&f16::from_f32(c.min(f16::MAX.to_f32())).to_le_bytes());
        }
        bytes.extend_from_slice(&((p[3] * 65535.0).round() as u16).to_le_bytes());
    })?;
    Ok(bytes)
}

// Same Reinhard curve and sRGB transfer as the viewer at 0 EV.
fn display(linear: f32) -> u8 {
    let v = linear / (1.0 + linear);
    let srgb = if v <= 0.0031308 {
        12.92 * v
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (srgb * 255.0).round() as u8
}

pub fn thumbnail(
    img: &DynamicImage,
    bucket: u32,
    token: &CancelToken,
) -> Result<DynamicImage, String> {
    let (w, h) = size(img, bucket);
    let mut bytes = Vec::with_capacity(w as usize * h as usize * 4);
    sample(img, w, h, token, |[r, g, b, a]| {
        bytes.extend_from_slice(&[
            display(r),
            display(g),
            display(b),
            (255.0 * a).round() as u8,
        ]);
    })?;
    let rgba = RgbaImage::from_raw(w, h, bytes).ok_or("invalid HDR thumbnail")?;
    Ok(DynamicImage::ImageRgba8(rgba))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba32FImage};

    #[test]
    fn radiance_signatures_keep_highlights_and_average_in_linear_light() {
        let token = CancelToken::default();
        for signature in ["#?RADIANCE", "#?RGBE"] {
            let mut bytes =
                format!("{signature}\nFORMAT=32-bit_rle_rgbe\n\n-Y 1 +X 2\n").into_bytes();
            bytes.extend_from_slice(&[0, 0, 0, 0, 128, 64, 32, 131]);
            let img = decode(Cursor::new(bytes), &token).unwrap();
            let frame = preview(&img, &token).unwrap();
            assert_eq!(frame.len(), 16 + 2 * 8);
            assert_eq!(&frame[24..26], &f16::from_f32(4.0).to_le_bytes());
            let thumb = thumbnail(&img, 1, &token).unwrap().into_rgba8();
            assert_eq!(thumb.get_pixel(0, 0).0, [213, 188, 156, 255]);
        }
    }

    #[test]
    fn exr_alpha_is_preserved_and_color_is_unassociated() {
        let pixels = Rgba32FImage::from_raw(1, 1, vec![2., 0.5, 0., 0.5]).unwrap();
        let mut file = Cursor::new(Vec::new());
        DynamicImage::ImageRgba32F(pixels)
            .write_to(&mut file, ImageFormat::OpenExr)
            .unwrap();
        file.set_position(0);
        let token = CancelToken::default();
        let img = decode(file, &token).unwrap();
        let frame = preview(&img, &token).unwrap();
        assert_eq!(&frame[16..18], &f16::from_f32(4.0).to_le_bytes());
        assert_eq!(&frame[22..24], &32768u16.to_le_bytes());
        assert_eq!(
            thumbnail(&img, 2, &token)
                .unwrap()
                .into_rgba8()
                .get_pixel(0, 0)
                .0,
            [231, 188, 0, 128]
        );
    }

    #[test]
    fn malformed_incomplete_and_oversized_images_fail_early() {
        for input in [
            "broken",
            "#?RADIANCE\n\n-Y 1 +X 1\n",
            "#?RADIANCE\n\n-Y 20000 +X 20000\n",
        ] {
            assert!(decode(Cursor::new(input), &CancelToken::default()).is_err());
        }
    }

    #[test]
    fn stale_jobs_stop_and_extensions_are_case_insensitive() {
        use std::sync::{atomic::AtomicU64, Arc};
        for name in ["studio.HDR", "room.rgbe", "pack.zip|scene.ExR"] {
            assert!(is_hdr(Path::new(name)));
            assert!(matches!(
                crate::fsops::media_kind(Path::new(name)),
                Some(crate::fsops::MediaKind::Image)
            ));
        }
        assert!(!is_hdr(Path::new("scene.hdr.png")));
        let token = CancelToken {
            flags: vec![(Arc::new(AtomicU64::new(2)), 1)],
        };
        let img = DynamicImage::new_rgb32f(2, 1);
        assert_eq!(preview(&img, &token).unwrap_err(), archive::ERR_CANCELLED);
        assert_eq!(
            thumbnail(&img, 1, &token).unwrap_err(),
            archive::ERR_CANCELLED
        );
    }
}
