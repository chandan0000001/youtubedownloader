use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use chrono::Utc;
use rusqlite::{params, Connection};

use crate::models::{AppSettings, HistoryEntry};

pub fn default_downloads_dir() -> PathBuf {
    dirs::download_dir().unwrap_or_else(|| {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Downloads")
    })
}

pub fn default_data_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| {
            dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".local/share")
        })
        .join("ytDownloader")
}

pub fn default_temp_dir() -> PathBuf {
    dirs::cache_dir()
        .unwrap_or_else(|| {
            dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".cache")
        })
        .join("ytDownloader")
        .join("tmp")
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            output_dir: default_downloads_dir().to_string_lossy().to_string(),
            cookie_source: "none".to_string(),
            cookie_file_path: String::new(),
            max_concurrent_jobs: 3,
            default_video_quality: "1080p".to_string(),
            default_audio_format: "mp3".to_string(),
            default_audio_bitrate: "320".to_string(),
            embed_thumbnail: true,
        }
    }
}

#[derive(Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
}

impl Store {
    pub fn open_default() -> Result<Self> {
        let data_dir = default_data_dir();
        std::fs::create_dir_all(&data_dir)?;
        Self::open(&data_dir.join("db.sqlite"))
    }

    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path).context("open sqlite database")?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS history (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                url TEXT NOT NULL,
                source TEXT NOT NULL,
                format TEXT NOT NULL,
                delivery TEXT NOT NULL,
                file_paths TEXT NOT NULL,
                total_size_bytes INTEGER NOT NULL,
                created_at TEXT NOT NULL
            );
            ",
        )?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn get_settings(&self) -> Result<AppSettings> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("{e}"))?;
        let mut stmt = conn.prepare("SELECT value FROM settings WHERE key = 'app_settings'")?;
        let mut rows = stmt.query([])?;
        if let Some(row) = rows.next()? {
            let json_str: String = row.get(0)?;
            let mut parsed: AppSettings = serde_json::from_str(&json_str).unwrap_or_default();
            if parsed.output_dir.trim().is_empty() {
                parsed.output_dir = default_downloads_dir().to_string_lossy().to_string();
            }
            if parsed.max_concurrent_jobs == 0 {
                parsed.max_concurrent_jobs = 1;
            }
            return Ok(parsed);
        }
        Ok(AppSettings::default())
    }

    pub fn save_settings(&self, mut settings: AppSettings) -> Result<AppSettings> {
        if settings.output_dir.trim().is_empty() {
            settings.output_dir = default_downloads_dir().to_string_lossy().to_string();
        }
        settings.max_concurrent_jobs = settings.max_concurrent_jobs.clamp(1, 6);
        let out_path = PathBuf::from(&settings.output_dir);
        std::fs::create_dir_all(&out_path).ok();

        let json_str = serde_json::to_string(&settings)?;
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("{e}"))?;
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('app_settings', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![json_str],
        )?;
        Ok(settings)
    }

    pub fn add_history(&self, entry: &HistoryEntry) -> Result<()> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("{e}"))?;
        let paths_json = serde_json::to_string(&entry.file_paths)?;
        conn.execute(
            "INSERT OR REPLACE INTO history
             (id, title, url, source, format, delivery, file_paths, total_size_bytes, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                entry.id,
                entry.title,
                entry.url,
                entry.source,
                entry.format,
                entry.delivery,
                paths_json,
                entry.total_size_bytes as i64,
                if entry.created_at.is_empty() {
                    Utc::now().to_rfc3339()
                } else {
                    entry.created_at.clone()
                },
            ],
        )?;
        Ok(())
    }

    pub fn list_history(&self, limit: usize) -> Result<Vec<HistoryEntry>> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("{e}"))?;
        let mut stmt = conn.prepare(
            "SELECT id, title, url, source, format, delivery, file_paths, total_size_bytes, created_at
             FROM history ORDER BY created_at DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |row| {
            let paths_str: String = row.get(6)?;
            let file_paths: Vec<String> = serde_json::from_str(&paths_str).unwrap_or_default();
            let size_i64: i64 = row.get(7)?;
            Ok(HistoryEntry {
                id: row.get(0)?,
                title: row.get(1)?,
                url: row.get(2)?,
                source: row.get(3)?,
                format: row.get(4)?,
                delivery: row.get(5)?,
                file_paths,
                total_size_bytes: size_i64.max(0) as u64,
                created_at: row.get(8)?,
            })
        })?;

        let mut list = Vec::new();
        for item in rows {
            list.push(item?);
        }
        Ok(list)
    }

    pub fn clear_history(&self) -> Result<()> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("{e}"))?;
        conn.execute("DELETE FROM history", [])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_settings_and_history_roundtrip() {
        let dir = std::env::temp_dir().join(format!("ytdl_test_{}", uuid::Uuid::new_v4()));
        let store = Store::open(&dir.join("db.sqlite")).unwrap();

        let mut settings = store.get_settings().unwrap();
        settings.default_video_quality = "2160p".to_string();
        settings.max_concurrent_jobs = 4;
        store.save_settings(settings).unwrap();

        let loaded = store.get_settings().unwrap();
        assert_eq!(loaded.default_video_quality, "2160p");
        assert_eq!(loaded.max_concurrent_jobs, 4);

        store
            .add_history(&HistoryEntry {
                id: "job1".into(),
                title: "Test Video".into(),
                url: "https://youtu.be/abc".into(),
                source: "youtube_video".into(),
                format: "1080p".into(),
                delivery: "save_to_pc".into(),
                file_paths: vec!["/tmp/a.mp4".into()],
                total_size_bytes: 1024,
                created_at: Utc::now().to_rfc3339(),
            })
            .unwrap();

        let history = store.list_history(10).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].title, "Test Video");

        std::fs::remove_dir_all(&dir).ok();
    }
}
