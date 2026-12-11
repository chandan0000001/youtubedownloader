import type { InputKind, JobStatus } from "../types";

export function formatBytes(bytes?: number | null): string {
  if (!bytes || bytes <= 0) return "";
  const units = ["B", "KB", "MB", "GB"];
  let val = bytes;
  let idx = 0;
  while (val >= 1024 && idx < units.length - 1) {
    val /= 1024;
    idx++;
  }
  return `${val.toFixed(val >= 100 || idx === 0 ? 0 : 1)} ${units[idx]}`;
}

export function sourceLabel(source: InputKind | string): string {
  switch (source) {
    case "youtube_video":
      return "YouTube";
    case "youtube_playlist":
      return "Playlist";
    case "youtube_music":
      return "YT Music";
    case "instagram":
      return "Instagram";
    case "twitter":
      return "X / Twitter";
    default:
      return String(source);
  }
}

export function statusColor(status: JobStatus): string {
  switch (status) {
    case "completed":
      return "text-emerald-400 bg-emerald-500/10 border-emerald-500/30";
    case "failed":
      return "text-rose-400 bg-rose-500/10 border-rose-500/30";
    case "cancelled":
      return "text-slate-400 bg-slate-500/10 border-slate-500/30";
    case "preparing":
    case "downloading":
    case "muxing":
    case "packaging":
    case "publishing":
      return "text-indigo-300 bg-indigo-500/10 border-indigo-500/30";
    default:
      return "text-amber-300 bg-amber-500/10 border-amber-500/30";
  }
}

export function confidenceLabel(c?: string | null): string {
  switch (c) {
    case "exact":
      return "Exact";
    case "estimated":
      return "Estimated";
    default:
      return "Conservative (Unknown)";
  }
}

export function displayPath(value: string): string {
  return value.split("\\\\?\\UNC\\").join("\\\\").split("\\\\?\\").join("");
}
