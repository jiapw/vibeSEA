//! Archive browsing: ZIP / RAR / 7z / TAR(.gz/.xz/.bz2) presented as virtual
//! folders.
//!
//! Entries inside an archive are addressed with a virtual path:
//! `<archive path>|<inner path>` — `|` is illegal in real Windows/Unix file
//! names, so the two halves are unambiguous. Inner paths always use `/`.
//!
//! Listings come from a small in-memory cache of the archive's table of
//! contents (keyed by path + mtime). Single entries are extracted fully in
//! memory — never to temporary files.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

use crate::fsops::{media_kind, DirEntryInfo, DirListing, MediaFileInfo, MediaKind};

pub const VIRTUAL_SEP: char = '|';

/// Hard cap for a single in-memory extraction (images/posters/clipboard).
const MAX_ENTRY_BYTES: u64 = 512 * 1024 * 1024;

/// Error sentinels the frontend matches on to pop the password dialog.
pub const ERR_PW_REQUIRED: &str = "password-required";
pub const ERR_PW_WRONG: &str = "password-wrong";
/// Sentinel for work abandoned because the user navigated away.
pub const ERR_CANCELLED: &str = "cancelled";

/// Cooperative cancellation: each flag pairs a live generation counter with
/// the generation this job was started for — the job is stale once any
/// counter moves past its generation.
#[derive(Clone, Default)]
pub struct CancelToken {
    pub flags: Vec<(std::sync::Arc<std::sync::atomic::AtomicU64>, u64)>,
}

impl CancelToken {
    pub fn hit(&self) -> bool {
        self.flags
            .iter()
            .any(|(cur, mine)| cur.load(std::sync::atomic::Ordering::Relaxed) > *mine)
    }
}

/// Read adapter that aborts long extractions when the token fires.
pub(crate) struct CancelRead<R> {
    inner: R,
    token: CancelToken,
    since_check: usize,
}

impl<R> CancelRead<R> {
    pub(crate) fn new(inner: R, token: CancelToken) -> Self {
        Self { inner, token, since_check: 0 }
    }
}

impl<R: Read> Read for CancelRead<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.since_check >= 256 * 1024 {
            self.since_check = 0;
            if self.token.hit() {
                return Err(std::io::Error::other(ERR_CANCELLED));
            }
        }
        let n = self.inner.read(buf)?;
        self.since_check += n;
        Ok(n)
    }
}

impl<R: std::io::Seek> std::io::Seek for CancelRead<R> {
    fn seek(&mut self, pos: std::io::SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(pos)
    }
}

/// Fold an io/format error into the cancelled sentinel when the token fired.
fn norm_cancel(e: String, token: &CancelToken) -> String {
    if token.hit() || e.contains(ERR_CANCELLED) {
        ERR_CANCELLED.to_string()
    } else {
        e
    }
}

fn map_rar_err(e: unrar::error::UnrarError, has_pw: bool) -> String {
    use unrar::error::Code;
    match e.code {
        Code::MissingPassword => ERR_PW_REQUIRED.to_string(),
        Code::BadPassword => ERR_PW_WRONG.to_string(),
        // Wrong content passwords in older RARs surface as CRC/data errors.
        Code::BadData if has_pw => ERR_PW_WRONG.to_string(),
        _ => e.to_string(),
    }
}

fn map_7z_err(e: sevenz_rust::Error, has_pw: bool) -> String {
    let s = format!("{e:?}");
    if s.contains("PasswordRequired") {
        return ERR_PW_REQUIRED.to_string();
    }
    if s.contains("MaybeBadPassword") || (has_pw && (s.contains("Checksum") || s.contains("crc"))) {
        return ERR_PW_WRONG.to_string();
    }
    e.to_string()
}

pub fn is_archive_path(p: &Path) -> bool {
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if name.ends_with(".tar.gz") || name.ends_with(".tar.xz") || name.ends_with(".tar.bz2") {
        return true;
    }
    matches!(
        name.rsplit('.').next().unwrap_or(""),
        "zip" | "rar" | "7z" | "tar" | "tgz" | "txz" | "tbz2" | "cbz" | "cbr" | "cb7"
    )
}

/// Split a virtual path into (archive, inner). Returns None for real paths.
pub fn split_virtual(path: &str) -> Option<(PathBuf, String)> {
    let idx = path.find(VIRTUAL_SEP)?;
    let (arc, inner) = path.split_at(idx);
    Some((PathBuf::from(arc), inner[1..].trim_matches('/').to_string()))
}

