export type InputKind =
  | "youtube_video"
  | "youtube_playlist"
  | "youtube_music"
  | "instagram"
  | "twitter";

export type DownloadMediaType = "video" | "audio" | "original";
export type DeliveryMode = "save_to_pc" | "send_to_device";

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
}

export type JobStatus =
  | "queued"
  | "downloading"
  | "muxing"
  | "packaging"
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
  created_at: string;
  updated_at: string;
}

export interface AppSettings {
  output_dir: string;
  organize_by_platform: boolean;
  cookie_source: string;
  cookie_file_path: string;
  max_concurrent_jobs: number;
  default_video_quality: string;
  default_audio_format: string;
  default_audio_bitrate: string;
  embed_thumbnail: boolean;
  banner_theme?: string;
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

export interface HealthInfo {
  ok: boolean;
  app: string;
  version?: string;
  git_sha?: string;
  ytdlp_ok: boolean;
  ffmpeg_ok: boolean;
  auth_required: boolean;
  tls_enabled: boolean;
  lan_mode: boolean;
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
}

export interface ApplyUpdateResp {
  ok: boolean;
  already_current?: boolean;
  version?: string | null;
  remote_sha?: string | null;
  message: string;
}

export interface AuthStatus {
  auth_required: boolean;
  authenticated: boolean;
  csrf_token?: string | null;
  tls_enabled: boolean;
  lan_mode: boolean;
}
