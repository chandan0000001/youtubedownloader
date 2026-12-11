use std::path::{Path, PathBuf};

use crate::models::{
    AppSettings, DeliveryMode, DownloadMediaType, DownloadRequest, InputKind, InspectResult,
    PlaylistItem, SizeConfidence, StageRequirement, StorageEstimate,
};
use crate::path_guard::canonicalize_with_ancestors;

const MIN_MUX_OVERHEAD_BYTES: u64 = 4 * 1024 * 1024;
const AUDIO_TAG_OVERHEAD_BYTES: u64 = 2 * 1024 * 1024;
const PLAYLIST_WORKER_CONCURRENCY: u64 = 3;

#[derive(Debug, Clone)]
pub struct VolumeInfo {
    pub volume_id: String,
    pub path: String,
    pub available_bytes: u64,
    pub total_bytes: u64,
    pub fs_type: String,
}

fn nearest_existing_dir(path: &Path) -> PathBuf {
    let resolved = canonicalize_with_ancestors(path).unwrap_or_else(|_| path.to_path_buf());
    let mut cur = resolved;
    while !cur.exists() {
        if !cur.pop() {
            break;
        }
    }
    if cur.as_os_str().is_empty() {
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
    } else {
        cur
    }
}

#[cfg(unix)]
pub fn inspect_volume(path: &Path) -> VolumeInfo {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;

    let probe_path = nearest_existing_dir(path);
    let dev = std::fs::metadata(&probe_path).map(|m| m.dev()).unwrap_or(0);
    let mut available_bytes = 0u64;
    let mut total_bytes = 0u64;

    if let Ok(c_path) = CString::new(probe_path.as_os_str().as_bytes()) {
        unsafe {
            let mut stat: libc::statvfs = std::mem::zeroed();
            if libc::statvfs(c_path.as_ptr(), &mut stat) == 0 {
                let fr = if stat.f_frsize > 0 {
                    stat.f_frsize as u64
                } else {
                    stat.f_bsize as u64
                };
                available_bytes = (stat.f_bavail as u64).saturating_mul(fr);
                total_bytes = (stat.f_blocks as u64).saturating_mul(fr);
            }
        }
    }

    let fs_type = detect_linux_fs_type(&probe_path).unwrap_or_else(|| "unix".to_string());

    VolumeInfo {
        volume_id: format!("dev:{dev}"),
        path: probe_path.to_string_lossy().to_string(),
        available_bytes,
        total_bytes,
        fs_type,
    }
}

#[cfg(unix)]
fn detect_linux_fs_type(probe_path: &Path) -> Option<String> {
    let content = std::fs::read_to_string("/proc/mounts").ok()?;
    let target = probe_path.to_string_lossy();
    let mut best_len = 0usize;
    let mut best_fs = None;
    for line in content.lines() {
        let mut parts = line.split_whitespace();
        let _dev = parts.next()?;
        let mount = parts.next()?;
        let fstype = parts.next()?;
        let unescaped = mount.replace("\\040", " ");
        if target.starts_with(&unescaped) && unescaped.len() >= best_len {
            best_len = unescaped.len();
            best_fs = Some(fstype.to_string());
        }
    }
    best_fs
}

