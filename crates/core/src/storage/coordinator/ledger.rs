use std::path::{Path, PathBuf};

use anyhow::{bail, Result};
use rusqlite::{params, TransactionBehavior};

use crate::estimator::{inspect_volume, VolumeInfo};
use crate::models::{
    AppSettings, DeliveryMode, SizeConfidence, StorageEstimate, StoragePreflight, VolumeSnapshot,
};
use crate::path_guard::{canonicalize_with_ancestors, is_symlink_or_reparse};
use crate::store::Store;

use super::process_identity::{
    current_process_identity, epoch_secs_now, is_process_instance_alive, AdmitJobParams,
    LedgerReservationSummary, ProcessIdentity, ReconcileReport,
};

#[derive(Clone)]
pub struct StorageCoordinator {
    store: Store,
    instance_id: String,
    identity: ProcessIdentity,
    lock_path: PathBuf,
    instance_dir: PathBuf,
}

impl StorageCoordinator {
    pub fn new(
        store: Store,
        instance_id: String,
        instance_dir: PathBuf,
        lock_path: PathBuf,
    ) -> Self {
        let coord = Self {
            store,
            instance_id,
            identity: current_process_identity(),
            lock_path,
            instance_dir,
        };
        let _ = coord.register_instance();
        coord
    }

    pub fn instance_id(&self) -> &str {
        &self.instance_id
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn register_instance(&self) -> Result<()> {
        let now = epoch_secs_now();
        self.store.with_connection(|conn| {
            conn.execute(
                "INSERT INTO storage_instances
                 (instance_id, pid, process_start_ticks, boot_id, lock_path, instance_dir, started_at, last_heartbeat)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(instance_id) DO UPDATE SET
                   pid = excluded.pid,
                   process_start_ticks = excluded.process_start_ticks,
                   boot_id = excluded.boot_id,
                   lock_path = excluded.lock_path,
                   instance_dir = excluded.instance_dir,
                   last_heartbeat = excluded.last_heartbeat",
                params![
                    self.instance_id,
                    self.identity.pid as i64,
                    self.identity.start_ticks as i64,
                    self.identity.boot_id,
                    self.lock_path.to_string_lossy().to_string(),
                    self.instance_dir.to_string_lossy().to_string(),
                    now,
                    now,
                ],
            )?;
            Ok(())
        })
    }

    pub fn touch_heartbeat(&self) {
        let now = epoch_secs_now();
        let _ = self.store.with_connection(|conn| {
            conn.execute(
                "UPDATE storage_instances SET last_heartbeat = ?2 WHERE instance_id = ?1",
                params![self.instance_id, now],
            )?;
            Ok(())
        });
    }

    pub fn unregister_instance(&self) {
        let _ = self.store.with_connection(|conn| {
            conn.execute(
                "DELETE FROM storage_instances WHERE instance_id = ?1",
                params![self.instance_id],
            )?;
            Ok(())
        });
    }

    /// Reconcile crashed/rebooted sibling ProTube instances safely without deleting live or
    /// paused siblings or unrelated user directories. Idempotent across multiple launches.
    pub fn reconcile_stale_instances(&self, managed_roots: &[PathBuf]) -> ReconcileReport {
        let mut report = ReconcileReport::default();
        let current_boot = self.identity.boot_id.clone();

        #[derive(Clone)]
        struct InstRow {
            instance_id: String,
            pid: u32,
            start_ticks: u64,
            boot_id: String,
            lock_path: PathBuf,
            instance_dir: PathBuf,
        }

        let instances: Vec<InstRow> = self
            .store
            .with_connection(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT instance_id, pid, process_start_ticks, boot_id, lock_path, instance_dir
                     FROM storage_instances WHERE instance_id != ?1",
                )?;
                let rows = stmt.query_map(params![self.instance_id], |r| {
                    let pid_i64: i64 = r.get(1)?;
                    let ticks_i64: i64 = r.get(2)?;
                    Ok(InstRow {
                        instance_id: r.get(0)?,
                        pid: pid_i64.max(0) as u32,
                        start_ticks: ticks_i64.max(0) as u64,
                        boot_id: r.get(3)?,
                        lock_path: PathBuf::from(r.get::<_, String>(4)?),
                        instance_dir: PathBuf::from(r.get::<_, String>(5)?),
                    })
                })?;
                Ok(rows.flatten().collect())
            })
            .unwrap_or_default();

