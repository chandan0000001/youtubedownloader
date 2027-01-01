use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use chrono::Utc;
use rusqlite::{params, Connection};

use crate::models::{AppSettings, HistoryEntry};
use crate::paths::{protube_data_dir, protube_temp_dir};

pub fn default_downloads_dir() -> PathBuf {
    dirs::download_dir()
        .unwrap_or_else(|| {
            dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("Downloads")
        })
        .join("ProDownloader")
}

pub fn default_data_dir() -> PathBuf {
    protube_data_dir()
}

pub fn default_temp_dir() -> PathBuf {
    protube_temp_dir()
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            output_dir: default_downloads_dir().to_string_lossy().to_string(),
            organize_by_platform: true,
            cookie_source: "none".to_string(),
            cookie_file_path: String::new(),
            instagram_cookie_source: "none".to_string(),
            instagram_cookie_file_path: String::new(),
            max_concurrent_jobs: 3,
            default_video_quality: "1080p".to_string(),
            default_audio_format: "mp3".to_string(),
            default_audio_bitrate: "320".to_string(),
            embed_thumbnail: true,
            banner_theme: "winter_snow".to_string(),
            temp_max_gb: 4,
            min_free_reserve_mb: 256,
            unknown_size_default_mb: 256,
            isolation_mode: crate::models::IsolationMode::Auto,
            staging_on_dest_volume: true,
        }
    }
}

pub fn normalize_cookie_source(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "file" | "chrome" | "brave" | "firefox" | "chromium" => raw.trim().to_ascii_lowercase(),
        _ => "none".to_string(),
    }
}

pub fn normalize_banner_theme(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "winter_snow" | "winter" | "snow" => "winter_snow".to_string(),
        "rgb_fade" | "rgb" | "fade" => "rgb_fade".to_string(),
        "aurora" => "aurora".to_string(),
        "classic_purple" | "classic" | "purple" => "classic_purple".to_string(),
        "monochrome" | "mono" | "plain" => "monochrome".to_string(),
        _ => "winter_snow".to_string(),
    }
}

#[derive(Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
    db_path: PathBuf,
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
        conn.busy_timeout(std::time::Duration::from_millis(5000))?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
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
            CREATE TABLE IF NOT EXISTS storage_instances (
                instance_id TEXT PRIMARY KEY,
                pid INTEGER NOT NULL,
                process_start_ticks INTEGER NOT NULL,
                boot_id TEXT NOT NULL,
                lock_path TEXT NOT NULL,
                instance_dir TEXT NOT NULL,
                started_at INTEGER NOT NULL,
                last_heartbeat INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS storage_reservations (
                job_id TEXT PRIMARY KEY,
                instance_id TEXT NOT NULL,
                pid INTEGER NOT NULL,
                process_start_ticks INTEGER NOT NULL,
                boot_id TEXT NOT NULL,
                volume_id TEXT NOT NULL,
                staging_volume_id TEXT NOT NULL,
                dest_volume_id TEXT NOT NULL,
                delivery_mode TEXT NOT NULL,
                state TEXT NOT NULL,
                size_confidence TEXT NOT NULL,
                reserved_peak_bytes INTEGER NOT NULL,
                materialized_bytes INTEGER NOT NULL,
                final_dest_bytes INTEGER NOT NULL,
                staging_dir TEXT NOT NULL,
                cleanup_pending INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                expires_at INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_storage_res_instance ON storage_reservations(instance_id);
            CREATE INDEX IF NOT EXISTS idx_storage_res_volume ON storage_reservations(volume_id);
            ",
        )?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            db_path: path.to_path_buf(),
        })
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    pub fn with_connection<T>(&self, f: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        let mut guard = self.conn.lock().map_err(|e| anyhow::anyhow!("{e}"))?;
        f(&mut guard)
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
            parsed.max_concurrent_jobs = parsed.max_concurrent_jobs.clamp(1, 6);
            parsed.cookie_source = normalize_cookie_source(&parsed.cookie_source);
            parsed.instagram_cookie_source =
                normalize_cookie_source(&parsed.instagram_cookie_source);
            parsed.banner_theme = normalize_banner_theme(&parsed.banner_theme);
            parsed.temp_max_gb = parsed.temp_max_gb.clamp(1, 512);
            parsed.min_free_reserve_mb = parsed.min_free_reserve_mb.clamp(64, 102_400);
            parsed.unknown_size_default_mb = parsed.unknown_size_default_mb.clamp(32, 16_384);
            return Ok(parsed);
        }
        Ok(AppSettings::default())
    }

    pub fn save_settings(&self, mut settings: AppSettings) -> Result<AppSettings> {
        if settings.output_dir.trim().is_empty() {
            settings.output_dir = default_downloads_dir().to_string_lossy().to_string();
        }
        settings.max_concurrent_jobs = settings.max_concurrent_jobs.clamp(1, 6);
        settings.cookie_source = normalize_cookie_source(&settings.cookie_source);
        settings.instagram_cookie_source =
            normalize_cookie_source(&settings.instagram_cookie_source);
        settings.banner_theme = normalize_banner_theme(&settings.banner_theme);
        settings.temp_max_gb = settings.temp_max_gb.clamp(1, 512);
        settings.min_free_reserve_mb = settings.min_free_reserve_mb.clamp(64, 102_400);
        settings.unknown_size_default_mb = settings.unknown_size_default_mb.clamp(32, 16_384);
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

    pub fn get_setting_value(&self, key: &str) -> Result<Option<String>> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("{e}"))?;
        let mut stmt = conn.prepare("SELECT value FROM settings WHERE key = ?1")?;
        let mut rows = stmt.query(params![key])?;
        if let Some(row) = rows.next()? {
            let val: String = row.get(0)?;
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Ok(Some(trimmed.to_string()));
            }
        }
        Ok(None)
    }

    pub fn set_setting_value(&self, key: &str, value: Option<&str>) -> Result<()> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("{e}"))?;
        match value.map(str::trim).filter(|s| !s.is_empty()) {
            Some(val) => {
                conn.execute(
                    "INSERT INTO settings (key, value) VALUES (?1, ?2)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params![key, val],
                )?;
            }
            None => {
                conn.execute("DELETE FROM settings WHERE key = ?1", params![key])?;
            }
        }
        Ok(())
    }

    pub fn get_skipped_update_id(&self) -> Result<Option<String>> {
        self.get_setting_value("skipped_update_id")
    }

    pub fn set_skipped_update_id(&self, id: Option<&str>) -> Result<()> {
        self.set_setting_value("skipped_update_id", id)
    }

    pub fn get_skipped_setup_fingerprint(&self) -> Result<Option<String>> {
        self.get_setting_value("skipped_setup_fingerprint")
    }

    pub fn set_skipped_setup_fingerprint(&self, fp: Option<&str>) -> Result<()> {
        self.set_setting_value("skipped_setup_fingerprint", fp)
    }

    pub fn get_last_seen_version(&self) -> Result<Option<String>> {
        self.get_setting_value("last_seen_version")
    }

    pub fn set_last_seen_version(&self, ver: Option<&str>) -> Result<()> {
        self.set_setting_value("last_seen_version", ver)
    }
}
