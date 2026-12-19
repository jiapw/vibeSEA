#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod archive;
mod fsops;
mod hdr;
mod integration;
mod menu;
mod passwords;
mod player;
mod resume;
mod settings;
mod subs;
mod thumbs;

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

use fsops::DirListing;
use settings::Settings;
use thumbs::ThumbResult;

#[cfg(target_os = "windows")]
const PLATFORM: &str = "windows";
#[cfg(target_os = "macos")]
const PLATFORM: &str = "macos";
#[cfg(all(unix, not(target_os = "macos")))]
const PLATFORM: &str = "linux";

/// What the process was asked to open on its command line (file association,
/// Explorer context menu, "Open with…").
#[derive(Clone)]
enum CliOpen {
    /// A media file: viewer mode — lightbox over the containing folder,
    /// sidebar hidden, no workspace persistence.
    ViewFile(PathBuf),
    /// A folder or an archive: open as a normal workspace root.
    OpenRoot(PathBuf),
}

pub struct AppState {
    settings: Mutex<Settings>,
    roots: Mutex<Vec<PathBuf>>,
    watcher: Mutex<Option<notify::RecommendedWatcher>>,
    cli_open: Mutex<Option<CliOpen>>,
    /// Viewer-mode instances never persist workspace state (last dir/roots,
    /// recents) so they don't interfere with regular windows.
    viewer: std::sync::atomic::AtomicBool,
}

impl AppState {
    fn is_viewer(&self) -> bool {
        self.viewer.load(std::sync::atomic::Ordering::Relaxed)
    }
}

pub struct ThumbState {
    dir: PathBuf,
    /// Caps concurrent decodes so a large folder cannot saturate every core.
    sem: tokio::sync::Semaphore,
    /// Separate fast lane for the viewer's full-size decodes — opening an
    /// image must never queue behind a backlog of thumbnail jobs.
    pri: tokio::sync::Semaphore,
    // A single 8K float image can occupy hundreds of megabytes.
    hdr_grid: tokio::sync::Semaphore,
}

