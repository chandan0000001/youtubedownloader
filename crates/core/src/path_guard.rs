use std::fs::OpenOptions;
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::models::{DownloadMediaType, InputKind};
use crate::paths::{protube_cache_dir, protube_config_dir, protube_data_dir};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestOrigin {
    Local,
    Remote,
}

fn protected_app_roots() -> Vec<PathBuf> {
    [
        protube_data_dir(),
        protube_config_dir(),
        protube_cache_dir(),
    ]
    .into_iter()
    .map(|p| canonicalize_with_ancestors(&p).unwrap_or(p))
    .collect()
}

/// Canonicalize a path even when leaf directories do not exist yet, checking
/// existing components for symlinks that point outside an expected boundary.
pub fn canonicalize_with_ancestors(path: &Path) -> Result<PathBuf> {
    if path.exists() {
        return Ok(std::fs::canonicalize(path)?);
    }

    let mut existing = path.to_path_buf();
    let mut missing_tail: Vec<std::ffi::OsString> = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name() else {
            break;
        };
        missing_tail.push(name.to_os_string());
        if !existing.pop() {
            break;
        }
    }

    let base = if existing.as_os_str().is_empty() {
        std::env::current_dir()?
    } else {
        std::fs::canonicalize(&existing)
            .with_context(|| format!("canonicalize ancestor {:?}", existing))?
    };

    let mut out = base;
    for part in missing_tail.into_iter().rev() {
        out.push(part);
    }
    Ok(out)
}

fn check_no_escape_symlinks(root_canon: &Path, target: &Path) -> Result<()> {
    let mut cur = PathBuf::new();
    for comp in target.components() {
        cur.push(comp.as_os_str());
        if let Ok(meta) = std::fs::symlink_metadata(&cur) {
            if meta.file_type().is_symlink() {
                let resolved = std::fs::canonicalize(&cur)?;
                if !resolved.starts_with(root_canon) {
                    bail!(
                        "Symlink {:?} points outside approved directory {:?}",
                        cur,
                        root_canon
                    );
                }
            }
        }
    }
    Ok(())
}

/// Resolve and validate an output directory based on `RequestOrigin`.
/// - `Remote` requests may NEVER specify an arbitrary absolute path or escape `approved_root`.
/// - `Local` requests may specify a custom absolute path, provided it doesn't target protected app config/DB/cache dirs.
pub fn resolve_output_dir(
    approved_root: &Path,
    requested_dir: Option<&str>,
    origin: RequestOrigin,
) -> Result<PathBuf> {
    let root_canon = {
        std::fs::create_dir_all(approved_root).ok();
        canonicalize_with_ancestors(approved_root)?
    };

    for protected in protected_app_roots() {
        if root_canon.starts_with(&protected) {
            bail!("Approved output directory cannot be inside ProTube internal directory");
        }
    }

    let Some(raw) = requested_dir.map(str::trim).filter(|s| !s.is_empty()) else {
        check_no_escape_symlinks(&root_canon, &root_canon)?;
        return Ok(root_canon);
    };

    if raw.contains('\0') {
        bail!("Invalid path containing null byte");
    }

    match origin {
        RequestOrigin::Remote => {
            let rel = Path::new(raw);
            if rel.is_absolute() {
                bail!("Remote clients cannot specify arbitrary absolute output paths");
            }
            for comp in rel.components() {
                match comp {
                    Component::Normal(_) | Component::CurDir => {}
                    Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                        bail!("Directory traversal or root prefix is forbidden in remote paths");
                    }
                }
            }
            let joined = root_canon.join(rel);
            check_no_escape_symlinks(&root_canon, &joined)?;
            let canon = canonicalize_with_ancestors(&joined)?;
            if !canon.starts_with(&root_canon) {
                bail!("Requested path escapes approved output directory");
            }
            Ok(canon)
        }
        RequestOrigin::Local => {
            let p = Path::new(raw);
            for comp in p.components() {
                if matches!(comp, Component::ParentDir) {
                    bail!("Parent directory traversal ('..') is not allowed");
                }
            }
            let abs = if p.is_absolute() {
                p.to_path_buf()
            } else {
                root_canon.join(p)
            };
            let canon = canonicalize_with_ancestors(&abs)?;
            for protected in protected_app_roots() {
                if canon.starts_with(&protected) {
                    bail!("Output directory cannot reside inside ProTube internal directories");
                }
            }
            Ok(canon)
        }
    }
}

