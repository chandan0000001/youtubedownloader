export type InputKind =
  | "youtube_video"
  | "youtube_playlist"
  | "youtube_music"
  | "instagram"
  | "twitter"
  | "reddit";

export type DownloadMediaType = "video" | "audio" | "original";
export type DeliveryMode = "save_to_pc" | "send_to_device";
export type SizeConfidence = "exact" | "estimated" | "unknown";
export type IsolationMode = "auto" | "strict" | "best_effort";
export type IsolationTier =
  | "strict_os"
  | "filesystem_and_proxy"
  | "proxy_compatibility"
  | "unavailable";

export interface StageRequirement {
  label: string;
  bytes: number;
  note?: string | null;
}

export interface StorageEstimate {
  estimated_media_bytes: number;
  peak_staging_bytes: number;
  final_output_bytes: number;
  processing_overhead_bytes: number;
  confidence: SizeConfidence;
  same_filesystem: boolean;
  staging_volume_id: string;
  dest_volume_id: string;
  stages: StageRequirement[];
}

export interface VolumeSnapshot {
  volume_id: string;
  path: string;
  available_bytes: number;
  total_bytes: number;
  other_reserved_bytes: number;
  usable_bytes: number;
  min_free_reserve_bytes: number;
}

export interface StoragePreflight {
  ready: boolean;
  reason?: string | null;
  estimate: StorageEstimate;
  staging_volume: VolumeSnapshot;
  dest_volume?: VolumeSnapshot | null;
  temp_quota_max_bytes: number;
  temp_quota_used_bytes: number;
}

export interface PrepareStep {
  id: string;
  label: string;
  status: "pending" | "in_progress" | "done" | "failed" | "skipped";
  detail?: string | null;
}

export interface InspectWithStorage {
  inspect: InspectResult;
  preflight: StoragePreflight;
  steps: PrepareStep[];
}

export interface DiagnosticsInfo {
  instance_id: string;
  isolation_mode: IsolationMode;
  temp_quota_max_bytes: number;
  min_free_reserve_bytes: number;
  sandbox: {
    platform: string;
    landlock_abi?: number | null;
    user_netns_supported: boolean;
    windows_job_objects_supported: boolean;
    hard_os_net_isolation_for_downloads: IsolationTier;
    hard_os_isolation_for_local_media_tools: IsolationTier;
    limitations: string[];
  };
  quota: {
    fs_type: string;
    native_project_quota_detected: boolean;
    enforcement_mode: string;
    note: string;
  };
  active_reservations: Array<{
    job_id: string;
    instance_id: string;
    state: string;
    reserved_peak_bytes: number;
    materialized_bytes: number;
  }>;
}

export interface VideoFormatOption {
  resolution: string;
  height: number;
  ext: string;
  approx_size_bytes?: number | null;
  fps?: number | null;
}

export interface AudioFormatOption {
  format: string;
  bitrate: string;
  label: string;
  approx_size_bytes?: number | null;
}

export interface PlaylistItem {
  index: number;
  id: string;
  title: string;
  url: string;
  duration_seconds?: number | null;
  duration_text: string;
  channel?: string | null;
  thumbnail?: string | null;
}

export interface SocialMediaItem {
  index: number;
  kind: string;
  url: string;
  filename: string;
  thumbnail?: string | null;
  estimated_bytes?: number | null;
}

export type InspectResult =
  | {
      kind: "video";
      source: InputKind;
      id: string;
      url: string;
      title: string;
      channel?: string | null;
      duration_seconds?: number | null;
      duration_text: string;
      thumbnail?: string | null;
      video_formats: VideoFormatOption[];
      audio_formats: AudioFormatOption[];
    }
  | {
      kind: "playlist";
      id: string;
      url: string;
      title: string;
      channel?: string | null;
      item_count: number;
      thumbnail?: string | null;
      items: PlaylistItem[];
      default_video_qualities: string[];
      audio_formats: AudioFormatOption[];
    }
  | {
      kind: "social";
      source: InputKind;
      url: string;
      title: string;
      author?: string | null;
      thumbnail?: string | null;
      items: SocialMediaItem[];
      authentication?: string | null;
    };

export interface DownloadRequest {
  url: string;
  title?: string;
  source: InputKind;
  media_type: DownloadMediaType;
  format: string;
  quality?: string;
  playlist_indices?: number[];
  playlist_title?: string;
  playlist_items?: PlaylistItem[];
  delivery: DeliveryMode;
  output_dir?: string;
  estimated_media_bytes?: number | null;
  size_confidence?: SizeConfidence | null;
}

