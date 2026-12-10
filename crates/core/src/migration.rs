use std::path::{Path, PathBuf};

use anyhow::Result;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MigrationOutcome {
    NoneNeeded,
    Migrated {
        from: PathBuf,
        to: PathBuf,
    },
    Conflict {
        protube_db: PathBuf,
        legacy_db: PathBuf,
    },
}

pub fn protube_data_dir() -> PathBuf {
    if let Ok(v) = std::env::var("PROTUBE_DATA_DIR") {
        if !v.trim().is_empty() {
            return PathBuf::from(v.trim());
        }
    }
    if let Ok(v) = std::env::var("YTDL_DATA_DIR") {
        if !v.trim().is_empty() {
            return PathBuf::from(v.trim());
        }
    }
    dirs::data_local_dir()
        .unwrap_or_else(|| {
            dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".local/share")
        })
        .join("protube")
}

pub fn protube_config_dir() -> PathBuf {
    if let Ok(v) = std::env::var("PROTUBE_CONFIG_DIR") {
        if !v.trim().is_empty() {
            return PathBuf::from(v.trim());
        }
    }
    dirs::config_dir()
        .unwrap_or_else(|| {
            dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".config")
        })
        .join("protube")
}

pub fn protube_cache_dir() -> PathBuf {
    if let Ok(v) = std::env::var("PROTUBE_CACHE_DIR") {
        if !v.trim().is_empty() {
            return PathBuf::from(v.trim());
        }
    }
    dirs::cache_dir()
        .unwrap_or_else(|| {
            dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".cache")
        })
        .join("protube")
}

pub fn protube_temp_dir() -> PathBuf {
    protube_cache_dir().join("tmp")
}

pub fn legacy_data_dirs() -> Vec<PathBuf> {
    let base = dirs::data_local_dir().unwrap_or_else(|| {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".local/share")
    });
    vec![base.join("hermes"), base.join("ytDownloader")]
}

/// Safely and idempotently migrate a legacy Hermes / ytDownloader SQLite database
/// into the ProTube data directory without ever overwriting existing ProTube data.
pub fn migrate_legacy_db_in_dirs(
    protube_dir: &Path,
    legacy_dirs: &[PathBuf],
) -> Result<MigrationOutcome> {
    let target_db = protube_dir.join("db.sqlite");
    let found_legacy = legacy_dirs
        .iter()
        .map(|d| d.join("db.sqlite"))
        .find(|p| p.exists() && p.is_file());

    let Some(legacy_db) = found_legacy else {
        return Ok(MigrationOutcome::NoneNeeded);
    };

    if target_db.exists() {
        return Ok(MigrationOutcome::Conflict {
            protube_db: target_db,
            legacy_db,
        });
    }

    std::fs::create_dir_all(protube_dir)?;
    let tmp_copy = protube_dir.join("db.sqlite.migrating");
    std::fs::copy(&legacy_db, &tmp_copy)?;
    std::fs::rename(&tmp_copy, &target_db)?;

    // Also copy WAL/SHM sidecars if present so uncommitted legacy WAL state is preserved
    for ext in ["db.sqlite-wal", "db.sqlite-shm"] {
        if let Some(parent) = legacy_db.parent() {
            let sidecar = parent.join(ext);
            if sidecar.exists() && sidecar.is_file() {
                let target_sidecar = protube_dir.join(ext);
                if !target_sidecar.exists() {
                    std::fs::copy(&sidecar, &target_sidecar).ok();
                }
            }
        }
    }

    Ok(MigrationOutcome::Migrated {
        from: legacy_db,
        to: target_db,
    })
}

pub fn migrate_default_if_needed() -> MigrationOutcome {
    let data_dir = protube_data_dir();
    let legacy = legacy_data_dirs();
    match migrate_legacy_db_in_dirs(&data_dir, &legacy) {
        Ok(outcome) => {
            match &outcome {
                MigrationOutcome::Migrated { from, to } => {
                    tracing::info!("Migrated legacy database from {:?} to {:?}", from, to);
                }
                MigrationOutcome::Conflict {
                    protube_db,
                    legacy_db,
                } => {
                    tracing::warn!(
                        "Legacy database {:?} detected alongside existing ProTube database {:?}; keeping ProTube database intact.",
                        legacy_db,
                        protube_db
                    );
                }
                MigrationOutcome::NoneNeeded => {}
            }
            outcome
        }
        Err(e) => {
            tracing::warn!("Legacy database migration skipped due to error: {e}");
            MigrationOutcome::NoneNeeded
        }
    }
}