        for inst in instances {
            if is_process_instance_alive(
                inst.pid,
                inst.start_ticks,
                &inst.boot_id,
                Some(&inst.lock_path),
                &current_boot,
            ) {
                report.preserved_active_siblings += 1;
                continue;
            }

            // Confirmed dead: clean up orphaned incomplete staging directories that belong to this instance
            let res_rows: Vec<(String, String, String)> = self
                .store
                .with_connection(|conn| {
                    let mut stmt = conn.prepare(
                        "SELECT job_id, state, staging_dir FROM storage_reservations WHERE instance_id = ?1",
                    )?;
                    let rows = stmt.query_map(params![inst.instance_id], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                    })?;
                    Ok(rows.flatten().collect())
                })
                .unwrap_or_default();

            let mut any_locked_or_retained = false;
            for (job_id, state, staging_str) in res_rows {
                let p = PathBuf::from(&staging_str);
                let safe_managed = is_safe_managed_staging_dir(&p, managed_roots);
                let mut freed_job = false;
                if matches!(state.as_str(), "ready" | "successfully_served") && p.exists() {
                    // Retained finished deliverable for device pickup until expiry
                    any_locked_or_retained = true;
                    continue;
                }

                if safe_managed && p.exists() {
                    let bytes = dir_bytes(&p);
                    if std::fs::remove_dir_all(&p).is_ok() {
                        report.removed_staging_bytes =
                            report.removed_staging_bytes.saturating_add(bytes);
                        freed_job = true;
                    } else {
                        any_locked_or_retained = true;
                    }
                } else {
                    freed_job = true;
                }

                if freed_job {
                    let _ = self.store.with_connection(|conn| {
                        conn.execute(
                            "DELETE FROM storage_reservations WHERE job_id = ?1",
                            params![job_id],
                        )?;
                        Ok(())
                    });
                    report.released_reservations += 1;
                }
            }

