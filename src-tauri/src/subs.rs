//! External subtitle discovery + conversion for webview playback.
//!
//! The native (libmpv) player auto-loads subtitles itself (`sub-auto=fuzzy`);
//! this module covers videos played by the webview's own <video> element,
//! which only understands WebVTT. We find a sibling subtitle file matching
//! the video's name (`movie.srt`, `movie.chs.ass`, …), decode it (UTF-8 or
//! GBK), convert to VTT in memory and hand the text to the frontend — no
//! temporary files involved.

use std::path::{Path, PathBuf};

fn decode_text(bytes: &[u8]) -> String {
    // BOM-marked or valid UTF-8 first; otherwise assume GBK (the most common
    // legacy encoding for Chinese subtitle files).
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(&bytes[3..]).to_string();
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }
    let (s, _, _) = encoding_rs::GBK.decode(bytes);
    s.to_string()
}

fn sub_priority(ext: &str) -> Option<i32> {
    match ext {
        "vtt" => Some(3),
        "srt" => Some(2),
        "ass" | "ssa" => Some(1),
        _ => None,
    }
}

/// Find the best-matching subtitle file next to `video`.
pub fn find_subtitle(video: &Path) -> Option<PathBuf> {
    let dir = video.parent()?;
    let stem = video.file_stem()?.to_string_lossy().to_lowercase();
    let mut best: Option<(i32, PathBuf)> = None;

    for ent in std::fs::read_dir(dir).ok()?.flatten() {
        let p = ent.path();
        if !p.is_file() {
            continue;
        }
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let Some(pri) = sub_priority(&ext) else { continue };
        let fstem = match p.file_stem() {
            Some(s) => s.to_string_lossy().to_lowercase(),
            None => continue,
        };
        let matches = fstem == stem
            || (fstem.starts_with(&stem)
                && matches!(fstem.as_bytes().get(stem.len()), Some(b'.') | Some(b'-') | Some(b'_')));
        if !matches {
            continue;
        }
        let score = pri + if fstem == stem { 10 } else { 0 };
        if best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
            best = Some((score, p));
        }
    }
    best.map(|(_, p)| p)
}

/// Load + convert the best matching subtitle to WebVTT text.
pub fn load_vtt_for(video: &Path) -> Option<String> {
    let path = find_subtitle(video)?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let text = decode_text(&std::fs::read(&path).ok()?);
    match ext.as_str() {
        "vtt" => Some(ensure_vtt_header(text)),
        "srt" => Some(srt_to_vtt(&text)),
        "ass" | "ssa" => ass_to_vtt(&text),
        _ => None,
    }
}

fn ensure_vtt_header(text: String) -> String {
    if text.trim_start().starts_with("WEBVTT") {
        text
    } else {
        format!("WEBVTT\n\n{text}")
    }
}

fn srt_to_vtt(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    out.push_str("WEBVTT\n\n");
    for line in text.lines() {
        if line.contains("-->") {
            // 00:01:02,345 --> 00:01:04,567  →  dots instead of commas
            out.push_str(&line.replace(',', "."));
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

/// Minimal ASS/SSA → VTT: keeps text + timing, strips override tags/styles.
fn ass_to_vtt(text: &str) -> Option<String> {
    let mut format: Option<Vec<String>> = None;
    let mut cues: Vec<(String, String, String)> = Vec::new();

    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("Format:") {
            format = Some(rest.split(',').map(|s| s.trim().to_lowercase()).collect());
        } else if let Some(rest) = line.strip_prefix("Dialogue:") {
            let fmt = format.clone().unwrap_or_else(|| {
                "layer,start,end,style,name,marginl,marginr,marginv,effect,text"
                    .split(',')
                    .map(str::to_string)
                    .collect()
            });
            let n = fmt.len();
            let fields: Vec<&str> = rest.splitn(n, ',').collect();
            if fields.len() < n {
                continue;
            }
            let idx = |k: &str| fmt.iter().position(|f| f == k);
            let (Some(si), Some(ei), Some(ti)) = (idx("start"), idx("end"), idx("text")) else {
                continue;
            };
            let start = ass_time_to_vtt(fields[si].trim());
            let end = ass_time_to_vtt(fields[ei].trim());
            let body = strip_ass_tags(fields[ti]);
            if let (Some(s), Some(e)) = (start, end) {
                if !body.trim().is_empty() {
                    cues.push((s, e, body));
                }
            }
        }
    }

    if cues.is_empty() {
        return None;
    }
    let mut out = String::from("WEBVTT\n\n");
    for (s, e, body) in cues {
        out.push_str(&format!("{s} --> {e}\n{body}\n\n"));
    }
    Some(out)
}

/// "0:01:02.34" → "00:01:02.340"
fn ass_time_to_vtt(t: &str) -> Option<String> {
    let parts: Vec<&str> = t.split(':').collect();
    if parts.len() != 3 {
        return None;
    }
    let h: u32 = parts[0].parse().ok()?;
    let m: u32 = parts[1].parse().ok()?;
    let sec: f64 = parts[2].parse().ok()?;
    let whole = sec.floor() as u32;
    let ms = ((sec - whole as f64) * 1000.0).round() as u32;
    Some(format!("{h:02}:{m:02}:{whole:02}.{ms:03}"))
}

fn strip_ass_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut depth = 0;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' => depth += 1,
            '}' => depth = (depth - 1).max(0),
            '\\' if depth == 0 => {
                // \N, \n → newline; \h → space
                match chars.peek() {
                    Some('N') | Some('n') => {
                        chars.next();
                        out.push('\n');
                    }
                    Some('h') => {
                        chars.next();
                        out.push(' ');
                    }
                    _ => out.push(c),
                }
            }
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}