// ------------------------------------------------------------- TOC cache

#[derive(Clone)]
struct Entry {
    /// Normalized inner path, `/`-separated, no leading/trailing slash.
    path: String,
    is_dir: bool,
    size: u64,
    /// Content is encrypted (zip exposes this per entry; other formats
    /// signal encryption through open/read errors instead).
    encrypted: bool,
}

struct CachedToc {
    mtime_ms: u64,
    entries: Vec<Entry>,
}

static TOC_CACHE: Mutex<Option<HashMap<String, CachedToc>>> = Mutex::new(None);
const TOC_CACHE_CAP: usize = 8;

fn file_mtime_ms(p: &Path) -> u64 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn norm_inner(raw: &str) -> String {
    raw.replace('\\', "/").trim_matches('/').to_string()
}

/// Drop a cached TOC (called when the stored password changes so encrypted
/// listings get re-read).
pub fn invalidate(archive: &Path) {
    let key = archive.to_string_lossy().to_string();
    let mut guard = TOC_CACHE.lock().unwrap();
    if let Some(map) = guard.as_mut() {
        map.remove(&key);
    }
}

fn with_toc<R>(
    archive: &Path,
    pw: Option<&str>,
    f: impl FnOnce(&[Entry]) -> R,
) -> Result<R, String> {
    let key = archive.to_string_lossy().to_string();
    let mtime = file_mtime_ms(archive);
    {
        let guard = TOC_CACHE.lock().unwrap();
        if let Some(map) = guard.as_ref() {
            if let Some(c) = map.get(&key) {
                if c.mtime_ms == mtime {
                    return Ok(f(&c.entries));
                }
            }
        }
    }
    let entries = read_toc(archive, pw)?;
    let mut guard = TOC_CACHE.lock().unwrap();
    let map = guard.get_or_insert_with(HashMap::new);
    if map.len() >= TOC_CACHE_CAP && !map.contains_key(&key) {
        if let Some(k) = map.keys().next().cloned() {
            map.remove(&k);
        }
    }
    let c = map.entry(key).or_insert(CachedToc { mtime_ms: mtime, entries: Vec::new() });
    c.mtime_ms = mtime;
    c.entries = entries;
    Ok(f(&c.entries))
}

// ------------------------------------------------------------- format TOCs

enum Kind {
    Zip,
    Rar,
    SevenZ,
    Tar(Compression),
}

enum Compression {
    None,
    Gz,
    Xz,
    Bz2,
}

fn kind_of(p: &Path) -> Result<Kind, String> {
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        return Ok(Kind::Tar(Compression::Gz));
    }
    if name.ends_with(".tar.xz") || name.ends_with(".txz") {
        return Ok(Kind::Tar(Compression::Xz));
    }
    if name.ends_with(".tar.bz2") || name.ends_with(".tbz2") {
        return Ok(Kind::Tar(Compression::Bz2));
    }
    match name.rsplit('.').next().unwrap_or("") {
        "zip" | "cbz" => Ok(Kind::Zip),
        "rar" | "cbr" => Ok(Kind::Rar),
        "7z" | "cb7" => Ok(Kind::SevenZ),
        "tar" => Ok(Kind::Tar(Compression::None)),
        other => Err(format!("unsupported archive type: {other}")),
    }
}

fn tar_reader(p: &Path, c: &Compression) -> Result<Box<dyn Read>, String> {
    let f = std::fs::File::open(p).map_err(|e| e.to_string())?;
    Ok(match c {
        Compression::None => Box::new(f),
        Compression::Gz => Box::new(flate2::read::GzDecoder::new(f)),
        Compression::Xz => Box::new(xz2::read::XzDecoder::new(f)),
        Compression::Bz2 => Box::new(bzip2::read::BzDecoder::new(f)),
    })
}