            if !any_locked_or_retained {
                if is_safe_managed_staging_dir(&inst.instance_dir, managed_roots)
                    && inst.instance_dir.exists()
                {
                    let _ = std::fs::remove_dir_all(&inst.instance_dir);
                }
                let _ = self.store.with_connection(|conn| {
                    conn.execute(
                        "DELETE FROM storage_instances WHERE instance_id = ?1",
                        params![inst.instance_id],
                    )?;
                    Ok(())
                });
                report.cleaned_instances += 1;
            }
        }

        // Also reconcile any dangling reservation rows whose instance no longer exists and process is dead
        let orphan_rows: Vec<(String, u32, u64, String, String, String)> = self
            .store
            .with_connection(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT r.job_id, r.pid, r.process_start_ticks, r.boot_id, r.state, r.staging_dir
                     FROM storage_reservations r
                     LEFT JOIN storage_instances i ON r.instance_id = i.instance_id
                     WHERE i.instance_id IS NULL AND r.instance_id != ?1",
                )?;
                let rows = stmt.query_map(params![self.instance_id], |r| {
                    Ok((
                        r.get(0)?,
                        r.get::<_, i64>(1)?.max(0) as u32,
                        r.get::<_, i64>(2)?.max(0) as u64,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ))
                })?;
                Ok(rows.flatten().collect())
            })
            .unwrap_or_default();

        for (job_id, pid, ticks, boot_id, state, staging_str) in orphan_rows {
            if is_process_instance_alive(pid, ticks, &boot_id, None, &current_boot) {
                continue;
            }
            if state == "ready" && Path::new(&staging_str).exists() {
                continue;
            }
            let p = PathBuf::from(&staging_str);
            if is_safe_managed_staging_dir(&p, managed_roots) && p.exists() {
                let bytes = dir_bytes(&p);
                if std::fs::remove_dir_all(&p).is_err() {
                    continue;
                }
                report.removed_staging_bytes = report.removed_staging_bytes.saturating_add(bytes);
            }
            let _ = self.store.with_connection(|conn| {
                conn.execute(
                    "DELETE FROM storage_reservations WHERE job_id = ?1",
                    params![job_id],
                )?;
                Ok(())
            });
            report.released_reservations += 1;
        }

        report
    }

    pub fn build_preflight(
        &self,
        estimate: StorageEstimate,
        staging_vol: &VolumeInfo,
        dest_vol: Option<&VolumeInfo>,
        delivery: DeliveryMode,
        settings: &AppSettings,
        exclude_job: Option<&str>,
    ) -> Result<StoragePreflight> {
        let min_reserve = crate::estimator::min_free_reserve_bytes(settings);
        let temp_max = crate::estimator::temp_quota_max_bytes(settings);

        let (staging_other, dest_other, temp_used) = self.store.with_connection(|conn| {
            let s_other = query_volume_unwritten_bytes(conn, &staging_vol.volume_id, exclude_job)?;
            let d_other = if let Some(dv) = dest_vol {
                if dv.volume_id != staging_vol.volume_id {
                    query_volume_unwritten_bytes(conn, &dv.volume_id, exclude_job)?
                } else {
                    s_other
                }
            } else {
                0
            };
            let t_used = query_temp_committed_bytes(conn, exclude_job)?;
            Ok((s_other, d_other, t_used))
        })?;

        let staging_usable = staging_vol
            .available_bytes
            .saturating_sub(min_reserve)
            .saturating_sub(staging_other);
        let staging_snap = VolumeSnapshot {
            volume_id: staging_vol.volume_id.clone(),
            path: staging_vol.path.clone(),
            available_bytes: staging_vol.available_bytes,
            total_bytes: staging_vol.total_bytes,
            other_reserved_bytes: staging_other,
            usable_bytes: staging_usable,
            min_free_reserve_bytes: min_reserve,
        };

        let dest_snap = dest_vol.map(|dv| {
            let usable = dv
                .available_bytes
                .saturating_sub(min_reserve)
                .saturating_sub(dest_other);
            VolumeSnapshot {
                volume_id: dv.volume_id.clone(),
                path: dv.path.clone(),
                available_bytes: dv.available_bytes,
                total_bytes: dv.total_bytes,
                other_reserved_bytes: dest_other,
                usable_bytes: usable,
                min_free_reserve_bytes: min_reserve,
            }
        });

        let mut reason = None;
        if delivery == DeliveryMode::SendToDevice
            && temp_max > 0
            && temp_used.saturating_add(estimate.peak_staging_bytes) > temp_max
        {
            reason = Some(format!(
                "Temporary device-delivery quota exceeded (need {}, available quota {} of {}).",
                crate::detector::format_bytes_compact(estimate.peak_staging_bytes),
                crate::detector::format_bytes_compact(temp_max.saturating_sub(temp_used)),
                crate::detector::format_bytes_compact(temp_max),
            ));
        } else if staging_usable < estimate.peak_staging_bytes {
            reason = Some(format!(
                "Insufficient disk space on staging volume: need {} peak, only {} usable after {} reserve & {} active reservations.",
                crate::detector::format_bytes_compact(estimate.peak_staging_bytes),
                crate::detector::format_bytes_compact(staging_usable),
                crate::detector::format_bytes_compact(min_reserve),
                crate::detector::format_bytes_compact(staging_other),
            ));
        } else if !estimate.same_filesystem && delivery == DeliveryMode::SaveToPc {
            if let Some(ref ds) = dest_snap {
                if ds.usable_bytes < estimate.final_output_bytes {
                    reason = Some(format!(
                        "Insufficient disk space on destination volume: need {}, only {} usable after reserve & active reservations.",
                        crate::detector::format_bytes_compact(estimate.final_output_bytes),
                        crate::detector::format_bytes_compact(ds.usable_bytes),
                    ));
                }
            }
        }

        Ok(StoragePreflight {
            ready: reason.is_none(),
            reason,
            estimate,
            staging_volume: staging_snap,
            dest_volume: dest_snap,
            temp_quota_max_bytes: temp_max,
            temp_quota_used_bytes: temp_used,
        })
    }

    /// Atomically validate capacity across ALL cooperating ProTube processes and insert the reservation
    /// inside a SQLite `BEGIN IMMEDIATE` transaction. Prevents TOCTOU admission races between processes.
    pub fn admit_job(&self, params: &AdmitJobParams) -> Result<StoragePreflight> {
        let now = epoch_secs_now();
        let delivery_str = match params.delivery {
            DeliveryMode::SaveToPc => "save_to_pc",
            DeliveryMode::SendToDevice => "send_to_device",
        };
        let conf_str = match params.estimate.confidence {
            SizeConfidence::Exact => "exact",
            SizeConfidence::Estimated => "estimated",
            SizeConfidence::Unknown => "unknown",
        };

        self.store.with_connection(|conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let staging_other = query_volume_unwritten_bytes(
                &tx,
                &params.staging_vol.volume_id,
                Some(&params.job_id),
            )?;
            let dest_other = if params.dest_vol.volume_id != params.staging_vol.volume_id {
                query_volume_unwritten_bytes(
                    &tx,
                    &params.dest_vol.volume_id,
                    Some(&params.job_id),
                )?
            } else {
                staging_other
            };
            let temp_used = query_temp_committed_bytes(&tx, Some(&params.job_id))?;

            let staging_usable = params
                .staging_vol
                .available_bytes
                .saturating_sub(params.min_free_reserve_bytes)
                .saturating_sub(staging_other);
            let dest_usable = params
                .dest_vol
                .available_bytes
                .saturating_sub(params.min_free_reserve_bytes)
                .saturating_sub(dest_other);

            if params.delivery == DeliveryMode::SendToDevice
                && params.temp_quota_max_bytes > 0
                && temp_used.saturating_add(params.estimate.peak_staging_bytes)
                    > params.temp_quota_max_bytes
            {
                bail!(
                    "Temporary storage limit reached ({} reserved + {} needed > {} limit). Free completed device transfers or raise temporary limit.",
                    crate::detector::format_bytes_compact(temp_used),
                    crate::detector::format_bytes_compact(params.estimate.peak_staging_bytes),
                    crate::detector::format_bytes_compact(params.temp_quota_max_bytes),
                );
            }

            if staging_usable < params.estimate.peak_staging_bytes {
                bail!(
                    "Insufficient disk space: job needs {} peak, only {} usable ({} free, {} reserved by active ProTube jobs, {} reserve).",
                    crate::detector::format_bytes_compact(params.estimate.peak_staging_bytes),
                    crate::detector::format_bytes_compact(staging_usable),
                    crate::detector::format_bytes_compact(params.staging_vol.available_bytes),
                    crate::detector::format_bytes_compact(staging_other),
                    crate::detector::format_bytes_compact(params.min_free_reserve_bytes),
                );
            }

            if !params.estimate.same_filesystem
                && params.delivery == DeliveryMode::SaveToPc
                && dest_usable < params.estimate.final_output_bytes
            {
                bail!(
                    "Insufficient space on destination volume: needs {}, only {} usable ({} reserved by active ProTube jobs).",
                    crate::detector::format_bytes_compact(params.estimate.final_output_bytes),
                    crate::detector::format_bytes_compact(dest_usable),
                    crate::detector::format_bytes_compact(dest_other),
                );
            }

            let expires_at = now + 3600;
            tx.execute(
                "INSERT INTO storage_reservations
                 (job_id, instance_id, pid, process_start_ticks, boot_id, volume_id,
                  staging_volume_id, dest_volume_id, delivery_mode, state, size_confidence,
                  reserved_peak_bytes, materialized_bytes, final_dest_bytes, staging_dir,
                  cleanup_pending, created_at, updated_at, expires_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'queued', ?10, ?11, 0, ?12, ?13, 0, ?14, ?15, ?16)
                 ON CONFLICT(job_id) DO UPDATE SET
                   state = 'queued',
                   reserved_peak_bytes = excluded.reserved_peak_bytes,
                   final_dest_bytes = excluded.final_dest_bytes,
                   staging_dir = excluded.staging_dir,
                   updated_at = excluded.updated_at,
                   expires_at = excluded.expires_at",
                params![
                    params.job_id,
                    self.instance_id,
                    self.identity.pid as i64,
                    self.identity.start_ticks as i64,
                    self.identity.boot_id,
                    params.staging_vol.volume_id,
                    params.staging_vol.volume_id,
                    params.dest_vol.volume_id,
                    delivery_str,
                    conf_str,
                    params.estimate.peak_staging_bytes as i64,
                    params.estimate.final_output_bytes as i64,
                    params.staging_dir.to_string_lossy().to_string(),
                    now,
                    now,
                    expires_at,
                ],
            )?;
            tx.commit()?;

            Ok(StoragePreflight {
                ready: true,
                reason: None,
                estimate: params.estimate.clone(),
                staging_volume: VolumeSnapshot {
                    volume_id: params.staging_vol.volume_id.clone(),
                    path: params.staging_vol.path.clone(),
                    available_bytes: params.staging_vol.available_bytes,
                    total_bytes: params.staging_vol.total_bytes,
                    other_reserved_bytes: staging_other,
                    usable_bytes: staging_usable,
                    min_free_reserve_bytes: params.min_free_reserve_bytes,
                },
                dest_volume: Some(VolumeSnapshot {
                    volume_id: params.dest_vol.volume_id.clone(),
                    path: params.dest_vol.path.clone(),
                    available_bytes: params.dest_vol.available_bytes,
                    total_bytes: params.dest_vol.total_bytes,
                    other_reserved_bytes: dest_other,
                    usable_bytes: dest_usable,
                    min_free_reserve_bytes: params.min_free_reserve_bytes,
                }),
                temp_quota_max_bytes: params.temp_quota_max_bytes,
                temp_quota_used_bytes: temp_used,
            })
        })
    }

    pub fn update_state(&self, job_id: &str, state: &str, expires_at_delta_secs: Option<i64>) {
        let now = epoch_secs_now();
        let _ = self.store.with_connection(|conn| {
            if let Some(delta) = expires_at_delta_secs {
                conn.execute(
                    "UPDATE storage_reservations
                     SET state = ?2, updated_at = ?3, expires_at = ?4
                     WHERE job_id = ?1",
                    params![job_id, state, now, now + delta],
                )?;
            } else {
                conn.execute(
                    "UPDATE storage_reservations
                     SET state = ?2, updated_at = ?3
                     WHERE job_id = ?1",
                    params![job_id, state, now],
                )?;
            }
            Ok(())
        });
    }

    /// Update observed materialized staging bytes and dynamically expand reservation if needed.
    /// Returns Err if quota, free-disk reserve, or concurrent sibling reservations prohibit growth.
    pub fn report_usage_and_expand(
        &self,
        job_id: &str,
        observed_bytes: u64,
        volume_path: &Path,
        min_free_reserve: u64,
        temp_quota_max: u64,
        enforce_temp_quota: bool,
    ) -> Result<()> {
        let now = epoch_secs_now();
        let vol = inspect_volume(volume_path);
        self.store.with_connection(|conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let row: Option<(i64, String, i64)> = tx
                .query_row(
                    "SELECT reserved_peak_bytes, volume_id, expires_at FROM storage_reservations WHERE job_id = ?1",
                    params![job_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .ok();
            let Some((reserved_i64, _vol_id, _exp)) = row else {
                return Ok(());
            };
            let current_reserved = reserved_i64.max(0) as u64;
            let other_unwritten = query_volume_unwritten_bytes(&tx, &vol.volume_id, Some(job_id))?;

            if min_free_reserve > 0
                && vol.available_bytes.saturating_sub(other_unwritten) < min_free_reserve
            {
                bail!(
                    "Host free disk space dropped below configured reserve ({} free vs {} reserve after sibling reservations). Stopping active job.",
                    crate::detector::format_bytes_compact(vol.available_bytes),
                    crate::detector::format_bytes_compact(min_free_reserve),
                );
            }

            if enforce_temp_quota && temp_quota_max > 0 {
                let temp_other = query_temp_committed_bytes(&tx, Some(job_id))?;
                if temp_other.saturating_add(observed_bytes) > temp_quota_max {
                    bail!(
                        "Temporary storage limit exceeded ({} + {} > {} limit).",
                        crate::detector::format_bytes_compact(temp_other),
                        crate::detector::format_bytes_compact(observed_bytes),
                        crate::detector::format_bytes_compact(temp_quota_max),
                    );
                }
            }

            let mut new_reserved = current_reserved;
            if observed_bytes > current_reserved {
                // Attempt bounded reservation expansion for unknown/underestimated media
                let headroom = (16 * 1024 * 1024).min(observed_bytes.max(64 * 1024));
                let mut requested = observed_bytes.saturating_add(headroom);
                if enforce_temp_quota && temp_quota_max > 0 {
                    let temp_other = query_temp_committed_bytes(&tx, Some(job_id))?;
                    let cap_left = temp_quota_max.saturating_sub(temp_other);
                    requested = requested.min(cap_left.max(observed_bytes));
                }
                let extra_needed = requested.saturating_sub(observed_bytes);
                if vol.available_bytes.saturating_sub(other_unwritten)
                    < min_free_reserve.saturating_add(extra_needed)
                {
                    bail!(
                        "Insufficient disk space to expand active download past {} (only {} usable remaining).",
                        crate::detector::format_bytes_compact(current_reserved),
                        crate::detector::format_bytes_compact(vol.available_bytes.saturating_sub(other_unwritten)),
                    );
                }
                new_reserved = requested;
            }

            tx.execute(
                "UPDATE storage_reservations
                 SET materialized_bytes = ?2, reserved_peak_bytes = ?3, updated_at = ?4
                 WHERE job_id = ?1",
                params![job_id, observed_bytes as i64, new_reserved as i64, now],
            )?;
            tx.commit()?;
            Ok(())
        })
    }

    pub fn mark_cleanup_pending(&self, job_id: &str, remaining_bytes: u64) {
        if let Err(err) = self.try_mark_cleanup_pending(job_id, remaining_bytes) {
            tracing::warn!("Could not persist cleanup_pending for {job_id}: {err}");
        }
    }

    pub fn try_mark_cleanup_pending(&self, job_id: &str, remaining_bytes: u64) -> Result<()> {
        let now = epoch_secs_now();
        self.store.with_connection(|conn| {
            conn.execute(
                "UPDATE storage_reservations
                 SET state = 'cleanup_pending', cleanup_pending = 1, materialized_bytes = ?2, reserved_peak_bytes = ?2, updated_at = ?3
                 WHERE job_id = ?1",
                params![job_id, remaining_bytes as i64, now],
            )?;
            Ok(())
        })
    }

    pub fn release_reservation(&self, job_id: &str) {
        if let Err(err) = self.try_release_reservation(job_id) {
            tracing::warn!("Could not release SQLite reservation for {job_id}: {err}");
        }
    }

    pub fn try_release_reservation(&self, job_id: &str) -> Result<()> {
        self.store.with_connection(|conn| {
            conn.execute(
                "DELETE FROM storage_reservations WHERE job_id = ?1",
                params![job_id],
            )?;
            Ok(())
        })
    }

    pub fn list_active_reservations(&self) -> Vec<LedgerReservationSummary> {
        self.store
            .with_connection(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT job_id, instance_id, pid, volume_id, delivery_mode, state,
                            size_confidence, reserved_peak_bytes, materialized_bytes, cleanup_pending
                     FROM storage_reservations ORDER BY created_at DESC",
                )?;
                let rows = stmt.query_map([], |r| {
                    Ok(LedgerReservationSummary {
                        job_id: r.get(0)?,
                        instance_id: r.get(1)?,
                        pid: r.get::<_, i64>(2)?.max(0) as u32,
                        volume_id: r.get(3)?,
                        delivery_mode: r.get(4)?,
                        state: r.get(5)?,
                        size_confidence: r.get(6)?,
                        reserved_peak_bytes: r.get::<_, i64>(7)?.max(0) as u64,
                        materialized_bytes: r.get::<_, i64>(8)?.max(0) as u64,
                        cleanup_pending: r.get::<_, i64>(9)? != 0,
                    })
                })?;
                Ok(rows.flatten().collect())
            })
            .unwrap_or_default()
    }
}