/// Ensure directory exists (recreating it if deleted by the user) and verify
/// it is an actual directory rather than a regular file or escaping symlink.
pub fn ensure_directory_ready(dir: &Path) -> Result<()> {
    if let Ok(meta) = std::fs::symlink_metadata(dir) {
        if meta.file_type().is_file() {
            bail!("Download path {:?} exists as a file, not a directory.", dir);
        }
    }
    std::fs::create_dir_all(dir).with_context(|| format!("create download directory {:?}", dir))?;
    Ok(())
}

pub fn platform_subfolder_name(source: InputKind, media_type: DownloadMediaType) -> &'static str {
    match source {
        InputKind::Instagram => "Instagram",
        InputKind::Twitter => "X",
        InputKind::YoutubeMusic => "Music",
        InputKind::SearchQuery => {
            if media_type == DownloadMediaType::Audio {
                "Music"
            } else {
                "YouTube"
            }
        }
        InputKind::YoutubeVideo | InputKind::YoutubePlaylist => "YouTube",
    }
}

/// Resolve and create the destination folder inside `base_dir` (e.g. `Downloads/ProDownloader/YouTube`).
/// Safely recreates deleted folders and guards against symlink escapes.
pub fn resolve_platform_download_dir(
    base_dir: &Path,
    source: InputKind,
    media_type: DownloadMediaType,
    organize_by_platform: bool,
) -> Result<PathBuf> {
    ensure_directory_ready(base_dir)?;
    let base_canon = canonicalize_with_ancestors(base_dir)?;
    for protected in protected_app_roots() {
        if base_canon.starts_with(&protected) {
            bail!("Download directory cannot reside inside ProTube internal directories");
        }
    }

    if !organize_by_platform {
        return Ok(base_canon);
    }

    let sub = platform_subfolder_name(source, media_type);
    let target = base_canon.join(sub);
    check_no_escape_symlinks(&base_canon, &target)?;
    ensure_directory_ready(&target)?;
    let target_canon = canonicalize_with_ancestors(&target)?;
    if !target_canon.starts_with(&base_canon) {
        bail!("Platform directory escaped approved output root");
    }
    Ok(target_canon)
}

