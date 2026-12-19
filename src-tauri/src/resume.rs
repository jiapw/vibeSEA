//! Playback-position store ("continue watching").
//!
//! One flat JSON database (`playback.json` in the app config dir) shared by
//! every video. Entries are keyed by FILE NAME only — deliberately
//! independent of the file's location, so moving/renaming folders keeps the
//! resume point.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Serialize, Deserialize, Clone, Copy)]
pub struct ResumeEntry {
    pub pos: f64,
    pub dur: f64,
    pub updated: u64,
}

pub struct ResumeStore {
    path: PathBuf,
    map: Mutex<HashMap<String, ResumeEntry>>,
}

const MIN_SAVE_POS: f64 = 10.0;
/// Watched ≥ this fraction → treat as finished and forget the position.
const FINISHED_FRACTION: f64 = 0.95;
const MAX_ENTRIES: usize = 2000;

impl ResumeStore {
    pub fn load(path: PathBuf) -> Self {
        let map = std::fs::read_to_string(&path)
            .ok()
            .and_then(|txt| serde_json::from_str(&txt).ok())
            .unwrap_or_default();
        Self {
            path,
            map: Mutex::new(map),
        }
    }

    fn persist(&self, map: &HashMap<String, ResumeEntry>) {
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_string(map) {
            let tmp = self.path.with_extension(format!("json.{}.tmp", std::process::id()));
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(&tmp, &self.path);
            }
        }
    }

    pub fn get(&self, name: &str) -> Option<f64> {
        let map = self.map.lock().unwrap();
        map.get(name).map(|e| e.pos)
    }

    pub fn set(&self, name: String, pos: f64, dur: f64) {
        let mut map = self.map.lock().unwrap();
        let finished = dur > 0.0 && pos >= dur * FINISHED_FRACTION;
        if pos < MIN_SAVE_POS || finished {
            if map.remove(&name).is_none() {
                return; // nothing changed — skip the disk write
            }
        } else {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            map.insert(name, ResumeEntry { pos, dur, updated: now });
            // Bound the database: drop the oldest entries beyond the cap.
            if map.len() > MAX_ENTRIES {
                let mut items: Vec<(String, u64)> =
                    map.iter().map(|(k, e)| (k.clone(), e.updated)).collect();
                items.sort_by_key(|(_, u)| *u);
                for (k, _) in items.into_iter().take(map.len() - MAX_ENTRIES) {
                    map.remove(&k);
                }
            }
        }
        self.persist(&map);
    }
}