fn query_volume_unwritten_bytes(
    conn: &rusqlite::Connection,
    volume_id: &str,
    exclude_job: Option<&str>,
) -> Result<u64> {
    let excl = exclude_job.unwrap_or("");
    let mut stmt = conn.prepare(
        "SELECT staging_volume_id, dest_volume_id, delivery_mode, state,
                reserved_peak_bytes, materialized_bytes, final_dest_bytes
         FROM storage_reservations
         WHERE job_id != ?1 AND state NOT IN ('completed', 'failed', 'cancelled', 'expired')",
    )?;
    let rows = stmt.query_map(params![excl], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, i64>(4)?.max(0) as u64,
            r.get::<_, i64>(5)?.max(0) as u64,
            r.get::<_, i64>(6)?.max(0) as u64,
        ))
    })?;

    let mut total = 0u64;
    for item in rows.flatten() {
        let (svid, dvid, delivery, state, res_peak, mat, final_dest) = item;
        if svid == volume_id {
            // Bytes already materialized have already reduced statvfs available_bytes; only subtract remaining peak!
            let unwritten = if matches!(
                state.as_str(),
                "ready" | "transferring" | "successfully_served"
            ) {
                0
            } else {
                res_peak.saturating_sub(mat)
            };
            total = total.saturating_add(unwritten);
        } else if dvid == volume_id
            && delivery == "save_to_pc"
            && !matches!(
                state.as_str(),
                "publishing" | "completed" | "failed" | "cancelled"
            )
        {
            total = total.saturating_add(final_dest);
        }
    }
    Ok(total)
}