#[cfg(windows)]
pub fn inspect_volume(path: &Path) -> VolumeInfo {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetVolumeInformationW, GetVolumePathNameW,
    };

    let probe_path = nearest_existing_dir(path);
    let mut wide: Vec<u16> = probe_path.as_os_str().encode_wide().collect();
    wide.push(0);

    let mut avail: u64 = 0;
    let mut total: u64 = 0;
    let mut root_buf = [0u16; 260];
    let mut serial: u32 = 0;
    let mut fs_buf = [0u16; 64];

    unsafe {
        let _ = GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut avail as *mut u64,
            &mut total as *mut u64,
            std::ptr::null_mut(),
        );
        if GetVolumePathNameW(wide.as_ptr(), root_buf.as_mut_ptr(), root_buf.len() as u32) != 0 {
            let _ = GetVolumeInformationW(
                root_buf.as_ptr(),
                std::ptr::null_mut(),
                0,
                &mut serial as *mut u32,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                fs_buf.as_mut_ptr(),
                fs_buf.len() as u32,
            );
        }
    }

    let root_len = root_buf.iter().position(|&c| c == 0).unwrap_or(0);
    let root_str = if root_len > 0 {
        String::from_utf16_lossy(&root_buf[..root_len])
    } else {
        probe_path.to_string_lossy().to_string()
    };
    let fs_len = fs_buf.iter().position(|&c| c == 0).unwrap_or(0);
    let fs_type = if fs_len > 0 {
        String::from_utf16_lossy(&fs_buf[..fs_len])
    } else {
        "NTFS".to_string()
    };

    let volume_id = if serial != 0 {
        format!("winvol:{serial:08x}")
    } else {
        format!("winpath:{}", root_str.to_ascii_lowercase())
    };

    VolumeInfo {
        volume_id,
        path: root_str,
        available_bytes: avail,
        total_bytes: total,
        fs_type,
    }
}

pub fn unknown_default_bytes(settings: &AppSettings) -> u64 {
    if let Ok(raw) = std::env::var("PROTUBE_UNKNOWN_SIZE_RESERVATION_BYTES") {
        if let Ok(v) = raw.trim().parse::<u64>() {
            return v.max(1024 * 1024);
        }
    }
    settings.unknown_size_default_mb.saturating_mul(1024 * 1024)
}

pub fn min_free_reserve_bytes(settings: &AppSettings) -> u64 {
    if let Ok(raw) = std::env::var("PROTUBE_MIN_FREE_DISK_BYTES") {
        if let Ok(v) = raw.trim().parse::<u64>() {
            return v;
        }
    }
    settings.min_free_reserve_mb.saturating_mul(1024 * 1024)
}

pub fn temp_quota_max_bytes(settings: &AppSettings) -> u64 {
    if let Ok(raw) = std::env::var("PROTUBE_TEMP_MAX_BYTES") {
        if let Ok(v) = raw.trim().parse::<u64>() {
            return v;
        }
    }
    u64::from(settings.temp_max_gb).saturating_mul(1024 * 1024 * 1024)
}

fn heuristic_video_kbps(format: &str) -> u64 {
    let h: u32 = format.trim().trim_end_matches('p').parse().unwrap_or(1080);
    match h {
        2160.. => 18_000,
        1440..=2159 => 10_000,
        1080..=1439 => 4_500,
        720..=1079 => 2_500,
        480..=719 => 1_200,
        _ => 700,
    }
}

fn estimate_item_bytes_from_duration(
    duration_secs: Option<u64>,
    media_type: DownloadMediaType,
    format: &str,
    quality: Option<&str>,
    fallback_unknown: u64,
) -> (u64, SizeConfidence) {
    let Some(dur) = duration_secs.filter(|&d| d > 0 && d <= 86_400) else {
        return (fallback_unknown, SizeConfidence::Unknown);
    };

    let bytes = match media_type {
        DownloadMediaType::Audio => {
            if format.eq_ignore_ascii_case("wav") {
                dur.saturating_mul(176_400)
            } else {
                let kbps: u64 = quality
                    .and_then(|q| q.trim().parse::<u64>().ok())
                    .unwrap_or(192)
                    .clamp(64, 512);
                dur.saturating_mul(kbps).saturating_mul(125)
            }
        }
        DownloadMediaType::Video | DownloadMediaType::Original => {
            let kbps = heuristic_video_kbps(format).saturating_add(160);
            dur.saturating_mul(kbps).saturating_mul(125)
        }
    };

    (bytes.max(512 * 1024), SizeConfidence::Estimated)
}

