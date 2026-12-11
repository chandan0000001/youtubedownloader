use std::path::PathBuf;

pub fn protube_data_dir() -> PathBuf {
    if let Ok(v) = std::env::var("PROTUBE_DATA_DIR") {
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

/// Presentation only. Filesystem operations must keep using their original paths.
pub fn display_path(value: &str) -> String {
    value.replace(r"\\?\UNC\", r"\\").replace(r"\\?\", "")
}

#[cfg(test)]
mod display_tests {
    #[test]
    fn extended_paths_are_only_changed_for_display() {
        assert_eq!(
            super::display_path(r"\\?\C:\Users\a\file.mp4"),
            r"C:\Users\a\file.mp4"
        );
        assert_eq!(
            super::display_path(r"\\?\UNC\server\share\file"),
            r"\\server\share\file"
        );
        assert_eq!(super::display_path("/tmp/file"), "/tmp/file");
    }
}