fn query_temp_committed_bytes(
    conn: &rusqlite::Connection,
    exclude_job: Option<&str>,
) -> Result<u64> {
    let excl = exclude_job.unwrap_or("");
    let sum_i64: i64 = conn.query_row(
        "SELECT COALESCE(SUM(MAX(reserved_peak_bytes, materialized_bytes)), 0)
         FROM storage_reservations
         WHERE job_id != ?1
           AND delivery_mode = 'send_to_device'
           AND state NOT IN ('completed', 'failed', 'cancelled', 'expired')",
        params![excl],
        |r| r.get(0),
    )?;
    Ok(sum_i64.max(0) as u64)
}

fn is_safe_managed_staging_dir(path: &Path, managed_roots: &[PathBuf]) -> bool {
    if path.as_os_str().is_empty() {
        return false;
    }
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if is_symlink_or_reparse(&meta) {
            return false;
        }
    }
    let Ok(canon) = canonicalize_with_ancestors(path) else {
        return false;
    };
    managed_roots.iter().any(|root| {
        let rc = canonicalize_with_ancestors(root).unwrap_or_else(|_| root.clone());
        canon != rc && canon.starts_with(&rc)
    })
}

#[doc(hidden)]
pub fn dir_bytes(dir: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut sum = 0u64;
    for entry in rd.flatten() {
        let p = entry.path();
        if let Ok(m) = std::fs::symlink_metadata(&p) {
            if is_symlink_or_reparse(&m) {
                continue;
            }
            if m.is_dir() {
                sum = sum.saturating_add(dir_bytes(&p));
            } else if m.is_file() {
                sum = sum.saturating_add(m.len());
            }
        }
    }
    sum
}