fn resolve_single_media_from_inspect(
    req: &DownloadRequest,
    inspect: Option<&InspectResult>,
    settings: &AppSettings,
) -> (u64, SizeConfidence) {
    let fallback = unknown_default_bytes(settings);

    if let Some(bytes) = req.estimated_media_bytes.filter(|&b| b > 0) {
        let conf = req.size_confidence.unwrap_or(SizeConfidence::Estimated);
        return (bytes, conf);
    }

    match inspect {
        Some(InspectResult::Video {
            duration_seconds,
            video_formats,
            audio_formats,
            ..
        }) => match req.media_type {
            DownloadMediaType::Audio => {
                if let Some(opt) = audio_formats.iter().find(|a| {
                    a.format.eq_ignore_ascii_case(&req.format)
                        && req
                            .quality
                            .as_deref()
                            .map(|q| a.bitrate == q)
                            .unwrap_or(true)
                }) {
                    if let Some(sz) = opt.approx_size_bytes.filter(|&b| b > 0) {
                        return (sz, SizeConfidence::Estimated);
                    }
                }
                estimate_item_bytes_from_duration(
                    *duration_seconds,
                    req.media_type,
                    &req.format,
                    req.quality.as_deref(),
                    fallback / 4,
                )
            }
            DownloadMediaType::Video | DownloadMediaType::Original => {
                if let Some(opt) = video_formats
                    .iter()
                    .find(|v| v.resolution.eq_ignore_ascii_case(&req.format))
                    .or_else(|| video_formats.first())
                {
                    if let Some(sz) = opt.approx_size_bytes.filter(|&b| b > 0) {
                        return (sz, SizeConfidence::Estimated);
                    }
                }
                estimate_item_bytes_from_duration(
                    *duration_seconds,
                    req.media_type,
                    &req.format,
                    req.quality.as_deref(),
                    fallback,
                )
            }
        },
        Some(InspectResult::Social { items, .. }) => {
            let known_sum: u64 = items.iter().filter_map(|i| i.estimated_bytes).sum();
            let unknown_count = items.iter().filter(|i| i.estimated_bytes.is_none()).count() as u64;
            if known_sum > 0 && unknown_count == 0 {
                (known_sum, SizeConfidence::Estimated)
            } else if known_sum > 0 {
                let est = known_sum.saturating_add(unknown_count.saturating_mul(24 * 1024 * 1024));
                (est, SizeConfidence::Unknown)
            } else {
                let count = items.len().max(1) as u64;
                (
                    count.saturating_mul(24 * 1024 * 1024),
                    SizeConfidence::Unknown,
                )
            }
        }
        _ => (fallback, SizeConfidence::Unknown),
    }
}

