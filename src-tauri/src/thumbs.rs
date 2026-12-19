//! Thumbnail pipeline.
//!
//! Grid thumbnails are generated in Rust worker threads (parallel, off the
//! UI thread) and cached on disk keyed by (path, mtime, bucket). The webview
//! then loads only tiny files through the asset protocol, which keeps the
//! first paint fast and revisits instant.
//!
//! Formats Rust cannot decode (SVG, AVIF) fall back to the original file —
//! the webview decodes those natively. Video posters are captured by the
//! webview itself (first playable frame) and stored into the same cache via
//! `save_poster_bytes`.

use std::io::{BufWriter, Write};
use std::path::Path;

use image::DynamicImage;
use serde::Serialize;

#[derive(Serialize, Clone)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum ThumbResult {
    /// A cached or freshly generated thumbnail exists at `thumb`.
    /// Dimensions of the ORIGINAL image are included when known (fresh
    /// generation only — cache hits do not re-open the source).
    Ready {
        thumb: String,
        width: Option<u32>,
        height: Option<u32>,
    },
    /// Let the webview load the original file (SVG/AVIF/undecodable).
    Original,
    /// Video without a cached poster: the frontend must capture one.
    PosterNeeded,
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

pub fn cache_key(path: &Path, mtime_ms: u64) -> String {
    let s = path.to_string_lossy();
    let s = if cfg!(windows) { s.to_lowercase() } else { s.to_string() };
    format!("{:016x}", fnv1a64(format!("{s}|{mtime_ms}").as_bytes()))
}

pub fn find_cached(dir: &Path, key: &str, bucket: u32) -> Option<String> {
    for ext in ["jpg", "png"] {
        let p = dir.join(format!("{key}-{bucket}.{ext}"));
        if p.is_file() {
            return Some(p.to_string_lossy().to_string());
        }
    }
    None
}

