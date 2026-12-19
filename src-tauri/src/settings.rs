use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tauri::Manager;

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub thumbnail_size: u32,
    /// "contain" | "cover"
    pub thumb_fit: String,
    /// "name" | "mtime" | "size" | "ext"
    pub sort_by: String,
    pub sort_asc: bool,
    /// "dark" | "light" | "system"
    pub theme: String,
    /// "system" | "en" | "zh-CN"
    pub language: String,
    pub show_hidden_folders: bool,
    /// List non-media files (documents, archives-in-archives, …) in the grid.
    pub show_all_files: bool,
    pub restore_last_folder: bool,
    /// "single" | "double" — how grid items open.
    pub open_on: String,
    pub last_root: Option<String>,
    pub last_dir: Option<String>,
    /// All folders open in the workspace (multi-root sidebar).
    pub last_roots: Vec<String>,
    pub recent_folders: Vec<String>,
    pub sidebar_width: u32,
    pub checkerboard: bool,
    /// Whether the first-run "set as default app?" prompt was answered.
    pub assoc_prompted: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            thumbnail_size: 168,
            thumb_fit: "contain".into(),
            sort_by: "name".into(),
            sort_asc: true,
            theme: "dark".into(),
            language: "system".into(),
            show_hidden_folders: false,
            show_all_files: true,
            restore_last_folder: true,
            open_on: "single".into(),
            last_root: None,
            last_dir: None,
            last_roots: Vec::new(),
            recent_folders: Vec::new(),
            sidebar_width: 248,
            checkerboard: false,
            assoc_prompted: false,
        }
    }
}

fn file_path<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Option<PathBuf> {
    // Test/dev override so isolated profiles can be used.
    if let Ok(dir) = std::env::var("VIBESEA_CONFIG_DIR") {
        return Some(PathBuf::from(dir).join("settings.json"));
    }
    app.path().app_config_dir().ok().map(|d| d.join("settings.json"))
}

pub fn load<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Settings {
    let mut s: Settings = file_path(app)
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|txt| serde_json::from_str(&txt).ok())
        .unwrap_or_default();

    // Test/dev override: merge a JSON object from the environment.
    if let Ok(over) = std::env::var("VIBESEA_SETTINGS") {
        if let (Ok(mut v), Ok(o)) = (
            serde_json::to_value(&s),
            serde_json::from_str::<serde_json::Value>(&over),
        ) {
            if let (Some(obj), Some(oo)) = (v.as_object_mut(), o.as_object()) {
                for (k, val) in oo {
                    obj.insert(k.clone(), val.clone());
                }
                if let Ok(ns) = serde_json::from_value(v) {
                    s = ns;
                }
            }
        }
    }
    s
}

pub fn save<R: tauri::Runtime>(app: &tauri::AppHandle<R>, s: &Settings) {
    let Some(p) = file_path(app) else { return };
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(json) = serde_json::to_string_pretty(s) {
        // Pid-unique staging name: several instances may save concurrently.
        let tmp = p.with_extension(format!("json.{}.tmp", std::process::id()));
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &p);
        }
    }
}

/// Read-merge-write: load the freshest on-disk settings, apply `patch` to
/// them and save. Instances only overwrite the fields they actually touch,
/// so concurrent windows don't clobber each other's workspace state.
pub fn persist_patch<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    patch: impl FnOnce(&mut Settings),
) {
    let mut disk: Settings = file_path(app)
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|txt| serde_json::from_str(&txt).ok())
        .unwrap_or_default();
    patch(&mut disk);
    save(app, &disk);
}