fn read_toc(p: &Path, pw: Option<&str>) -> Result<Vec<Entry>, String> {
    match kind_of(p)? {
        Kind::Zip => {
            let f = std::fs::File::open(p).map_err(|e| e.to_string())?;
            let mut zip = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
            let mut out = Vec::with_capacity(zip.len());
            for i in 0..zip.len() {
                let e = zip.by_index_raw(i).map_err(|e| e.to_string())?;
                let raw = e.name_raw();
                // Names are UTF-8 when flagged; otherwise likely GBK (common
                // for Chinese-made zips).
                let name = if let Ok(s) = std::str::from_utf8(raw) {
                    s.to_string()
                } else {
                    encoding_rs::GBK.decode(raw).0.to_string()
                };
                out.push(Entry {
                    path: norm_inner(&name),
                    is_dir: e.is_dir(),
                    size: e.size(),
                    encrypted: e.encrypted(),
                });
            }
            Ok(out)
        }
        Kind::Rar => {
            let base = match pw {
                Some(pw) => unrar::Archive::with_password(p, pw),
                None => unrar::Archive::new(p),
            };
            let archive = base.open_for_listing().map_err(|e| map_rar_err(e, pw.is_some()))?;
            let mut out = Vec::new();
            for item in archive {
                let h = item.map_err(|e| map_rar_err(e, pw.is_some()))?;
                out.push(Entry {
                    path: norm_inner(&h.filename.to_string_lossy()),
                    is_dir: h.is_directory(),
                    size: h.unpacked_size,
                    encrypted: false,
                });
            }
            Ok(out)
        }
        Kind::SevenZ => {
            let password: sevenz_rust::Password = match pw {
                Some(pw) => pw.into(),
                None => "".into(),
            };
            let mut sz = sevenz_rust::SevenZReader::open(p, password)
                .map_err(|e| map_7z_err(e, pw.is_some()))?;
            let mut out = Vec::new();
            sz.for_each_entries(|entry, _reader| {
                out.push(Entry {
                    path: norm_inner(entry.name()),
                    is_dir: entry.is_directory(),
                    size: entry.size(),
                    encrypted: false,
                });
                Ok(true)
            })
            .map_err(|e| map_7z_err(e, pw.is_some()))?;
            Ok(out)
        }
        Kind::Tar(c) => {
            let mut ar = tar::Archive::new(tar_reader(p, &c)?);
            let mut out = Vec::new();
            for e in ar.entries().map_err(|e| e.to_string())? {
                let e = e.map_err(|e| e.to_string())?;
                let path = e.path().map_err(|e| e.to_string())?;
                out.push(Entry {
                    path: norm_inner(&path.to_string_lossy()),
                    is_dir: e.header().entry_type().is_dir(),
                    size: e.size(),
                    encrypted: false,
                });
            }
            Ok(out)
        }
    }
}

// ------------------------------------------------------------- listing