pub fn estimate_storage_requirements(
    req: &DownloadRequest,
    inspect: Option<&InspectResult>,
    settings: &AppSettings,
    staging_root: &Path,
    dest_dir: &Path,
) -> StorageEstimate {
    let staging_vol = inspect_volume(staging_root);
    let dest_vol = if req.delivery == DeliveryMode::SaveToPc {
        inspect_volume(dest_dir)
    } else {
        staging_vol.clone()
    };
    let same_filesystem = staging_vol.volume_id == dest_vol.volume_id;
    let unknown_item = unknown_default_bytes(settings);

    if req.source == InputKind::YoutubePlaylist {
        return estimate_playlist_storage(
            req,
            inspect,
            settings,
            unknown_item,
            same_filesystem,
            staging_vol.volume_id,
            dest_vol.volume_id,
        );
    }

    let (media_bytes, confidence) = resolve_single_media_from_inspect(req, inspect, settings);
    let is_split_video = matches!(
        req.media_type,
        DownloadMediaType::Video | DownloadMediaType::Original
    ) && matches!(
        req.source,
        InputKind::YoutubeVideo | InputKind::YoutubeMusic | InputKind::YoutubePlaylist
    );

    let (peak_staging_bytes, overhead_bytes, stages) = match req.media_type {
        DownloadMediaType::Audio => {
            let download_src = media_bytes;
            let overhead = AUDIO_TAG_OVERHEAD_BYTES;
            // Raw downloaded stream + transcoded/tagged output briefly coexist before cleanup
            let peak = download_src
                .saturating_add(media_bytes)
                .saturating_add(overhead);
            let mut st = vec![
                StageRequirement {
                    label: "Download audio source".into(),
                    bytes: download_src,
                    note: None,
                },
                StageRequirement {
                    label: "Convert & embed metadata".into(),
                    bytes: peak,
                    note: Some("Source + converted track coexist briefly".into()),
                },
            ];
            if !same_filesystem && req.delivery == DeliveryMode::SaveToPc {
                st.push(StageRequirement {
                    label: "Publish to destination volume".into(),
                    bytes: media_bytes,
                    note: Some("Cross-filesystem verified copy".into()),
                });
            }
            (peak, media_bytes.saturating_add(overhead), st)
        }
        DownloadMediaType::Video | DownloadMediaType::Original => {
            let overhead = (media_bytes / 50).max(MIN_MUX_OVERHEAD_BYTES);
            let item_count = match inspect {
                Some(InspectResult::Social { items, .. }) => items.len().max(1),
                _ => 1,
            };
            if is_split_video {
                // Adaptive Video+Audio chunks (~media_bytes) + merged MP4 (~media_bytes) coexist during FFmpeg muxing
                let peak = media_bytes.saturating_mul(2).saturating_add(overhead);
                let mut st = vec![
                    StageRequirement {
                        label: "Download Video + Audio streams".into(),
                        bytes: media_bytes,
                        note: None,
                    },
                    StageRequirement {
                        label: "FFmpeg merge into MP4".into(),
                        bytes: peak,
                        note: Some("Raw streams + merged MP4 coexist before temp cleanup".into()),
                    },
                ];
                if !same_filesystem && req.delivery == DeliveryMode::SaveToPc {
                    st.push(StageRequirement {
                        label: "Publish to destination volume".into(),
                        bytes: media_bytes,
                        note: Some("Cross-filesystem verified copy".into()),
                    });
                }
                (peak, media_bytes.saturating_add(overhead), st)
            } else if req.delivery == DeliveryMode::SendToDevice && item_count > 1 {
                let zip_overhead = (media_bytes / 50).max(2 * 1024 * 1024);
                let peak = media_bytes.saturating_mul(2).saturating_add(zip_overhead);
                let st = vec![
                    StageRequirement {
                        label: format!("Download {item_count} media items"),
                        bytes: media_bytes,
                        note: None,
                    },
                    StageRequirement {
                        label: "Create delivery ZIP bundle".into(),
                        bytes: peak,
                        note: Some("Source items + ZIP coexist before source deletion".into()),
                    },
                ];
                (peak, media_bytes.saturating_add(zip_overhead), st)
            } else {
                let st = vec![StageRequirement {
                    label: "Download media file".into(),
                    bytes: media_bytes.saturating_add(overhead),
                    note: None,
                }];
                (media_bytes.saturating_add(overhead), overhead, st)
            }
        }
    };

    let final_output_bytes = media_bytes;

    let _ = settings;

    StorageEstimate {
        estimated_media_bytes: media_bytes,
        peak_staging_bytes,
        final_output_bytes,
        processing_overhead_bytes: overhead_bytes,
        confidence,
        same_filesystem,
        staging_volume_id: staging_vol.volume_id,
        dest_volume_id: dest_vol.volume_id,
        stages,
    }
}

fn selected_playlist_items<'a>(
    req: &'a DownloadRequest,
    inspect: Option<&'a InspectResult>,
) -> Vec<&'a PlaylistItem> {
    let source_items: &[PlaylistItem] = if !req.playlist_items.is_empty() {
        &req.playlist_items
    } else if let Some(InspectResult::Playlist { items, .. }) = inspect {
        items
    } else {
        &[]
    };

    if req.playlist_indices.is_empty() {
        source_items.iter().collect()
    } else {
        source_items
            .iter()
            .filter(|it| req.playlist_indices.contains(&it.index))
            .collect()
    }
}

