//! Remembered archive passwords.
//!
//! Keyed by `lowercase(file name)|file size` — independent of where the
//! archive lives, mirroring the resume database's file-name keying. Stored
//! as plain JSON next to settings.json (documented in the release notes).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const MAX_ENTRIES: usize = 500;

pub struct PasswordStore {
    path: PathBuf,
    map: Mutex<HashMap<String, String>>,
}

fn key_for(file: &Path) -> Option<String> {
    let meta = std::fs::metadata(file).ok()?;
    if !meta.is_file() {
        return None;
    }
    let name = file.file_name()?.to_string_lossy().to_lowercase();
    Some(format!("{name}|{}", meta.len()))
}

impl PasswordStore {
    pub fn load(path: PathBuf) -> Self {
        let map = std::fs::read_to_string(&path)
            .ok()
            .and_then(|txt| serde_json::from_str::<HashMap<String, String>>(&txt).ok())
            .unwrap_or_default();
        Self { path, map: Mutex::new(map) }
    }

    pub fn get(&self, archive: &Path) -> Option<String> {
        let key = key_for(archive)?;
        self.map.lock().unwrap().get(&key).cloned()
    }

    pub fn set(&self, archive: &Path, password: &str) {
        let Some(key) = key_for(archive) else { return };
        {
            let mut m = self.map.lock().unwrap();
            if password.is_empty() {
                m.remove(&key);
            } else {
                if m.len() >= MAX_ENTRIES && !m.contains_key(&key) {
                    if let Some(k) = m.keys().next().cloned() {
                        m.remove(&k);
                    }
                }
                m.insert(key, password.to_string());
            }
        }
        self.persist();
    }

    fn persist(&self) {
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let json = {
            let m = self.map.lock().unwrap();
            serde_json::to_string_pretty(&*m).unwrap_or_default()
        };
        let tmp = self.path.with_extension(format!("json.{}.tmp", std::process::id()));
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &self.path);
        }
    }
}