/// List one virtual directory level of an archive as a DirListing.
pub fn list_virtual(
    archive: &Path,
    inner: &str,
    arc_path_str: &str,
    pw: Option<&str>,
) -> Result<DirListing, String> {
    let inner = norm_inner(inner);
    let prefix = if inner.is_empty() { String::new() } else { format!("{inner}/") };
    let mtime = file_mtime_ms(archive);

    with_toc(archive, pw, |entries| {
        // Ask for a password up front when encrypted content is listed
        // without one (zip; other formats fail the listing itself instead).
        let needs_password = pw.is_none() && entries.iter().any(|e| e.encrypted);
        let mut dirs: HashMap<String, ()> = HashMap::new();
        let mut media: Vec<MediaFileInfo> = Vec::new();
        let mut others: Vec<MediaFileInfo> = Vec::new();

        for e in entries {
            if e.path.is_empty() || !e.path.starts_with(&prefix) {
                continue;
            }
            let rest = &e.path[prefix.len()..];
            if rest.is_empty() {
                continue;
            }
            match rest.find('/') {
                Some(idx) => {
                    // Deeper entry — surfaces as a first-level subdirectory.
                    dirs.entry(rest[..idx].to_string()).or_insert(());
                }
                None => {
                    if e.is_dir {
                        dirs.entry(rest.to_string()).or_insert(());
                    } else {
                        let virt = format!("{arc_path_str}{VIRTUAL_SEP}{}", e.path);
                        let pseudo = Path::new(&e.path);
                        let ext = pseudo
                            .extension()
                            .and_then(|x| x.to_str())
                            .unwrap_or("")
                            .to_ascii_lowercase();
                        let info = MediaFileInfo {
                            name: rest.to_string(),
                            path: virt,
                            size: e.size,
                            mtime_ms: mtime,
                            ext,
                            kind: match media_kind(pseudo) {
                                Some(MediaKind::Video) => "video",
                                Some(MediaKind::Image) => "image",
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
            }
        }

        let mut dir_infos: Vec<DirEntryInfo> = dirs
            .into_keys()
            .map(|name| DirEntryInfo {
                path: format!(
                    "{arc_path_str}{VIRTUAL_SEP}{}{}",
                    prefix,
                    name
                ),
                name,
                kind: "dir",
            })
            .collect();
        dir_infos.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

        DirListing {
            path: if inner.is_empty() {
                arc_path_str.to_string()
            } else {
                format!("{arc_path_str}{VIRTUAL_SEP}{inner}")
            },
            dirs: dir_infos,
            media,
            others,
            needs_password,
        }
    })
}

// ------------------------------------------------------------- verification

/// Cheap password check after the user typed one. Zip validates against the
/// first encrypted entry (ZipCrypto check byte / AES verifier); rar and 7z
/// validate whatever their headers allow — content-only encryption there
/// surfaces later through the password-wrong error path instead.
pub fn verify_password(archive: &Path, pw: Option<&str>) -> Result<bool, String> {
    match kind_of(archive)? {
        Kind::Zip => {
            let f = std::fs::File::open(archive).map_err(|e| e.to_string())?;
            let mut zip = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
            let mut enc_idx = None;
            for i in 0..zip.len() {
                let e = zip.by_index_raw(i).map_err(|e| e.to_string())?;
                if e.encrypted() && !e.is_dir() {
                    enc_idx = Some(i);
                    break;
                }
            }
            let Some(i) = enc_idx else { return Ok(true) };
            let Some(pw) = pw else { return Ok(false) };
            let verdict = match zip.by_index_decrypt(i, pw.as_bytes()) {
                Ok(mut e) => {
                    // ZipCrypto's check byte passes 1 in 256 wrong passwords —
                    // decode a little data to be sure.
                    let mut probe = [0u8; 4096];
                    match e.read(&mut probe) {
                        Ok(_) => Ok(true),
                        Err(_) => Ok(false),
                    }
                }
                Err(zip::result::ZipError::InvalidPassword) => Ok(false),
                Err(e) => Err(e.to_string()),
            };
            verdict
        }
        _ => {
            invalidate(archive);
            let entries = match read_toc(archive, pw) {
                Ok(entries) => entries,
                Err(e) if e == ERR_PW_REQUIRED || e == ERR_PW_WRONG => return Ok(false),
                Err(e) => return Err(e),
            };
            // Content-only encryption (names in plain headers) lists fine with
            // any password — prove it by decoding the smallest real entry.
            const VERIFY_READ_CAP: u64 = 32 * 1024 * 1024;
            let probe = entries
                .iter()
                .filter(|e| !e.is_dir && e.size > 0 && e.size <= VERIFY_READ_CAP)
                .min_by_key(|e| e.size)
                .map(|e| e.path.clone());
            if let Some(inner) = probe {
                match read_entry(archive, &inner, pw, &CancelToken::default()) {
                    Ok(_) => Ok(true),
                    Err(e) if e == ERR_PW_REQUIRED || e == ERR_PW_WRONG => Ok(false),
                    // Unrelated read hiccups shouldn't block the user.
                    Err(_) => Ok(true),
                }
            } else {
                Ok(true)
            }
        }
    }
}

// ------------------------------------------------------------- extraction

/// Extract a single entry fully into memory.
pub fn read_entry(
    archive: &Path,
    inner: &str,
    pw: Option<&str>,
    token: &CancelToken,
) -> Result<Vec<u8>, String> {
    let inner = norm_inner(inner);
    if token.hit() {
        return Err(ERR_CANCELLED.into());
    }

    // Size guard from the TOC before touching data.
    let (size, encrypted) = with_toc(archive, pw, |entries| {
        entries.iter().find(|e| e.path == inner).map(|e| (e.size, e.encrypted))
    })?
    .ok_or_else(|| format!("entry not found: {inner}"))?;
    if size > MAX_ENTRY_BYTES {
        return Err("entry too large to open in memory".into());
    }

    match kind_of(archive)? {
        Kind::Zip => {
            if encrypted && pw.is_none() {
                return Err(ERR_PW_REQUIRED.into());
            }
            let f = std::fs::File::open(archive).map_err(|e| e.to_string())?;
            let mut zip = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
            // Names may have been GBK-decoded for the TOC — match by index scan.
            for i in 0..zip.len() {
                let matches = {
                    let e = zip.by_index_raw(i).map_err(|e| e.to_string())?;
                    let raw = e.name_raw();
                    let name = if let Ok(s) = std::str::from_utf8(raw) {
                        s.to_string()
                    } else {
                        encoding_rs::GBK.decode(raw).0.to_string()
                    };
                    norm_inner(&name) == inner
                };
                if matches {
                    let mut buf = Vec::with_capacity(size as usize);
                    if encrypted {
                        let pw = pw.unwrap_or_default();
                        let e = zip.by_index_decrypt(i, pw.as_bytes()).map_err(|e| {
                            if matches!(e, zip::result::ZipError::InvalidPassword) {
                                ERR_PW_WRONG.to_string()
                            } else {
                                e.to_string()
                            }
                        })?;
                        let mut r = CancelRead::new(e, token.clone());
                        r.read_to_end(&mut buf).map_err(|err| {
                            let s = norm_cancel(err.to_string(), token);
                            if s == ERR_CANCELLED { s } else { ERR_PW_WRONG.to_string() }
                        })?;
                    } else {
                        let e = zip.by_index(i).map_err(|e| e.to_string())?;
                        let mut r = CancelRead::new(e, token.clone());
                        r.read_to_end(&mut buf)
                            .map_err(|err| norm_cancel(err.to_string(), token))?;
                    }
                    return Ok(buf);
                }
            }
            Err("entry not found in zip".into())
        }
        Kind::Rar => {
            let base = match pw {
                Some(pw) => unrar::Archive::with_password(archive, pw),
                None => unrar::Archive::new(archive),
            };
            let mut archive_h = base
                .open_for_processing()
                .map_err(|e| map_rar_err(e, pw.is_some()))?;
            loop {
                if token.hit() {
                    return Err(ERR_CANCELLED.into());
                }
                let Some(before) =
                    archive_h.read_header().map_err(|e| map_rar_err(e, pw.is_some()))?
                else {
                    break;
                };
                let name = norm_inner(&before.entry().filename.to_string_lossy());
                if name == inner {
                    let (bytes, _next) =
                        before.read().map_err(|e| map_rar_err(e, pw.is_some()))?;
                    return Ok(bytes);
                }
                archive_h = before.skip().map_err(|e| map_rar_err(e, pw.is_some()))?;
            }
            Err("entry not found in rar".into())
        }
        Kind::SevenZ => {
            let password: sevenz_rust::Password = match pw {
                Some(pw) => pw.into(),
                None => "".into(),
            };
            let mut sz = sevenz_rust::SevenZReader::open(archive, password)
                .map_err(|e| map_7z_err(e, pw.is_some()))?;
            let mut out: Option<Vec<u8>> = None;
            sz.for_each_entries(|entry, reader| {
                if norm_inner(entry.name()) == inner {
                    let mut buf = Vec::with_capacity(entry.size() as usize);
                    CancelRead::new(&mut *reader, token.clone()).read_to_end(&mut buf)?;
                    out = Some(buf);
                    Ok(false) // stop iterating
                } else {
                    // Must drain the entry's reader to advance solid streams.
                    std::io::copy(
                        &mut CancelRead::new(&mut *reader, token.clone()),
                        &mut std::io::sink(),
                    )?;
                    Ok(true)
                }
            })
            .map_err(|e| norm_cancel(map_7z_err(e, pw.is_some()), token))?;
            out.ok_or_else(|| "entry not found in 7z".into())
        }
        Kind::Tar(c) => {
            let mut ar = tar::Archive::new(tar_reader(archive, &c)?);
            for e in ar.entries().map_err(|e| e.to_string())? {
                if token.hit() {
                    return Err(ERR_CANCELLED.into());
                }
                let mut e = e.map_err(|e| e.to_string())?;
                let path = e.path().map_err(|e| e.to_string())?;
                if norm_inner(&path.to_string_lossy()) == inner {
                    let mut buf = Vec::with_capacity(size as usize);
                    CancelRead::new(&mut e, token.clone())
                        .read_to_end(&mut buf)
                        .map_err(|err| norm_cancel(err.to_string(), token))?;
                    return Ok(buf);
                }
            }
            Err("entry not found in tar".into())
        }
    }
}
