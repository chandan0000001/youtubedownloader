use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputKind {
    YoutubeVideo,
    YoutubePlaylist,
    YoutubeMusic,
    Instagram,
    Twitter,
    Reddit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadMediaType {
    Video,
    Audio,
    Original,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryMode {
    #[default]
    SaveToPc,
    SendToDevice,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoFormatOption {
    pub resolution: String,
    pub height: u32,
    pub ext: String,
    pub approx_size_bytes: Option<u64>,
    pub fps: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioFormatOption {
    pub format: String,
    pub bitrate: String,
    pub label: String,
    pub approx_size_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaylistItem {
    pub index: usize,
    pub id: String,
    pub title: String,
    pub url: String,
    pub duration_seconds: Option<u64>,
    pub duration_text: String,
    pub channel: Option<String>,
    pub thumbnail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SocialMediaItem {
    pub index: usize,
    pub kind: String, // "video" | "photo" | "gif" | "audio"
    pub url: String,
    pub filename: String,
    pub thumbnail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub http_headers: Vec<(String, String)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InspectResult {
    Video {
        source: InputKind,
        id: String,
        url: String,
        title: String,
        channel: Option<String>,
        duration_seconds: Option<u64>,
        duration_text: String,
        thumbnail: Option<String>,
        video_formats: Vec<VideoFormatOption>,
        audio_formats: Vec<AudioFormatOption>,
    },
    Playlist {
        id: String,
        url: String,
        title: String,
        channel: Option<String>,
        item_count: usize,
        thumbnail: Option<String>,
        items: Vec<PlaylistItem>,
        default_video_qualities: Vec<String>,
        audio_formats: Vec<AudioFormatOption>,
    },
    Social {
        source: InputKind,
        url: String,
        title: String,
        author: Option<String>,
        thumbnail: Option<String>,
        items: Vec<SocialMediaItem>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        authentication: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadRequest {
    pub url: String,
    pub title: Option<String>,
    pub source: InputKind,
    pub media_type: DownloadMediaType,
    /// e.g. "1080p", "720p", "2160p", or "mp3", "m4a", "wav"
    pub format: String,
    /// e.g. "320", "192", "128" for audio
    pub quality: Option<String>,
    /// Selected 1-based playlist indices (empty = all when source is YoutubePlaylist)
    #[serde(default)]
    pub playlist_indices: Vec<usize>,
    /// Playlist title for subfolder naming
    pub playlist_title: Option<String>,
    /// Pre-resolved playlist items (optional optimization)
    #[serde(default)]
    pub playlist_items: Vec<PlaylistItem>,
    #[serde(default)]
    pub delivery: DeliveryMode,
    /// Optional explicit destination folder override (used in SaveToPc mode)
    pub output_dir: Option<String>,
    /// Pre-inspected media size in bytes when available (used for instant admission estimation)
    #[serde(default)]
    pub estimated_media_bytes: Option<u64>,
    #[serde(default)]
    pub size_confidence: Option<SizeConfidence>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SizeConfidence {
    Exact,
    Estimated,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IsolationTier {
    StrictOs,
    FilesystemAndProxy,
    #[default]
    ProxyCompatibility,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IsolationMode {
    #[default]
    Auto,
    Strict,
    BestEffort,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StageRequirement {
    pub label: String,
    pub bytes: u64,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageEstimate {
    pub estimated_media_bytes: u64,
    pub peak_staging_bytes: u64,
    pub final_output_bytes: u64,
    pub processing_overhead_bytes: u64,
    pub confidence: SizeConfidence,
    pub same_filesystem: bool,
    pub staging_volume_id: String,
    pub dest_volume_id: String,
    pub stages: Vec<StageRequirement>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VolumeSnapshot {
    pub volume_id: String,
    pub path: String,
    pub available_bytes: u64,
    pub total_bytes: u64,
    pub other_reserved_bytes: u64,
    pub usable_bytes: u64,
    pub min_free_reserve_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoragePreflight {
    pub ready: bool,
    pub reason: Option<String>,
    pub estimate: StorageEstimate,
    pub staging_volume: VolumeSnapshot,
    pub dest_volume: Option<VolumeSnapshot>,
    pub temp_quota_max_bytes: u64,
    pub temp_quota_used_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrepareStepStatus {
    Pending,
    InProgress,
    Done,
    Failed,
    Skipped,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrepareStep {
    pub id: String,
    pub label: String,
    pub status: PrepareStepStatus,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InspectWithStorage {
    pub inspect: InspectResult,
    pub preflight: StoragePreflight,
    pub steps: Vec<PrepareStep>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Preparing,
    Queued,
    Downloading,
    Muxing,
    Packaging,
    Publishing,
    Completed,
    Failed,
    Cancelled,
}

impl JobStatus {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}

/// Outcome of a multi-item batch download (Playlist, Instagram carousel, X post).
#[derive(Debug, Clone)]
pub struct BatchDownloadOutcome {
    pub files: Vec<std::path::PathBuf>,
    pub total_items: usize,
    pub failed_items: Vec<String>,
    pub failed_media_items: Vec<SocialMediaItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobFile {
    pub name: String,
    pub path: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobRecord {
    pub id: String,
    pub title: String,
    pub url: String,
    pub source: InputKind,
    pub media_type: DownloadMediaType,
    pub format: String,
    pub delivery: DeliveryMode,
    pub status: JobStatus,
    pub progress_percent: f32,
    pub downloaded_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    pub remaining_bytes: Option<u64>,
    pub stream_phase: Option<String>,
    pub speed: Option<String>,
    pub eta: Option<String>,
    pub item_current: Option<usize>,
    pub item_total: Option<usize>,
    pub queue_position: Option<usize>,
    pub message: Option<String>,
    pub output_dir: String,
    pub files: Vec<JobFile>,
    pub download_file_name: Option<String>,
    pub error: Option<String>,
    #[serde(default)]
    pub estimated_peak_bytes: Option<u64>,
    #[serde(default)]
    pub size_confidence: Option<SizeConfidence>,
    #[serde(default)]
    pub isolation_tier: Option<IsolationTier>,
    #[serde(default)]
    pub cleanup_verified: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed_social_items: Vec<SocialMediaItem>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobEvent {
    pub job: JobRecord,
}

fn default_organize_by_platform() -> bool {
    true
}

fn default_banner_theme() -> String {
    "winter_snow".to_string()
}

fn default_temp_max_gb() -> u32 {
    4
}

fn default_min_free_reserve_mb() -> u64 {
    256
}

fn default_unknown_size_default_mb() -> u64 {
    256
}

fn default_staging_on_dest_volume() -> bool {
    true
}

fn default_instagram_cookie_source() -> String {
    "none".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub output_dir: String,
    #[serde(default = "default_organize_by_platform")]
    pub organize_by_platform: bool,
    pub cookie_source: String, // "none" | "file" | "chrome" | "brave" | "firefox" | "chromium"
    pub cookie_file_path: String,
    #[serde(default = "default_instagram_cookie_source")]
    pub instagram_cookie_source: String, // "none" | "file" | "chrome" | "brave" | "firefox" | "chromium"
    #[serde(default)]
    pub instagram_cookie_file_path: String,
    pub max_concurrent_jobs: usize,
    pub default_video_quality: String,
    pub default_audio_format: String,
    pub default_audio_bitrate: String,
    pub embed_thumbnail: bool,
    #[serde(default = "default_banner_theme")]
    pub banner_theme: String, // "rgb_fade" | "aurora" | "classic_purple" | "monochrome"
    #[serde(default = "default_temp_max_gb")]
    pub temp_max_gb: u32,
    #[serde(default = "default_min_free_reserve_mb")]
    pub min_free_reserve_mb: u64,
    #[serde(default = "default_unknown_size_default_mb")]
    pub unknown_size_default_mb: u64,
    #[serde(default)]
    pub isolation_mode: IsolationMode,
    #[serde(default = "default_staging_on_dest_volume")]
    pub staging_on_dest_volume: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: String,
    pub title: String,
    pub url: String,
    pub source: String,
    pub format: String,
    pub delivery: String,
    pub file_paths: Vec<String>,
    pub total_size_bytes: u64,
    pub created_at: String,
}
