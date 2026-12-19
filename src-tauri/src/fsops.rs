use serde::Serialize;
use std::path::{Path, PathBuf};

/// Most images use the webview. TIFF/HEIF and scene-linear HDR use Rust previews.
pub const IMAGE_EXTENSIONS: [&str; 20] = [
    "jpg", "jpeg", "jfif", "pjpeg", "pjp", "png", "apng", "gif", "webp", "avif", "bmp", "ico",
    "svg", "tif", "tiff", "heic", "heif", "hdr", "rgbe", "exr",
];

/// Video containers we list. The webview plays what its codecs allow
/// (mp4/webm/ogv and h264 .mov everywhere); the rest still get libmpv
/// posters and an "open in system player" fallback.
pub const VIDEO_EXTENSIONS: [&str; 14] = [
    "mp4", "m4v", "webm", "ogv", "mov", "avi", "mkv", "rmvb", "rm", "flv", "wmv", "mpg", "mpeg",
    "3gp",
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Image,
    Video,
}

pub fn media_kind(p: &Path) -> Option<MediaKind> {
    let ext = p.extension()?.to_str()?.to_ascii_lowercase();
    if IMAGE_EXTENSIONS.contains(&ext.as_str()) {
        Some(MediaKind::Image)
    } else if VIDEO_EXTENSIONS.contains(&ext.as_str()) {
        Some(MediaKind::Video)
    } else {
        None
    }
}

const WINDOWS_JUNK: [&str; 4] = [
    "$recycle.bin",
    "system volume information",
    "$sysreset",
    "recovery",
];

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct DirEntryInfo {
    pub name: String,
    pub path: String,
    /// "dir" | "archive" — archives are browsed exactly like directories.
    pub kind: &'static str,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct MediaFileInfo {
    pub name: String,
    pub path: String,
    pub size: u64,
    pub mtime_ms: u64,
    pub ext: String,
    /// "image" | "video" | "other"
    pub kind: &'static str,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct DirListing {
    pub path: String,
    pub dirs: Vec<DirEntryInfo>,
    pub media: Vec<MediaFileInfo>,
    /// Non-media, non-archive files ("show all files"; grid renders them
    /// after media and archives).
    pub others: Vec<MediaFileInfo>,
    /// Encrypted archive content listed without a stored password — the
    /// frontend prompts for one up front.
    pub needs_password: bool,
}


/// Case-normalized canonical key used for prefix comparisons.
/// Canonicalization also resolves symlinks, so links cannot escape a root.
fn norm_key(p: &Path) -> String {
    let c = dunce::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let s = c.to_string_lossy().to_string();
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s
    }
}

pub fn path_within(p: &Path, roots: &[PathBuf]) -> bool {
    // Virtual archive paths ("C:\a.zip|inner/x.jpg"): authorization is
    // decided by the real archive file's location.
    let s = p.to_string_lossy();
    if let Some(idx) = s.find(crate::archive::VIRTUAL_SEP) {
        let real = PathBuf::from(&s[..idx]);
        return path_within(&real, roots);
    }
    let key = norm_key(p);
    roots.iter().any(|r| {
        let rk = norm_key(r);
        // Drive roots canonicalize WITH a trailing separator ("W:\"), so
        // build the child prefix from the trimmed form — otherwise the
        // prefix becomes "W:\\" and every subfolder of a drive root is
        // wrongly rejected.
        let rk_trim = rk.trim_end_matches(['\\', '/']);
        let prefix = format!("{}{}", rk_trim, std::path::MAIN_SEPARATOR);
        key == rk || key == rk_trim || key.starts_with(&prefix)
    })
}

#[cfg(windows)]
fn is_hidden_attr(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    // FILE_ATTRIBUTE_HIDDEN
    meta.file_attributes() & 0x2 != 0
}

#[cfg(not(windows))]
fn is_hidden_attr(_meta: &std::fs::Metadata) -> bool {
    false
}

pub fn read_directory(dir: &Path, show_hidden: bool, dirs_only: bool) -> Result<DirListing, String> {
    let rd = std::fs::read_dir(dir).map_err(|e| e.to_string())?;
    let mut dirs = Vec::new();
    let mut media = Vec::new();
    let mut others = Vec::new();

    for ent in rd.flatten() {
        let name = ent.file_name().to_string_lossy().to_string();
        let file_type = match ent.file_type() {
            Ok(t) => t,
            Err(_) => continue,
        };
        let dot_hidden = name.starts_with('.');

        if file_type.is_dir() {
            if !show_hidden {
                if dot_hidden || WINDOWS_JUNK.contains(&name.to_lowercase().as_str()) {
                    continue;
                }
                if let Ok(meta) = ent.metadata() {
                    if is_hidden_attr(&meta) {
                        continue;
                    }
                }
            }
            dirs.push(DirEntryInfo {
                name,
                path: ent.path().to_string_lossy().to_string(),
                kind: "dir",
            });
        } else if file_type.is_file() {
            let p = ent.path();
            // Archives are browsable — surface them alongside directories.
            if crate::archive::is_archive_path(&p) {
                if !show_hidden && dot_hidden {
                    continue;
                }
                dirs.push(DirEntryInfo {
                    name,
                    path: p.to_string_lossy().to_string(),
                    kind: "archive",
                });
                continue;
            }
            if dirs_only {
                continue;
            }
            let meta = match ent.metadata() {
                Ok(m) => m,
                Err(_) => continue,
            };
            if !show_hidden && (dot_hidden || is_hidden_attr(&meta)) {
                continue;
            }
            let mtime_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let info = MediaFileInfo {
                name,
                path: p.to_string_lossy().to_string(),
                size: meta.len(),
                mtime_ms,
                ext,
                kind: match media_kind(&p) {
                    Some(MediaKind::Image) => "image",
                    Some(MediaKind::Video) => "video",
                    None => "other",
                },
            };
            if info.kind == "other" {
                others.push(info);
            } else {
                media.push(info);
            }
        }
    }

    Ok(DirListing {
        path: dir.to_string_lossy().to_string(),
        dirs,
        media,
        others,
        needs_password: false,
    })
}