fn write_atomic(out: &Path, write: impl FnOnce(&mut BufWriter<std::fs::File>) -> std::io::Result<()>) -> std::io::Result<()> {
    let tmp = out.with_extension(format!("tmp{}", std::process::id()));
    let result = (|| {
        let mut w = BufWriter::new(std::fs::File::create(&tmp)?);
        write(&mut w)?;
        w.flush()
    })();
    match result {
        Ok(()) => std::fs::rename(&tmp, out).or_else(|_| {
            // Concurrent generation raced us; the other copy is fine.
            let _ = std::fs::remove_file(&tmp);
            if out.is_file() { Ok(()) } else { Err(std::io::Error::other("rename failed")) }
        }),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// Decode + downscale an image into the cache. Returns `None` when the image
/// crate cannot decode this file (caller may try libmpv next).
pub fn generate_image_thumb(
    dir: &Path,
    key: &str,
    bucket: u32,
    src: &Path,
) -> Option<(String, u32, u32)> {
    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let reader = image::ImageReader::open(src).ok()?.with_guessed_format().ok()?;
    let img = reader.decode().ok()?;
    let img = apply_exif_orientation(src, img, &ext);
    let (ow, oh) = (img.width(), img.height());

    let thumb = if ow <= bucket && oh <= bucket {
        img
    } else {
        img.thumbnail(bucket, bucket)
    };
    let has_alpha = thumb.color().has_alpha();
    let name = format!("{key}-{bucket}.{}", if has_alpha { "png" } else { "jpg" });
    let out = dir.join(&name);

    let ok = write_atomic(&out, |w| {
        if has_alpha {
            thumb
                .write_to(w, image::ImageFormat::Png)
                .map_err(std::io::Error::other)
        } else {
            let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(w, 84);
            thumb
                .to_rgb8()
                .write_with_encoder(enc)
                .map_err(std::io::Error::other)
        }
    })
    .is_ok();

    if ok {
        Some((out.to_string_lossy().to_string(), ow, oh))
    } else {
        None
    }
}

/// Store a webview-captured video poster (already JPEG-encoded).
pub fn save_poster_bytes(dir: &Path, key: &str, bucket: u32, bytes: &[u8]) -> Result<String, String> {
    let out = dir.join(video_poster_name(key, bucket));
    write_atomic(&out, |w| w.write_all(bytes)).map_err(|e| e.to_string())?;
    Ok(out.to_string_lossy().to_string())
}

/// Cache name for video posters. Version suffix history: v1 grabbed a fixed
/// 1s frame (often black); v2 added proportional seeks + luma check; v3 adds
/// detail-aware picking (Laplacian energy) — bumping the suffix regenerates
/// existing posters with the newest picker.
pub fn video_poster_name(key: &str, bucket: u32) -> String {
    format!("{key}-{bucket}v3.jpg")
}

pub fn find_cached_video(dir: &Path, key: &str, bucket: u32) -> Option<String> {
    let p = dir.join(video_poster_name(key, bucket));
    if p.is_file() {
        Some(p.to_string_lossy().to_string())
    } else {
        None
    }
}

/// Poster frame for a video, extracted headlessly with the embedded libmpv
/// (15%/35%/60% candidates + black-frame rejection happen inside the
/// grabber). Zero external processes.
pub fn generate_video_thumb_native(dir: &Path, key: &str, bucket: u32, src: &Path) -> Option<String> {
    let (jpeg, _w, _h) = crate::player::grab_frame_jpeg(src, bucket, true)?;
    let out = dir.join(video_poster_name(key, bucket));
    write_atomic(&out, |w| w.write_all(&jpeg)).ok()?;
    Some(out.to_string_lossy().to_string())
}

/// Thumbnail for a still image the image crate cannot decode (HEIC/HEIF,
/// exotic TIFFs …) — the embedded libmpv opens these as single-frame video.
pub fn generate_image_thumb_native(dir: &Path, key: &str, bucket: u32, src: &Path) -> Option<String> {
    let (jpeg, _w, _h) = crate::player::grab_frame_jpeg(src, bucket, false)?;
    let out = dir.join(format!("{key}-{bucket}.jpg"));
    write_atomic(&out, |w| w.write_all(&jpeg)).ok()?;
    Some(out.to_string_lossy().to_string())
}

/// Decode one frame of an image fully in memory — nothing is written to the
/// cache. Used for TIFF/HEIC/HEIF, which are decoded on demand per user
/// preference. Tries the image crate first, then the embedded libmpv.
/// Returns JPEG bytes plus the ORIGINAL dimensions when known.
///
/// Policy note: all transient data in this module moves through pipes and
/// memory. The `.tmp` staging files inside the cache directory are the
/// atomic-rename half of persistent cache writes (must stay on the same
/// volume as their target) — the OS temp directory is never used.
pub fn decode_frame_bytes(src: &Path, max_edge: u32) -> Option<(Vec<u8>, u32, u32)> {
    if let Some(reader) = image::ImageReader::open(src)
        .ok()
        .and_then(|r| r.with_guessed_format().ok())
    {
        if let Ok(img) = reader.decode() {
            let ext = src
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let img = apply_exif_orientation(src, img, &ext);
            let (ow, oh) = (img.width(), img.height());
            let scaled = if ow > max_edge || oh > max_edge {
                img.thumbnail(max_edge, max_edge)
            } else {
                img
            };
            let mut buf = Vec::new();
            let mut cur = std::io::Cursor::new(&mut buf);
            let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut cur, 86);
            if scaled.to_rgb8().write_with_encoder(enc).is_ok() {
                return Some((buf, ow, oh));
            }
        }
    }

    // Embedded libmpv fallback (HEIC/HEIF …) — fully in memory.
    let (jpeg, w, h) = crate::player::grab_frame_jpeg(src, max_edge, false)?;
    Some((jpeg, w, h))
}

fn apply_orientation(img: DynamicImage, o: u32) -> DynamicImage {
    match o {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate270().fliph(),
        8 => img.rotate270(),
        _ => img,
    }
}

fn exif_orientation<R: std::io::BufRead + std::io::Seek>(reader: &mut R) -> u32 {
    exif::Reader::new()
        .read_from_container(reader)
        .ok()
        .and_then(|meta| {
            meta.get_field(exif::Tag::Orientation, exif::In::PRIMARY)
                .and_then(|f| f.value.get_uint(0))
        })
        .unwrap_or(1)
}

fn apply_exif_orientation(path: &Path, img: DynamicImage, ext: &str) -> DynamicImage {
    if !matches!(ext, "jpg" | "jpeg" | "jfif" | "pjpeg" | "pjp") {
        return img;
    }
    let Ok(file) = std::fs::File::open(path) else {
        return img;
    };
    let mut reader = std::io::BufReader::new(file);
    let o = exif_orientation(&mut reader);
    apply_orientation(img, o)
}

/// In-memory variants for archive entries (bytes never touch the disk except
/// as the generated cache thumbnail itself).
pub(crate) fn encode_thumb(dir: &Path, key: &str, bucket: u32, img: DynamicImage) -> Option<(String, u32, u32)> {
    let (ow, oh) = (img.width(), img.height());
    let thumb = if ow <= bucket && oh <= bucket { img } else { img.thumbnail(bucket, bucket) };
    let has_alpha = thumb.color().has_alpha();
    let name = format!("{key}-{bucket}.{}", if has_alpha { "png" } else { "jpg" });
    let out = dir.join(&name);
    let ok = write_atomic(&out, |w| {
        if has_alpha {
            thumb.write_to(w, image::ImageFormat::Png).map_err(std::io::Error::other)
        } else {
            let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(w, 84);
            thumb.to_rgb8().write_with_encoder(enc).map_err(std::io::Error::other)
        }
    })
    .is_ok();
    if ok {
        Some((out.to_string_lossy().to_string(), ow, oh))
    } else {
        None
    }
}

fn decode_from_bytes(bytes: &[u8], ext: &str) -> Option<DynamicImage> {
    let img = image::load_from_memory(bytes).ok()?;
    if matches!(ext, "jpg" | "jpeg" | "jfif" | "pjpeg" | "pjp") {
        let mut cur = std::io::Cursor::new(bytes);
        let o = exif_orientation(&mut cur);
        Some(apply_orientation(img, o))
    } else {
        Some(img)
    }
}

/// Cached grid thumbnail generated from in-memory bytes (archive entries).
pub fn generate_image_thumb_from_bytes(
    dir: &Path,
    key: &str,
    bucket: u32,
    bytes: &[u8],
    ext: &str,
) -> Option<(String, u32, u32)> {
    encode_thumb(dir, key, bucket, decode_from_bytes(bytes, ext)?)
}

/// Full in-memory decode of archive-entry bytes → JPEG (viewer renditions).
pub fn decode_frame_from_bytes(bytes: &[u8], max_edge: u32, ext: &str) -> Option<Vec<u8>> {
    let img = decode_from_bytes(bytes, ext)?;
    let scaled = if img.width() > max_edge || img.height() > max_edge {
        img.thumbnail(max_edge, max_edge)
    } else {
        img
    };
    let mut buf = Vec::new();
    let mut cur = std::io::Cursor::new(&mut buf);
    let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut cur, 86);
    if scaled.to_rgb8().write_with_encoder(enc).is_ok() {
        Some(buf)
    } else {
        None
    }
}