fn estimate_playlist_storage(
    req: &DownloadRequest,
    inspect: Option<&InspectResult>,
    _settings: &AppSettings,
    unknown_item: u64,
    same_filesystem: bool,
    staging_volume_id: String,
    dest_volume_id: String,
) -> StorageEstimate {
    let items = selected_playlist_items(req, inspect);
    let count = if items.is_empty() {
        req.playlist_indices.len().max(1)
    } else {
        items.len()
    };

    let mut total_media = 0u64;
    let mut max_item = 0u64;
    let mut all_estimated = !items.is_empty();

    if items.is_empty() {
        all_estimated = false;
        if let Some(pre) = req.estimated_media_bytes.filter(|&b| b > 0) {
            total_media = pre;
            max_item = (pre / (count as u64).max(1)).max(1024 * 1024);
        } else {
            max_item = unknown_item;
            total_media = unknown_item.saturating_mul(count as u64);
        }
    } else {
        for item in &items {
            let (sz, conf) = estimate_item_bytes_from_duration(
                item.duration_seconds,
                req.media_type,
                &req.format,
                req.quality.as_deref(),
                unknown_item,
            );
            if conf == SizeConfidence::Unknown {
                all_estimated = false;
            }
            total_media = total_media.saturating_add(sz);
            max_item = max_item.max(sz);
        }
    }

    let confidence = req.size_confidence.unwrap_or({
        if all_estimated {
            SizeConfidence::Estimated
        } else {
            SizeConfidence::Unknown
        }
    });

    let active_workers = (count as u64).min(PLAYLIST_WORKER_CONCURRENCY);
    // Active workers keep raw + muxed copy of in-flight tracks before moving/deleting
    let worker_mux_scratch = max_item
        .saturating_mul(active_workers)
        .saturating_add(MIN_MUX_OVERHEAD_BYTES.saturating_mul(active_workers));

    let (peak_staging_bytes, overhead_bytes, stages) = if req.delivery == DeliveryMode::SendToDevice
    {
        let zip_overhead = (total_media / 50).max(4 * 1024 * 1024);
        let peak = if count > 1 {
            // Downloaded playlist files + packaged ZIP coexist briefly before raw cleanup
            total_media.saturating_mul(2).saturating_add(zip_overhead)
        } else {
            total_media.saturating_add(worker_mux_scratch)
        };
        let st = vec![
            StageRequirement {
                label: format!("Download {count} playlist item(s)"),
                bytes: total_media,
                note: None,
            },
            StageRequirement {
                label: "Bundle playlist ZIP".into(),
                bytes: peak,
                note: Some("Items + ZIP coexist until raw staging files are removed".into()),
            },
        ];
        (peak, total_media.saturating_add(zip_overhead), st)
    } else if same_filesystem {
        // Items are published into dest_dir sequentially as each track completes,
        // freeing staged tracks immediately while holding finished outputs on the shared disk.
        let peak = total_media.saturating_add(worker_mux_scratch);
        let st = vec![
            StageRequirement {
                label: format!("Publish {count} playlist item(s)"),
                bytes: total_media,
                note: Some("Final playlist media stored incrementally".into()),
            },
            StageRequirement {
                label: format!("Active worker mux scratch ({active_workers} parallel)"),
                bytes: worker_mux_scratch,
                note: Some("Temporary streams freed after each item finishes".into()),
            },
        ];
        (peak, worker_mux_scratch, st)
    } else {
        // Staging is on another volume: at most active_workers * (2 * item) lives on staging at once
        let peak = max_item
            .saturating_mul(2)
            .saturating_mul(active_workers)
            .saturating_add(MIN_MUX_OVERHEAD_BYTES);
        let st = vec![
            StageRequirement {
                label: format!("Worker staging window ({active_workers} concurrent)"),
                bytes: peak,
                note: Some("Staged on temp volume and cleared per item".into()),
            },
            StageRequirement {
                label: format!("Destination playlist total ({count} items)"),
                bytes: total_media,
                note: Some("Final volume capacity required".into()),
            },
        ];
        (peak, peak, st)
    };

    StorageEstimate {
        estimated_media_bytes: total_media,
        peak_staging_bytes,
        final_output_bytes: total_media,
        processing_overhead_bytes: overhead_bytes,
        confidence,
        same_filesystem,
        staging_volume_id,
        dest_volume_id,
        stages,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{InspectResult, VideoFormatOption};

    #[test]
    fn test_video_peak_accounts_for_split_stream_muxing_coexistence() {
        let tmp = std::env::temp_dir().join(format!("protube_est_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let settings = AppSettings {
            output_dir: tmp.to_string_lossy().to_string(),
            ..AppSettings::default()
        };
        let req = DownloadRequest {
            url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ".into(),
            title: Some("Sample".into()),
            source: InputKind::YoutubeVideo,
            media_type: DownloadMediaType::Video,
            format: "1080p".into(),
            quality: None,
            playlist_indices: vec![],
            playlist_title: None,
            playlist_items: vec![],
            delivery: DeliveryMode::SaveToPc,
            output_dir: None,
            estimated_media_bytes: None,
            size_confidence: None,
        };
        let inspect = InspectResult::Video {
            source: InputKind::YoutubeVideo,
            id: "dQw4w9WgXcQ".into(),
            url: req.url.clone(),
            title: "Sample".into(),
            channel: None,
            duration_seconds: Some(120),
            duration_text: "02:00".into(),
            thumbnail: None,
            video_formats: vec![VideoFormatOption {
                resolution: "1080p".into(),
                height: 1080,
                ext: "mp4".into(),
                approx_size_bytes: Some(500 * 1024 * 1024),
                fps: Some(60),
            }],
            audio_formats: vec![],
        };

        let est = estimate_storage_requirements(&req, Some(&inspect), &settings, &tmp, &tmp);
        assert_eq!(est.confidence, SizeConfidence::Estimated);
        assert_eq!(est.estimated_media_bytes, 500 * 1024 * 1024);
        assert!(est.peak_staging_bytes > 1000 * 1024 * 1024);
        assert!(est.same_filesystem);

        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn test_playlist_save_to_pc_vs_send_to_device_zip_coexistence() {
        let tmp = std::env::temp_dir().join(format!("protube_pl_est_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let settings = AppSettings {
            output_dir: tmp.to_string_lossy().to_string(),
            ..AppSettings::default()
        };
        let items: Vec<PlaylistItem> = (1..=6)
            .map(|i| PlaylistItem {
                index: i,
                id: format!("vid{i}"),
                title: format!("Item {i}"),
                url: format!("https://www.youtube.com/watch?v=dQw4w9WgX{i:02}"),
                duration_seconds: Some(180),
                duration_text: "03:00".into(),
                channel: None,
                thumbnail: None,
            })
            .collect();

        let save_req = DownloadRequest {
            url: "https://www.youtube.com/playlist?list=PL1234567890".into(),
            title: Some("PL".into()),
            source: InputKind::YoutubePlaylist,
            media_type: DownloadMediaType::Video,
            format: "1080p".into(),
            quality: None,
            playlist_indices: vec![],
            playlist_title: Some("PL".into()),
            playlist_items: items.clone(),
            delivery: DeliveryMode::SaveToPc,
            output_dir: None,
            estimated_media_bytes: None,
            size_confidence: None,
        };
        let mut device_req = save_req.clone();
        device_req.delivery = DeliveryMode::SendToDevice;

        let est_save = estimate_storage_requirements(&save_req, None, &settings, &tmp, &tmp);
        let est_dev = estimate_storage_requirements(&device_req, None, &settings, &tmp, &tmp);

        // SendToDevice bundles all items into a single ZIP coexisting with raw items (> SaveToPc transient)
        assert!(est_dev.peak_staging_bytes > est_save.peak_staging_bytes);
        assert_eq!(est_save.confidence, SizeConfidence::Estimated);
        std::fs::remove_dir_all(&tmp).ok();
    }
}