/// Generation counters for cooperative cancellation. `nav` advances when the
/// user changes folders (obsoletes all queued work for the old folder);
/// `view` advances when the viewer opens/navigates/closes (obsoletes stale
/// full-size decodes).
#[derive(Default)]
pub struct CancelState {
    nav: std::sync::Arc<std::sync::atomic::AtomicU64>,
    view: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

impl CancelState {
    fn token(&self, nav: Option<u64>, view: Option<u64>) -> archive::CancelToken {
        let mut flags = Vec::new();
        if let Some(n) = nav {
            flags.push((self.nav.clone(), n));
        }
        if let Some(v) = view {
            flags.push((self.view.clone(), v));
        }
        archive::CancelToken { flags }
    }
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct OpenTarget {
    roots: Vec<String>,
    dir: String,
    select: Option<String>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct OpenResult {
    root: String,
    dir: String,
    select: Option<String>,
    settings: Settings,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InitialState {
    settings: Settings,
    platform: &'static str,
    sep: String,
    version: String,
    initial: Option<OpenTarget>,
    shot_flow: Option<String>,
    viewer_mode: bool,
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().to_string()
}

/// Canonicalize `dir`, allow it for the asset protocol (recursively) and
/// remember it as a granted root for command-level path validation.
fn grant_root(app: &AppHandle, state: &AppState, dir: &Path) -> Result<PathBuf, String> {
    let canonical = dunce::canonicalize(dir).map_err(|e| e.to_string())?;
    app.asset_protocol_scope()
        .allow_directory(&canonical, true)
        .map_err(|e| e.to_string())?;
    let mut roots = state.roots.lock().unwrap();
    if !roots.iter().any(|r| r == &canonical) {
        roots.push(canonical.clone());
    }
    Ok(canonical)
}

pub(crate) fn ensure_within_roots(state: &AppState, path: &Path) -> Result<(), String> {
    let roots = state.roots.lock().unwrap();
    if fsops::path_within(path, &roots) {
        Ok(())
    } else {
        Err("access denied: path is outside of the opened folders".into())
    }
}

/// Recents / last-location bookkeeping shared by the in-memory settings and
/// the read-merge-write disk patch (multi-instance safe).
fn note_recent(s: &mut Settings, recent: Option<&str>, last_root: Option<&str>, last_dir: &str) {
    if let Some(r) = recent {
        let key = if cfg!(windows) { r.to_lowercase() } else { r.to_string() };
        s.recent_folders.retain(|x| {
            let xk = if cfg!(windows) { x.to_lowercase() } else { x.clone() };
            xk != key
        });
        s.recent_folders.insert(0, r.to_string());
        s.recent_folders.truncate(8);
    }
    if let Some(lr) = last_root {
        s.last_root = Some(lr.to_string());
    }
    s.last_dir = Some(last_dir.to_string());
}

fn open_path_inner(app: &AppHandle, state: &AppState, path: &Path) -> Result<OpenResult, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    let canonical = dunce::canonicalize(path).map_err(|e| e.to_string())?;

    // A target that already lives inside an open root navigates to it instead
    // of becoming a second, overlapping root — the tree must never hold the
    // same path under two identities (duplicate rows, collapse leaving the
    // archive subtree behind).
    let containing = {
        let roots = state.roots.lock().unwrap();
        roots
            .iter()
            .find(|r| canonical.as_path() != r.as_path() && canonical.starts_with(r.as_path()))
            .cloned()
    };
    if let Some(root) = containing {
        let is_archive = meta.is_file() && archive::is_archive_path(&canonical);
        let (dir, select) = if meta.is_dir() || is_archive {
            (canonical.clone(), None)
        } else if fsops::media_kind(&canonical).is_some() {
            let parent = canonical
                .parent()
                .ok_or_else(|| "file has no parent directory".to_string())?
                .to_path_buf();
            (parent, Some(path_str(&canonical)))
        } else {
            return Err("not a folder or supported media file".into());
        };
        let dir_str = path_str(&dir);
        let snapshot = {
            let mut s = state.settings.lock().unwrap();
            if !state.is_viewer() {
                note_recent(&mut s, None, None, &dir_str);
            }
            s.clone()
        };
        if !state.is_viewer() {
            settings::persist_patch(app, |d| note_recent(d, None, None, &dir_str));
        }
        return Ok(OpenResult {
            root: path_str(&root),
            dir: dir_str,
            select,
            settings: snapshot,
        });
    }

    // Archives open like folders — the archive itself becomes the root.
    if meta.is_file() && archive::is_archive_path(path) {
        {
            let mut roots = state.roots.lock().unwrap();
            if !roots.iter().any(|r| r == &canonical) {
                roots.push(canonical.clone());
            }
        }
        let root_str = path_str(&canonical);
        let snapshot = {
            let mut s = state.settings.lock().unwrap();
            if !state.is_viewer() {
                note_recent(&mut s, Some(&root_str), None, &root_str);
            }
            s.clone()
        };
        if !state.is_viewer() {
            settings::persist_patch(app, |d| note_recent(d, Some(&root_str), None, &root_str));
        }
        return Ok(OpenResult {
            root: root_str.clone(),
            dir: root_str,
            select: None,
            settings: snapshot,
        });
    }

    let (root_dir, select_file) = if meta.is_dir() {
        (path.to_path_buf(), None)
    } else if fsops::media_kind(path).is_some() {
        let parent = path
            .parent()
            .ok_or_else(|| "file has no parent directory".to_string())?;
        (parent.to_path_buf(), Some(path.to_path_buf()))
    } else {
        return Err("not a folder or supported media file".into());
    };

    let canonical = grant_root(app, state, &root_dir)?;
    let root_str = path_str(&canonical);
    let select = select_file
        .map(|f| dunce::canonicalize(&f).unwrap_or(f))
        .map(|f| path_str(&f));

    let snapshot = {
        let mut s = state.settings.lock().unwrap();
        if !state.is_viewer() {
            note_recent(&mut s, Some(&root_str), Some(&root_str), &root_str);
        }
        s.clone()
    };
    if !state.is_viewer() {
        settings::persist_patch(app, |d| note_recent(d, Some(&root_str), Some(&root_str), &root_str));
    }

    Ok(OpenResult {
        root: root_str.clone(),
        dir: root_str,
        select,
        settings: snapshot,
    })
}

#[tauri::command]
fn get_initial_state(app: AppHandle, state: State<AppState>) -> InitialState {
    let mut initial = None;
    let mut viewer_mode = false;
    let cli = state.cli_open.lock().unwrap().clone();

    if let Some(cli) = cli {
        match cli {
            CliOpen::ViewFile(file) => {
                // Viewer mode: implicitly open the containing folder so
                // prev/next works, select the file, hide the tree panel.
                if let Some(parent) = file.parent().map(|p| p.to_path_buf()) {
                    if let Ok(root) = grant_root(&app, &state, &parent) {
                        state.viewer.store(true, std::sync::atomic::Ordering::Relaxed);
                        viewer_mode = true;
                        let root_s = path_str(&root);
                        let file_s = path_str(&dunce::canonicalize(&file).unwrap_or(file));
                        initial = Some(OpenTarget {
                            roots: vec![root_s.clone()],
                            dir: root_s,
                            select: Some(file_s),
                        });
                    }
                }
            }
            CliOpen::OpenRoot(target) => {
                if let Ok(r) = open_path_inner(&app, &state, &target) {
                    initial = Some(OpenTarget {
                        roots: vec![r.root],
                        dir: r.dir,
                        select: r.select,
                    });
                }
            }
        }
    }

    if initial.is_some() {
        // CLI target wins over env/restore.
    } else if let Ok(open) = std::env::var("VIBESEA_OPEN") {
        let p = PathBuf::from(&open);
        if p.is_dir() {
            if let Ok(canonical) = grant_root(&app, &state, &p) {
                let s = path_str(&canonical);
                initial = Some(OpenTarget { roots: vec![s.clone()], dir: s, select: None });
            }
        }
    } else {
        let (restore, mut wanted_roots, last_dir) = {
            let s = state.settings.lock().unwrap();
            let mut roots = s.last_roots.clone();
            if roots.is_empty() {
                // Migration from the single-root era.
                if let Some(r) = s.last_root.clone() {
                    roots.push(r);
                }
            }
            (s.restore_last_folder, roots, s.last_dir.clone())
        };
        if restore && !wanted_roots.is_empty() {
            wanted_roots.dedup();
            // Resolve every remembered root first (folders and archive files),
            // then drop any root nested inside another — workspaces saved by
            // older builds could hold overlapping roots, which duplicate tree
            // rows.
            let mut resolved: Vec<(PathBuf, bool)> = Vec::new();
            for root in wanted_roots {
                let rp = PathBuf::from(&root);
                if rp.is_dir() {
                    if let Ok(c) = dunce::canonicalize(&rp) {
                        resolved.push((c, true));
                    }
                } else if rp.is_file() && archive::is_archive_path(&rp) {
                    if let Ok(c) = dunce::canonicalize(&rp) {
                        resolved.push((c, false));
                    }
                }
            }
            let mut granted: Vec<String> = Vec::new();
            for (c, is_dir) in resolved.iter() {
                let nested = resolved
                    .iter()
                    .any(|(o, _)| o.as_path() != c.as_path() && c.starts_with(o.as_path()));
                if nested {
                    continue;
                }
                let ok = if *is_dir {
                    grant_root(&app, &state, c).is_ok()
                } else {
                    let mut roots = state.roots.lock().unwrap();
                    if !roots.iter().any(|r| r == c) {
                        roots.push(c.clone());
                    }
                    true
                };
                if ok {
                    let s = path_str(c);
                    if !granted.iter().any(|g| g == &s) {
                        granted.push(s);
                    }
                }
            }
            if !granted.is_empty() {
                let dir = last_dir
                    .filter(|d| {
                        let dp = PathBuf::from(d);
                        dp.is_dir() && fsops::path_within(&dp, &state.roots.lock().unwrap())
                    })
                    .unwrap_or_else(|| granted[0].clone());
                initial = Some(OpenTarget { roots: granted, dir, select: None });
            }
        }
    }

    InitialState {
        settings: state.settings.lock().unwrap().clone(),
        platform: PLATFORM,
        sep: std::path::MAIN_SEPARATOR.to_string(),
        version: app.package_info().version.to_string(),
        initial,
        shot_flow: std::env::var("VIBESEA_SHOT_FLOW").ok(),
        viewer_mode,
    }
}

// ---------- shell integration ----------

#[tauri::command]
fn integration_status() -> integration::IntegrationStatus {
    integration::status()
}

#[tauri::command]
fn set_file_assoc(images: bool, on: bool) -> Result<(), String> {
    integration::set_assoc(images, on)
}

#[tauri::command]
fn set_context_menu(on: bool, label: String) -> Result<(), String> {
    integration::set_context_menu(on, &label)
}

#[tauri::command]
async fn select_folder(app: AppHandle, state: State<'_, AppState>) -> Result<Option<OpenResult>, String> {
    let start_dir = state.settings.lock().unwrap().last_root.clone();

    let (tx, rx) = std::sync::mpsc::channel();
    let mut dialog = app.dialog().file();
    if let Some(d) = start_dir {
        let p = PathBuf::from(d);
        if p.is_dir() {
            dialog = dialog.set_directory(p);
        }
    }
    dialog.pick_folder(move |fp| {
        let _ = tx.send(fp);
    });

    let picked = tauri::async_runtime::spawn_blocking(move || rx.recv().ok().flatten())
        .await
        .map_err(|e| e.to_string())?;

    match picked {
        Some(fp) => {
            let path = match fp {
                tauri_plugin_dialog::FilePath::Path(p) => p,
                _ => return Err("unsupported path type".into()),
            };
            open_path_inner(&app, &state, &path).map(Some)
        }
        None => Ok(None),
    }
}

/// Open a folder (or an image file, in which case its parent folder is opened
/// and the file pre-selected). Used by recent-folder entries and drag & drop.
#[tauri::command]
fn open_path(app: AppHandle, state: State<AppState>, path: String) -> Result<Option<OpenResult>, String> {
    let p = PathBuf::from(&path);
    if !p.exists() {
        return Ok(None);
    }
    match open_path_inner(&app, &state, &p) {
        Ok(r) => Ok(Some(r)),
        Err(_) => Ok(None),
    }
}

/// The real archive file behind a possibly-virtual path, if any.
fn archive_file_of(path: &str) -> Option<PathBuf> {
    if let Some((arc, _)) = archive::split_virtual(path) {
        return Some(arc);
    }
    let p = PathBuf::from(path);
    if p.is_file() && archive::is_archive_path(&p) {
        return Some(p);
    }
    None
}

#[tauri::command]
async fn read_dir(
    state: State<'_, AppState>,
    pw_store: State<'_, passwords::PasswordStore>,
    path: String,
    dirs_only: Option<bool>,
) -> Result<DirListing, String> {
    let show_hidden = state.settings.lock().unwrap().show_hidden_folders;
    let p = PathBuf::from(&path);
    ensure_within_roots(&state, &p)?;
    let dirs_only = dirs_only.unwrap_or(false);
    let pw = archive_file_of(&path).and_then(|a| pw_store.get(&a));
    tauri::async_runtime::spawn_blocking(move || {
        // Inside an archive?
        if let Some((arc, inner)) = archive::split_virtual(&path) {
            let arc_str = arc.to_string_lossy().to_string();
            return archive::list_virtual(&arc, &inner, &arc_str, pw.as_deref());
        }
        // The archive file itself, opened like a folder?
        if p.is_file() && archive::is_archive_path(&p) {
            return archive::list_virtual(&p, "", &path, pw.as_deref());
        }
        fsops::read_directory(&p, show_hidden, dirs_only)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Drag files OUT of the app (OS drag & drop source). Dropping onto
/// Explorer copies (DragMode::Copy is the crate default); third-party apps
/// receive standard CF_HDROP paths. Runs on the main thread — DoDragDrop
/// spins its own modal loop there.
#[tauri::command]
async fn start_file_drag(
    app: AppHandle,
    state: State<'_, AppState>,
    thumb_state: State<'_, ThumbState>,
    paths: Vec<String>,
) -> Result<(), String> {
    let mut files: Vec<PathBuf> = Vec::new();
    for p in &paths {
        if p.contains(archive::VIRTUAL_SEP) {
            return Err("cannot drag entries inside archives".into());
        }
        let pb = PathBuf::from(p);
        ensure_within_roots(&state, &pb)?;
        if !pb.exists() {
            return Err("file not found".into());
        }
        files.push(dunce::canonicalize(&pb).unwrap_or(pb));
    }
    if files.is_empty() {
        return Err("nothing to drag".into());
    }

    // Drag image: the first file's cached thumbnail/poster when available.
    let icon = files.first().and_then(|f| {
        let mtime = std::fs::metadata(f)
            .ok()?
            .modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_millis() as u64;
        let key = thumbs::cache_key(f, mtime);
        thumbs::find_cached(&thumb_state.dir, &key, 256)
            .or_else(|| thumbs::find_cached_video(&thumb_state.dir, &key, 256))
            .map(PathBuf::from)
    });

    let window = app.get_webview_window("main").ok_or("no main window")?;
    let notify = app.clone();
    app.run_on_main_thread(move || {
        let image = match icon {
            Some(p) => drag::Image::File(p),
            None => drag::Image::Raw(include_bytes!("../icons/128x128.png").to_vec()),
        };
        let done = notify.clone();
        let result = drag::start_drag(
            &window,
            drag::DragItem::Files(files),
            image,
            move |_result, _pos| {
                let _ = done.emit("dragout-done", ());
            },
            drag::Options::default(), // mode: Copy
        );
        if result.is_err() {
            let _ = notify.emit("dragout-done", ());
        }
    })
    .map_err(|e| e.to_string())
}

/// Frontend navigation heartbeat: advancing a generation makes every job
/// started under an older generation return `cancelled` instead of finishing.
#[tauri::command]
fn set_gens(cancel: State<CancelState>, nav: u64, view: u64) {
    use std::sync::atomic::Ordering;
    cancel.nav.fetch_max(nav, Ordering::Relaxed);
    cancel.view.fetch_max(view, Ordering::Relaxed);
}

#[tauri::command]
async fn set_archive_password(
    state: State<'_, AppState>,
    pw_store: State<'_, passwords::PasswordStore>,
    path: String,
    password: String,
) -> Result<(), String> {
    let file = archive_file_of(&path).ok_or_else(|| "not an archive path".to_string())?;
    ensure_within_roots(&state, &file)?;
    pw_store.set(&file, &password);
    archive::invalidate(&file);
    Ok(())
}

#[tauri::command]
async fn verify_archive_password(
    state: State<'_, AppState>,
    pw_store: State<'_, passwords::PasswordStore>,
    path: String,
) -> Result<bool, String> {
    let file = archive_file_of(&path).ok_or_else(|| "not an archive path".to_string())?;
    ensure_within_roots(&state, &file)?;
    let pw = pw_store.get(&file);
    tauri::async_runtime::spawn_blocking(move || archive::verify_password(&file, pw.as_deref()))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn update_settings(
    app: AppHandle,
    state: State<AppState>,
    patch: serde_json::Value,
) -> Result<Settings, String> {
    let snapshot = {
        let mut s = state.settings.lock().unwrap();
        let mut v = serde_json::to_value(&*s).map_err(|e| e.to_string())?;
        if let (Some(obj), Some(pobj)) = (v.as_object_mut(), patch.as_object()) {
            for (k, val) in pobj {
                obj.insert(k.clone(), val.clone());
            }
        }
        *s = serde_json::from_value(v).map_err(|e| e.to_string())?;
        s.clone()
    };
    // Persist only the patched keys onto the freshest on-disk settings so
    // concurrent instances don't clobber each other; viewer windows never
    // persist workspace state at all.
    let viewer = state.is_viewer();
    settings::persist_patch(&app, |disk| {
        let Ok(mut dv) = serde_json::to_value(&*disk) else { return };
        if let (Some(obj), Some(pobj)) = (dv.as_object_mut(), patch.as_object()) {
            for (k, val) in pobj {
                if viewer
                    && matches!(k.as_str(), "lastRoots" | "lastDir" | "lastRoot" | "recentFolders")
                {
                    continue;
                }
                obj.insert(k.clone(), val.clone());
            }
        }
        if let Ok(ns) = serde_json::from_value(dv) {
            *disk = ns;
        }
    });
    Ok(snapshot)
}

#[tauri::command]
fn watch_dir(app: AppHandle, state: State<AppState>, path: String) -> Result<(), String> {
    use notify::Watcher;

    let p = PathBuf::from(&path);
    ensure_within_roots(&state, &p)?;
    // Archive contents are immutable from our point of view — nothing to watch.
    if path.contains(archive::VIRTUAL_SEP) || archive::is_archive_path(&p) {
        return Ok(());
    }

    let (tx, rx) = std::sync::mpsc::channel::<notify::Result<notify::Event>>();
    let mut watcher = notify::recommended_watcher(tx).map_err(|e| e.to_string())?;
    watcher
        .watch(&p, notify::RecursiveMode::NonRecursive)
        .map_err(|e| e.to_string())?;

    // Replacing the previous watcher drops it, which closes its channel and
    // ends the forwarding thread spawned for it below.
    *state.watcher.lock().unwrap() = Some(watcher);

    std::thread::spawn(move || loop {
        match rx.recv() {
            Ok(_event) => {
                // Debounce: wait until the event burst settles before notifying.
                loop {
                    match rx.recv_timeout(std::time::Duration::from_millis(400)) {
                        Ok(_) => continue,
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => break,
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                    }
                }
                let _ = app.emit("dir-changed", &path);
            }
            Err(_) => return,
        }
    });

    Ok(())
}

#[tauri::command]
fn reveal_in_folder(app: AppHandle, state: State<AppState>, path: String) -> Result<(), String> {
    // For archive entries, reveal the archive file itself.
    let path = match archive::split_virtual(&path) {
        Some((arc, _)) => arc.to_string_lossy().to_string(),
        None => path,
    };
    let p = PathBuf::from(&path);
    ensure_within_roots(&state, &p)?;
    app.opener()
        .reveal_item_in_dir(&p)
        .map_err(|e| e.to_string())
}

/// Open a directory itself in the system file manager (Explorer/Finder/…).
#[tauri::command]
fn open_in_explorer(app: AppHandle, state: State<AppState>, path: String) -> Result<(), String> {
    let p = PathBuf::from(&path);
    ensure_within_roots(&state, &p)?;
    app.opener()
        .open_path(path, None::<&str>)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn trash_file(state: State<AppState>, path: String) -> Result<(), String> {
    if path.contains(archive::VIRTUAL_SEP) {
        return Err("cannot delete files inside an archive".into());
    }
    let p = PathBuf::from(&path);
    ensure_within_roots(&state, &p)?;
    trash::delete(&p).map_err(|e| e.to_string())
}

/// Raw media file bytes for the webview: clipboard "copy image", blob-URL
/// video poster capture, and displaying images that live inside archives.
#[tauri::command]
async fn read_image_bytes(
    state: State<'_, AppState>,
    pw_store: State<'_, passwords::PasswordStore>,
    cancel: State<'_, CancelState>,
    path: String,
    gen_nav: Option<u64>,
    gen_view: Option<u64>,
) -> Result<tauri::ipc::Response, String> {
    let p = PathBuf::from(&path);
    ensure_within_roots(&state, &p)?;
    if fsops::media_kind(&p).is_none() {
        return Err("not a supported media file".into());
    }
    let pw = archive_file_of(&path).and_then(|a| pw_store.get(&a));
    let token = cancel.token(gen_nav, gen_view);
    if token.hit() {
        return Err(archive::ERR_CANCELLED.into());
    }
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        if let Some((arc, inner)) = archive::split_virtual(&path) {
            archive::read_entry(&arc, &inner, pw.as_deref(), &token)
        } else {
            std::fs::read(&p).map_err(|e| e.to_string())
        }
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
fn copy_text(app: AppHandle, text: String) -> Result<(), String> {
    app.clipboard().write_text(text).map_err(|e| e.to_string())
}

/// Return a grid thumbnail for a media file: cache hit, fresh generation
/// (images, in a worker thread), webview fallback (SVG/AVIF), or a request
/// for the frontend to capture a video poster.
#[tauri::command]
async fn ensure_thumbnail(
    state: State<'_, AppState>,
    thumb_state: State<'_, ThumbState>,
    pw_store: State<'_, passwords::PasswordStore>,
    cancel: State<'_, CancelState>,
    path: String,
    mtime_ms: u64,
    bucket: u32,
    gen: Option<u64>,
) -> Result<ThumbResult, String> {
    let p = PathBuf::from(&path);
    ensure_within_roots(&state, &p)?;
    let Some(kind) = fsops::media_kind(&p) else {
        return Err("not a media file".into());
    };
    let token = cancel.token(gen, None);
    let bucket = if bucket <= 256 { 256 } else { 512 };
    let key = thumbs::cache_key(&p, mtime_ms);

    if hdr::is_hdr(&p) {
        let dir = thumb_state.dir.clone();
        if let Some(thumb) = thumbs::find_cached(&dir, &key, bucket) {
            return Ok(ThumbResult::Ready { thumb, width: None, height: None });
        }
        let _permit = thumb_state.hdr_grid.acquire().await.map_err(|e| e.to_string())?;
        if token.hit() {
            return Err(archive::ERR_CANCELLED.into());
        }
        let pw = archive_file_of(&path).and_then(|a| pw_store.get(&a));
        return tauri::async_runtime::spawn_blocking(move || {
            let img = hdr::load(&p, pw.as_deref(), &token)?;
            let small = hdr::thumbnail(&img, bucket, &token)?;
            let (thumb, _, _) = thumbs::encode_thumb(&dir, &key, bucket, small)
                .ok_or("could not cache HDR thumbnail")?;
            Ok(ThumbResult::Ready { thumb, width: Some(img.width()), height: Some(img.height()) })
        }).await.map_err(|e| e.to_string())?;
    }

    // Archive entries: extract bytes in memory, thumbnail via the image
    // crate, cache the result on disk like any other thumbnail.
    if let Some((arc, inner)) = archive::split_virtual(&path) {
        if matches!(kind, fsops::MediaKind::Video) {
            // In-archive videos are listed but not decoded (no temp files).
            return Ok(ThumbResult::Original);
        }
        if let Some(hit) = thumbs::find_cached(&thumb_state.dir, &key, bucket) {
            return Ok(ThumbResult::Ready { thumb: hit, width: None, height: None });
        }
        let _permit = thumb_state.sem.acquire().await.map_err(|e| e.to_string())?;
        if token.hit() {
            return Err(archive::ERR_CANCELLED.into());
        }
        let dir = thumb_state.dir.clone();
        let pw = pw_store.get(&arc);
        let tok = token.clone();
        let generated = tauri::async_runtime::spawn_blocking(move || {
            let bytes = archive::read_entry(&arc, &inner, pw.as_deref(), &tok).ok()?;
            let ext = Path::new(&inner)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            thumbs::generate_image_thumb_from_bytes(&dir, &key, bucket, &bytes, &ext)
        })
        .await
        .map_err(|e| e.to_string())?;
        return Ok(match generated {
            Some((thumb, w, h)) => ThumbResult::Ready {
                thumb,
                width: if w > 0 { Some(w) } else { None },
                height: if h > 0 { Some(h) } else { None },
            },
            None => ThumbResult::Original,
        });
    }

    match kind {
        fsops::MediaKind::Video => {
            if let Some(hit) = thumbs::find_cached_video(&thumb_state.dir, &key, bucket) {
                return Ok(ThumbResult::Ready { thumb: hit, width: None, height: None });
            }
            let _permit = thumb_state.sem.acquire().await.map_err(|e| e.to_string())?;
            if token.hit() {
                return Err(archive::ERR_CANCELLED.into());
            }
            let dir = thumb_state.dir.clone();
            let k = key.clone();
            let grabbed = tauri::async_runtime::spawn_blocking(move || {
                thumbs::generate_video_thumb_native(&dir, &k, bucket, &p)
            })
            .await
            .map_err(|e| e.to_string())?;
            Ok(match grabbed {
                Some(thumb) => ThumbResult::Ready { thumb, width: None, height: None },
                // libmpv unavailable/failed: the frontend captures a frame
                // with the webview's own decoders instead.
                None => ThumbResult::PosterNeeded,
            })
        }
        fsops::MediaKind::Image => {
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            // Webview-only formats: let <img> load the original directly.
            if matches!(ext.as_str(), "svg" | "avif") {
                return Ok(ThumbResult::Original);
            }
            if let Some(hit) = thumbs::find_cached(&thumb_state.dir, &key, bucket) {
                return Ok(ThumbResult::Ready { thumb: hit, width: None, height: None });
            }
            let _permit = thumb_state.sem.acquire().await.map_err(|e| e.to_string())?;
            if token.hit() {
                return Err(archive::ERR_CANCELLED.into());
            }
            let dir = thumb_state.dir.clone();
            let generated = tauri::async_runtime::spawn_blocking(move || {
                thumbs::generate_image_thumb(&dir, &key, bucket, &p).or_else(|| {
                    // image crate could not decode (HEIC/HEIF, exotic TIFFs…)
                    thumbs::generate_image_thumb_native(&dir, &key, bucket, &p).map(|t| (t, 0, 0))
                })
            })
            .await
            .map_err(|e| e.to_string())?;
            Ok(match generated {
                Some((thumb, w, h)) => ThumbResult::Ready {
                    thumb,
                    width: if w > 0 { Some(w) } else { None },
                    height: if h > 0 { Some(h) } else { None },
                },
                None => ThumbResult::Original,
            })
        }
    }
}

/// Keep the preview in linear light. Exposure changes reuse it in the webview.
#[tauri::command]
async fn decode_hdr(
    state: State<'_, AppState>,
    thumb_state: State<'_, ThumbState>,
    pw_store: State<'_, passwords::PasswordStore>,
    cancel: State<'_, CancelState>,
    path: String,
    gen_nav: Option<u64>,
    gen_view: Option<u64>,
) -> Result<tauri::ipc::Response, String> {
    let p = PathBuf::from(&path);
    ensure_within_roots(&state, &p)?;
    if !hdr::is_hdr(&p) {
        return Err("not an HDR image".into());
    }
    let token = cancel.token(gen_nav, gen_view);
    let pw = archive_file_of(&path).and_then(|a| pw_store.get(&a));
    let _permit = thumb_state.pri.acquire().await.map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        let img = hdr::load(&p, pw.as_deref(), &token)?;
        hdr::preview(&img, &token).map(tauri::ipc::Response::new)
    }).await.map_err(|e| e.to_string())?
}

/// Decode one frame of a TIFF/HEIC/… fully in memory and return JPEG bytes —
/// nothing is persisted to the thumbnail cache (user preference: these
/// formats are decoded live). Original dimensions travel back via the
/// `x-vibesea-*` response... dims are instead re-derived client-side; this
/// returns only the raw JPEG body.
#[tauri::command]
async fn decode_image_frame(
    state: State<'_, AppState>,
    thumb_state: State<'_, ThumbState>,
    pw_store: State<'_, passwords::PasswordStore>,
    cancel: State<'_, CancelState>,
    path: String,
    max_edge: u32,
    gen_nav: Option<u64>,
    gen_view: Option<u64>,
) -> Result<tauri::ipc::Response, String> {
    let p = PathBuf::from(&path);
    ensure_within_roots(&state, &p)?;
    if !matches!(fsops::media_kind(&p), Some(fsops::MediaKind::Image)) {
        return Err("not an image".into());
    }
    let max_edge = max_edge.clamp(64, 4096);
    let pw = archive_file_of(&path).and_then(|a| pw_store.get(&a));
    let token = cancel.token(gen_nav, gen_view);
    if token.hit() {
        return Err(archive::ERR_CANCELLED.into());
    }
    // Viewer decodes (view generation present) take the fast lane; grid
    // decodes share the thumbnail pool.
    let _permit = if gen_view.is_some() {
        thumb_state.pri.acquire().await.map_err(|e| e.to_string())?
    } else {
        thumb_state.sem.acquire().await.map_err(|e| e.to_string())?
    };
    if token.hit() {
        return Err(archive::ERR_CANCELLED.into());
    }
    let tok = token.clone();
    let decoded = tauri::async_runtime::spawn_blocking(move || {
        if let Some((arc, inner)) = archive::split_virtual(&path) {
            let bytes = archive::read_entry(&arc, &inner, pw.as_deref(), &tok).ok()?;
            let ext = Path::new(&inner)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            thumbs::decode_frame_from_bytes(&bytes, max_edge, &ext).map(|b| (b, 0, 0))
        } else {
            thumbs::decode_frame_bytes(&p, max_edge)
        }
    })
    .await
    .map_err(|e| e.to_string())?;
    match decoded {
        Some((bytes, _w, _h)) => Ok(tauri::ipc::Response::new(bytes)),
        None => Err("could not decode this image".into()),
    }
}

/// Saved playback position for a video, keyed by file name (see resume.rs).
#[tauri::command]
fn get_resume(store: State<resume::ResumeStore>, name: String) -> Option<f64> {
    store.get(&name)
}

#[tauri::command]
fn set_resume(store: State<resume::ResumeStore>, name: String, position: f64, duration: f64) {
    store.set(name, position, duration);
}

/// Find + convert an external subtitle (srt/ass/ssa/vtt beside the video)
/// to WebVTT text for the webview's <video> element. Conversion happens in
/// memory; nothing is written anywhere.
#[tauri::command]
fn load_subtitle(state: State<AppState>, path: String) -> Result<Option<String>, String> {
    if path.contains(archive::VIRTUAL_SEP) {
        return Ok(None);
    }
    let p = PathBuf::from(&path);
    ensure_within_roots(&state, &p)?;
    if !matches!(fsops::media_kind(&p), Some(fsops::MediaKind::Video)) {
        return Err("not a video".into());
    }
    Ok(subs::load_vtt_for(&p))
}

/// Open a file with the OS default application (e.g. play MKV/AVI in the
/// system video player when the webview cannot).
#[tauri::command]
fn open_with_system(app: AppHandle, state: State<AppState>, path: String) -> Result<(), String> {
    if path.contains(archive::VIRTUAL_SEP) {
        return Err("cannot open archive entries with external apps".into());
    }
    let p = PathBuf::from(&path);
    ensure_within_roots(&state, &p)?;
    app.opener()
        .open_path(path, None::<&str>)
        .map_err(|e| e.to_string())
}

/// Store a video poster captured by the webview (JPEG bytes as raw body;
/// video identity comes percent-encoded through headers).
#[tauri::command]
fn save_video_poster(
    state: State<AppState>,
    thumb_state: State<ThumbState>,
    request: tauri::ipc::Request<'_>,
) -> Result<String, String> {
    use percent_encoding::percent_decode_str;

    let headers = request.headers();
    let get = |k: &str| -> Result<&str, String> {
        headers
            .get(k)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| format!("missing header {k}"))
    };
    let path_str = percent_decode_str(get("x-vibesea-path")?)
        .decode_utf8()
        .map_err(|e| e.to_string())?
        .to_string();
    let mtime_ms: u64 = get("x-vibesea-mtime")?.parse().map_err(|_| "bad mtime".to_string())?;
    let bucket: u32 = get("x-vibesea-bucket")?.parse().map_err(|_| "bad bucket".to_string())?;
    let bucket = if bucket <= 256 { 256 } else { 512 };

    let p = PathBuf::from(&path_str);
    ensure_within_roots(&state, &p)?;
    if !matches!(fsops::media_kind(&p), Some(fsops::MediaKind::Video)) {
        return Err("not a video".into());
    }
    let bytes: Vec<u8> = match request.body() {
        tauri::ipc::InvokeBody::Raw(b) => b.clone(),
        _ => return Err("expected raw poster bytes".into()),
    };
    if bytes.is_empty() || bytes.len() > 4_000_000 {
        return Err("unreasonable poster size".into());
    }
    let key = thumbs::cache_key(&p, mtime_ms);
    thumbs::save_poster_bytes(&thumb_state.dir, &key, bucket, &bytes)
}

/// Append a diagnostic line from the frontend to `<cache>/debug.log`.
/// Kept lightweight and always available — invaluable for field reports.
#[tauri::command]
fn frontend_log(thumb_state: State<ThumbState>, message: String) {
    use std::io::Write;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let line = format!("[{ts}] {message}\n");
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(thumb_state.dir.join("debug.log"))
        .and_then(|mut f| f.write_all(line.as_bytes()));
}

#[tauri::command]
fn clear_thumbnail_cache(thumb_state: State<ThumbState>) -> Result<(), String> {
    if thumb_state.dir.exists() {
        std::fs::remove_dir_all(&thumb_state.dir).map_err(|e| e.to_string())?;
    }
    std::fs::create_dir_all(&thumb_state.dir).map_err(|e| e.to_string())
}

/// Sync the native window chrome (titlebar on Windows, appearance on macOS)
/// with the in-app theme. `system` clears the override.
#[tauri::command]
fn set_window_theme(window: tauri::WebviewWindow, theme: String) {
    let t = match theme.as_str() {
        "dark" => Some(tauri::Theme::Dark),
        "light" => Some(tauri::Theme::Light),
        _ => None,
    };
    let _ = window.set_theme(t);
}

/// Receives PNG-encoded bytes as a raw IPC body and puts them on the clipboard.
#[tauri::command]
fn copy_image_png(app: AppHandle, request: tauri::ipc::Request<'_>) -> Result<(), String> {
    let bytes: Vec<u8> = match request.body() {
        tauri::ipc::InvokeBody::Raw(b) => b.clone(),
        _ => return Err("expected raw image bytes".into()),
    };
    let img = tauri::image::Image::from_bytes(&bytes).map_err(|e| e.to_string())?;
    app.clipboard().write_image(&img).map_err(|e| e.to_string())
}

/// Interpret the first CLI argument (file association / context menu /
/// "Open with…" launches all pass one path).
/// Launch diagnostics for shell-integration debugging: every start appends
/// argv + cwd to `%LOCALAPPDATA%\com.vibesea.app\launch.log` (tiny, rotated
/// at 256 KB). Lets us see exactly what Explorer / "Open with" handed us.
fn log_launch(args: &[String], parsed: &str) {
    use std::io::Write;
    let Some(base) = std::env::var_os("LOCALAPPDATA") else { return };
    let dir = PathBuf::from(base).join("com.vibesea.app");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("launch.log");
    if std::fs::metadata(&path).map(|m| m.len() > 256 * 1024).unwrap_or(false) {
        let _ = std::fs::remove_file(&path);
    }
    let cwd = std::env::current_dir().map(|p| p.display().to_string()).unwrap_or_default();
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut f| writeln!(f, "[{ts}] argv={args:?} cwd={cwd:?} parsed={parsed}"));
}

/// Normalize a path argument as handed over by the shell. Explorer's verb
/// expansion can produce `C:\dir"` (a trailing backslash swallowed the
/// closing quote → the quote survives as a literal) or `C:\dir\` — both must
/// resolve to the directory.
fn normalize_cli_path(raw: &str) -> PathBuf {
    let mut s = raw.trim().to_string();
    // Strip stray quotes left by `\"` quoting artifacts.
    while s.ends_with('"') {
        s.pop();
    }
    if s.starts_with('"') {
        s.remove(0);
    }
    // Trailing separators are harmless for dirs; keep `C:\` intact.
    while s.len() > 3 && (s.ends_with('\\') || s.ends_with('/')) {
        s.pop();
    }
    PathBuf::from(s)
}

fn parse_cli_open() -> Option<CliOpen> {
    let args: Vec<String> = std::env::args().collect();
    // Explorer may hand us several selected items (or `%V` after `%1`);
    // the first existing non-flag argument wins.
    let mut picked: Option<CliOpen> = None;
    for raw in args.iter().skip(1) {
        if raw.starts_with('-') || raw.is_empty() {
            continue;
        }
        let p = normalize_cli_path(raw);
        let meta = match std::fs::metadata(&p) {
            Ok(m) => m,
            Err(e) => {
                log_launch(&args, &format!("metadata({}) failed: {e}", p.display()));
                continue;
            }
        };
        let c = if meta.is_dir() || (meta.is_file() && archive::is_archive_path(&p)) {
            CliOpen::OpenRoot(p)
        } else if meta.is_file() && fsops::media_kind(&p).is_some() {
            CliOpen::ViewFile(p)
        } else {
            continue;
        };
        picked = Some(c);
        break;
    }
    let desc = match &picked {
        Some(CliOpen::OpenRoot(p)) => format!("OpenRoot({})", p.display()),
        Some(CliOpen::ViewFile(p)) => format!("ViewFile({})", p.display()),
        None => "none".to_string(),
    };
    log_launch(&args, &desc);
    picked
}

fn main() {
    // Headless encrypted-archive test: VIBESEA_PW_TEST=arc;;wrong;;right;;inner
    if let Ok(spec) = std::env::var("VIBESEA_PW_TEST") {
        let parts: Vec<&str> = spec.split(";;").collect();
        let mut out: Vec<String> = Vec::new();
        if parts.len() == 4 {
            let arc = PathBuf::from(parts[0]);
            let (wrong, right, inner) = (parts[1], parts[2], parts[3]);
            let arc_str = arc.to_string_lossy().to_string();
            out.push(format!(
                "list-nopw: {:?}",
                archive::list_virtual(&arc, "", &arc_str, None).map(|l| l.needs_password)
            ));
            out.push(format!(
                "read-nopw: {:?}",
                archive::read_entry(&arc, inner, None, &archive::CancelToken::default()).map(|b| b.len())
            ));
            out.push(format!("verify-wrong: {:?}", archive::verify_password(&arc, Some(wrong))));
            out.push(format!("verify-right: {:?}", archive::verify_password(&arc, Some(right))));
            archive::invalidate(&arc);
            out.push(format!(
                "read-right: {:?}",
                archive::read_entry(&arc, inner, Some(right), &archive::CancelToken::default()).map(|b| b.len())
            ));
            out.push(format!(
                "read-wrong: {:?}",
                archive::read_entry(&arc, inner, Some(wrong), &archive::CancelToken::default()).map(|b| b.len())
            ));
        } else {
            out.push("bad spec".into());
        }
        if let Ok(dir) = std::env::var("VIBESEA_CACHE_DIR") {
            use std::io::Write;
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(Path::new(&dir).join("debug.log"))
                .and_then(|mut f| writeln!(f, "[pw-test]\n{}", out.join("\n")));
        }
        std::process::exit(0);
    }

    // Headless (un)registration hooks for scripted testing — no window.
    if let Ok(label) = std::env::var("VIBESEA_CTX_REGISTER") {
        let ok = integration::set_context_menu(true, &label).is_ok();
        std::process::exit(if ok { 0 } else { 1 });
    }
    if std::env::var("VIBESEA_CTX_UNREGISTER").is_ok() {
        let ok = integration::set_context_menu(false, "").is_ok();
        std::process::exit(if ok { 0 } else { 1 });
    }

    // Multiple instances are allowed and independent: every launch (double-
    // clicked file, context menu, plain start) gets its own window. Shared
    // files (settings/resume/thumbnails) are written via pid-unique staging
    // + atomic rename and read-merge-write patches.
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .manage(AppState {
            settings: Mutex::new(Settings::default()),
            roots: Mutex::new(Vec::new()),
            watcher: Mutex::new(None),
            cli_open: Mutex::new(parse_cli_open()),
            viewer: std::sync::atomic::AtomicBool::new(false),
        })
        .manage(player::PlayerState::default())
        .setup(|app| {
            let loaded = settings::load(app.handle());
            *app.state::<AppState>().settings.lock().unwrap() = loaded;

            // A portable exe may have been moved since it registered shell
            // integration — silently repoint registry commands at ourselves.
            integration::heal_paths();

            // Thumbnail cache: created up front and allowed for the asset
            // protocol so the grid can load generated thumbnails directly.
            //
            // Policy: the OS temp directory is never used — transient data
            // flows through pipes and memory only (libmpv in-memory render, in-memory
            // decode/convert). If no cache location resolves, cache writes
            // simply fail and the app degrades gracefully (originals /
            // webview capture), still without touching %TEMP%.
            let cache_dir = if let Ok(d) = std::env::var("VIBESEA_CACHE_DIR") {
                PathBuf::from(d)
            } else {
                app.path()
                    .app_cache_dir()
                    .or_else(|_| app.path().app_config_dir())
                    .map(|d| d.join("thumbnails"))
                    .unwrap_or_default()
            };
            let _ = std::fs::create_dir_all(&cache_dir);
            let _ = app.asset_protocol_scope().allow_directory(&cache_dir, true);
            let workers = std::thread::available_parallelism()
                .map(|n| n.get().saturating_sub(1).clamp(2, 8))
                .unwrap_or(4);
            // Headless integration self-test for the automated harness:
            // registers throwaway fake extensions, verifies, cleans up.
            if std::env::var("VIBESEA_INTEGRATION_TEST").is_ok() {
                use std::io::Write;
                let report = integration::self_test();
                let _ = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(cache_dir.join("debug.log"))
                    .and_then(|mut f| writeln!(f, "[integration-test]\n{report}"));
                std::process::exit(0);
            }

            app.manage(ThumbState {
                dir: cache_dir,
                sem: tokio::sync::Semaphore::new(workers),
                pri: tokio::sync::Semaphore::new(2),
                hdr_grid: tokio::sync::Semaphore::new(1),
            });
            app.manage(CancelState::default());

            // Playback resume database (playback.json next to settings.json).
            let resume_path = if let Ok(d) = std::env::var("VIBESEA_CONFIG_DIR") {
                PathBuf::from(d).join("playback.json")
            } else {
                app.path()
                    .app_config_dir()
                    .map(|d| d.join("playback.json"))
                    .unwrap_or_default()
            };
            app.manage(resume::ResumeStore::load(resume_path));

            // Remembered archive passwords (passwords.json next to settings).
            let pw_path = if let Ok(d) = std::env::var("VIBESEA_CONFIG_DIR") {
                PathBuf::from(d).join("passwords.json")
            } else {
                app.path()
                    .app_config_dir()
                    .map(|d| d.join("passwords.json"))
                    .unwrap_or_default()
            };
            app.manage(passwords::PasswordStore::load(pw_path));

            #[cfg(target_os = "macos")]
            {
                let m = menu::build(app.handle())?;
                app.set_menu(m)?;
                let handle = app.handle().clone();
                app.on_menu_event(move |_app, event| {
                    let cmd = match event.id().as_ref() {
                        "open-folder" => Some("open-folder"),
                        "settings" => Some("open-settings"),
                        _ => None,
                    };
                    if let Some(c) = cmd {
                        let _ = handle.emit("command", serde_json::json!({ "type": c }));
                    }
                });
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_initial_state,
            select_folder,
            open_path,
            read_dir,
            update_settings,
            watch_dir,
            reveal_in_folder,
            open_in_explorer,
            trash_file,
            read_image_bytes,
            copy_text,
            copy_image_png,
            set_window_theme,
            ensure_thumbnail,
            decode_hdr,
            decode_image_frame,
            save_video_poster,
            clear_thumbnail_cache,
            open_with_system,
            load_subtitle,
            get_resume,
            set_resume,
            player::native_play,
            player::native_stop,
            player::native_set_rect,
            player::native_set_holes,
            player::native_pause,
            player::native_seek,
            player::native_set_volume,
            player::native_status,
            frontend_log,
            integration_status,
            set_file_assoc,
            set_context_menu,
            set_archive_password,
            verify_archive_password,
            set_gens,
            start_file_drag
        ])
        .run(tauri::generate_context!())
        .expect("error while running VibeSEA");
}