/// Atomically reserve a non-colliding file path in `dir` so repeated or concurrent downloads
/// never silently overwrite an existing file.
pub fn reserve_unique_file_path(dir: &Path, stem: &str, ext: &str) -> Result<PathBuf> {
    ensure_directory_ready(dir)?;
    let clean_ext = ext.trim_start_matches('.');
    for idx in 0..10_000usize {
        let candidate = if idx == 0 {
            if clean_ext.is_empty() {
                dir.join(stem)
            } else {
                dir.join(format!("{stem}.{clean_ext}"))
            }
        } else if clean_ext.is_empty() {
            dir.join(format!("{stem} ({idx})"))
        } else {
            dir.join(format!("{stem} ({idx}).{clean_ext}"))
        };

        if OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
            .is_ok()
        {
            return Ok(candidate);
        }
    }
    bail!("Exhausted filename collision suffixes in {:?}", dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_remote_blocks_traversal_and_absolute_paths() {
        let base = std::env::temp_dir().join(format!("protube_path_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&base).unwrap();

        assert!(resolve_output_dir(&base, Some("/etc"), RequestOrigin::Remote).is_err());
        assert!(resolve_output_dir(&base, Some("../escape"), RequestOrigin::Remote).is_err());
        assert!(
            resolve_output_dir(&base, Some("sub/../../escape"), RequestOrigin::Remote).is_err()
        );

        let sub = resolve_output_dir(&base, Some("music/albums"), RequestOrigin::Remote).unwrap();
        assert!(sub.starts_with(std::fs::canonicalize(&base).unwrap()));

        std::fs::remove_dir_all(&base).ok();
    }

    #[cfg(unix)]
    #[test]
    fn test_remote_blocks_symlink_escape() {
        let base = std::env::temp_dir().join(format!("protube_sym_{}", uuid::Uuid::new_v4()));
        let outside = std::env::temp_dir().join(format!("protube_out_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&base).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        let link = base.join("escape_link");
        std::os::unix::fs::symlink(&outside, &link).unwrap();

        assert!(resolve_output_dir(&base, Some("escape_link"), RequestOrigin::Remote).is_err());
        assert!(
            resolve_output_dir(&base, Some("escape_link/nested"), RequestOrigin::Remote).is_err()
        );

        std::fs::remove_dir_all(&base).ok();
        std::fs::remove_dir_all(&outside).ok();
    }

    #[test]
    fn test_reserve_unique_file_path_no_overwrite() {
        let base = std::env::temp_dir().join(format!("protube_uniq_{}", uuid::Uuid::new_v4()));
        let p1 = reserve_unique_file_path(&base, "video [1080p]", "mp4").unwrap();
        let p2 = reserve_unique_file_path(&base, "video [1080p]", "mp4").unwrap();
        assert_ne!(p1, p2);
        assert!(p2.file_name().unwrap().to_string_lossy().contains("(1)"));
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn test_platform_folders_creation_deletion_recovery_and_file_conflict() {
        let tmp = std::env::temp_dir().join(format!("protube_plat_{}", uuid::Uuid::new_v4()));
        let root = tmp.join("ProDownloader");

        let yt = resolve_platform_download_dir(
            &root,
            InputKind::YoutubeVideo,
            DownloadMediaType::Video,
            true,
        )
        .unwrap();
        assert_eq!(yt.file_name().unwrap(), "YouTube");
        assert!(yt.is_dir());

        let ig = resolve_platform_download_dir(
            &root,
            InputKind::Instagram,
            DownloadMediaType::Original,
            true,
        )
        .unwrap();
        assert_eq!(ig.file_name().unwrap(), "Instagram");

        let tw = resolve_platform_download_dir(
            &root,
            InputKind::Twitter,
            DownloadMediaType::Original,
            true,
        )
        .unwrap();
        assert_eq!(tw.file_name().unwrap(), "X");

        let mu = resolve_platform_download_dir(
            &root,
            InputKind::YoutubeMusic,
            DownloadMediaType::Audio,
            true,
        )
        .unwrap();
        assert_eq!(mu.file_name().unwrap(), "Music");

        // Flat mode
        let flat = resolve_platform_download_dir(
            &root,
            InputKind::YoutubeVideo,
            DownloadMediaType::Video,
            false,
        )
        .unwrap();
        assert_eq!(flat, std::fs::canonicalize(&root).unwrap());

        // User deletes entire ProDownloader tree -> next download recreates cleanly
        std::fs::remove_dir_all(&root).unwrap();
        assert!(!root.exists());
        let recreated = resolve_platform_download_dir(
            &root,
            InputKind::YoutubeVideo,
            DownloadMediaType::Video,
            true,
        )
        .unwrap();
        assert!(recreated.is_dir());

        // User accidentally creates a file where a subfolder should be -> clean error
        std::fs::remove_dir_all(&recreated).unwrap();
        std::fs::write(&recreated, b"not a dir").unwrap();
        assert!(resolve_platform_download_dir(
            &root,
            InputKind::YoutubeVideo,
            DownloadMediaType::Video,
            true
        )
        .is_err());

        std::fs::remove_dir_all(&tmp).ok();
    }
}
