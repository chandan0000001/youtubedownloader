use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use crate::store::default_temp_dir;

#[derive(Clone)]
pub struct CleanupManager {
    temp_root: PathBuf,
    active_dirs: Arc<Mutex<HashSet<PathBuf>>>,
}

impl CleanupManager {
    pub fn new(temp_root: Option<PathBuf>) -> Self {
        let root = temp_root.unwrap_or_else(default_temp_dir);
        std::fs::create_dir_all(&root).ok();
        Self {
            temp_root: root,
            active_dirs: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    pub fn create_job_dir(&self, job_id: &str) -> anyhow::Result<PathBuf> {
        let dir = self.temp_root.join(format!("job_{job_id}"));
        std::fs::create_dir_all(&dir)?;
        if let Ok(mut guard) = self.active_dirs.lock() {
            guard.insert(dir.clone());
        }
        Ok(dir)
    }

    pub fn release_active(&self, dir: &Path) {
        if let Ok(mut guard) = self.active_dirs.lock() {
            guard.remove(dir);
        }
    }

    pub fn remove_dir_now(&self, dir: &Path) {
        self.release_active(dir);
        if dir.exists() {
            if let Err(err) = std::fs::remove_dir_all(dir) {
                tracing::warn!("Failed to clean temp dir {:?}: {}", dir, err);
            }
        }
    }

    /// Purge temp folders older than `max_age` that are not currently active.
    pub fn sweep_stale(&self, max_age: Duration) {
        let Ok(entries) = std::fs::read_dir(&self.temp_root) else {
            return;
        };
        let now = SystemTime::now();
        let active_snapshot: HashSet<PathBuf> = self
            .active_dirs
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();

        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() || active_snapshot.contains(&path) {
                continue;
            }
            if let Ok(meta) = entry.metadata() {
                if let Ok(modified) = meta.modified() {
                    if let Ok(age) = now.duration_since(modified) {
                        if age > max_age {
                            std::fs::remove_dir_all(&path).ok();
                        }
                    }
                }
            }
        }
    }
}