export type JobStatus =
  | "preparing"
  | "queued"
  | "downloading"
  | "muxing"
  | "packaging"
  | "publishing"
  | "completed"
  | "failed"
  | "cancelled";

export interface JobFile {
  name: string;
  path: string;
  size_bytes: number;
}

export interface JobRecord {
  id: string;
  title: string;
  url: string;
  source: InputKind;
  media_type: DownloadMediaType;
  format: string;
  delivery: DeliveryMode;
  status: JobStatus;
  progress_percent: number;
  downloaded_bytes?: number | null;
  total_bytes?: number | null;
  remaining_bytes?: number | null;
  stream_phase?: string | null;
  speed?: string | null;
  eta?: string | null;
  item_current?: number | null;
  item_total?: number | null;
  queue_position?: number | null;
  message?: string | null;
  output_dir: string;
  files: JobFile[];
  download_file_name?: string | null;
  error?: string | null;
  estimated_peak_bytes?: number | null;
  size_confidence?: SizeConfidence | null;
  isolation_tier?: IsolationTier | null;
  cleanup_verified?: boolean | null;
  failed_social_items?: SocialMediaItem[];
  created_at: string;
  updated_at: string;
}

export interface AppSettings {
  output_dir: string;
  organize_by_platform: boolean;
  cookie_source: string;
  cookie_file_path: string;
  instagram_cookie_source?: string;
  instagram_cookie_file_path?: string;
  max_concurrent_jobs: number;
  default_video_quality: string;
  default_audio_format: string;
  default_audio_bitrate: string;
  embed_thumbnail: boolean;
  banner_theme?: string;
  temp_max_gb?: number;
  min_free_reserve_mb?: number;
  unknown_size_default_mb?: number;
  isolation_mode?: IsolationMode;
  staging_on_dest_volume?: boolean;
}

export interface HistoryEntry {
  id: string;
  title: string;
  url: string;
  source: string;
  format: string;
  delivery: string;
  file_paths: string[];
  total_size_bytes: number;
  created_at: string;
}

export type DependencyState =
  | "installed"
  | "missing"
  | "incompatible"
  | "inaccessible"
  | "unverified";

export interface DependencyItem {
  name: string;
  ready: boolean;
  state: DependencyState;
  required: boolean;
  minimum_version: string;
  installed_version?: string | null;
  executable_path?: string | null;
  detail: string;
  feature: string;
}

export interface DependencyPlatform {
  os: string;
  arch: string;
  distro_id?: string | null;
  distro_pretty?: string | null;
  package_manager?: string | null;
  prebuilt_binary_supported: boolean;
  platform_note?: string | null;
}

export interface DependencyReport {
  platform: DependencyPlatform;
  dependencies: DependencyItem[];
  all_ready: boolean;
  setup_plan: {
    missing_or_incompatible: string[];
    manual_steps: string[];
    warnings: string[];
    can_auto_install: boolean;
  };
  setup_lock_active: boolean;
  fingerprint: string;
}

export interface HealthInfo {
  dependencies?: DependencyItem[];
  ok: boolean;
  app: string;
  version?: string;
  git_sha?: string;
  port?: number | null;
  ytdlp_ok: boolean;
  ffmpeg_ok: boolean;
  auth_required: boolean;
  tls_enabled: boolean;
  lan_mode: boolean;
  restart_required?: boolean;
  installed_version?: string | null;
}

export interface UpdateCheckInfo {
  current_version: string;
  current_sha: string;
  available_version?: string | null;
  remote_sha?: string | null;
  commit_message?: string | null;
  release_tag?: string | null;
  release_notes: string[];
  update_available: boolean;
  skipped: boolean;
  offline: boolean;
  rate_limited: boolean;
  status_message?: string | null;
  binary_url?: string | null;
  sha256sums_url?: string | null;
  manifest_url?: string | null;
  expected_sha256?: string | null;
  expected_size_bytes?: number | null;
  can_self_update: boolean;
  manual_instructions: string[];
  from_cache?: boolean;
  last_checked_at?: string | null;
}

export interface ApplyUpdateResp {
  restart_required?: boolean;
  ok: boolean;
  already_current?: boolean;
  version?: string | null;
  remote_sha?: string | null;
  message: string;
}

export interface InstagramAuthStatus {
  configured: boolean;
  source: string;
  cookie_count?: number | null;
  lan_restricted: boolean;
}

export interface AuthStatus {
  auth_required: boolean;
  authenticated: boolean;
  csrf_token?: string | null;
  tls_enabled: boolean;
  lan_mode: boolean;
}
