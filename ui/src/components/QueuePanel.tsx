import { displayPath } from "../utils/format";
import { Download, Laptop, RotateCcw, Smartphone, X } from "lucide-react";
import { getJobDownloadUrl } from "../api/transport";
import type { JobRecord } from "../types";
import { formatBytes, sourceLabel, statusColor } from "../utils/format";

interface Props {
  jobs: JobRecord[];
  onCancel: (id: string) => void;
  onRetry?: (id: string) => void;
}

export function QueuePanel({ jobs, onCancel, onRetry }: Props) {
  if (jobs.length === 0) {
    return (
      <div className="studio-panel p-10 text-center text-zinc-400 text-sm">
        No downloads in queue yet. Paste a supported media URL to get started.
      </div>
    );
  }

  return (
    <div className="space-y-3">
      {jobs.map((job) => {
        const isActive =
          job.status === "queued" ||
          job.status === "downloading" ||
          job.status === "muxing" ||
          job.status === "packaging";

        const totalSize = job.files.reduce((acc, f) => acc + f.size_bytes, 0);
        const dlText = formatBytes(job.downloaded_bytes);
        const remText = formatBytes(job.remaining_bytes);
        const totText = formatBytes(job.total_bytes);

        return (
          <div
            key={job.id}
            className="studio-panel p-4 space-y-2.5"
          >
            <div className="flex items-start justify-between gap-3">
              <div className="min-w-0 space-y-1">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="text-[11px] font-medium px-2 py-0.5 rounded-full bg-white/10 text-zinc-200">
                    {sourceLabel(job.source)}
                  </span>
                  <span className="text-[11px] font-medium px-2 py-0.5 rounded-full bg-lilac-500/15 text-lilac-300 uppercase">
                    {job.format}
                  </span>
                  <span className="inline-flex items-center gap-1 text-[11px] px-2 py-0.5 rounded-full bg-white/10 text-zinc-300">
                    {job.delivery === "send_to_device" ? (
                      <>
                        <Smartphone className="w-3 h-3" /> This Device
                      </>
                    ) : (
                      <>
                        <Laptop className="w-3 h-3" /> Laptop
                      </>
                    )}
                  </span>
                  <span
                    className={`text-[11px] font-medium px-2 py-0.5 rounded-full border capitalize ${statusColor(
                      job.status
                    )}`}
                  >
                    {job.status}
                  </span>
                </div>
                <h3 className="text-sm font-medium text-white truncate">
                  {job.title}
                </h3>
              </div>

              <div className="flex items-center gap-2 shrink-0">
                {isActive && (
                  <button
                    type="button"
                    onClick={() => onCancel(job.id)}
                    className="inline-flex items-center gap-1 px-2.5 py-1 text-xs rounded-lg bg-rose-500/10 hover:bg-rose-500/20 text-rose-300 border border-rose-500/30 transition cursor-pointer"
                  >
                    <X className="w-3.5 h-3.5" /> Cancel
                  </button>
                )}

                {job.status === "completed" &&
                  job.source === "instagram" &&
                  job.failed_social_items &&
                  job.failed_social_items.length > 0 &&
                  onRetry && (
                    <button
                      type="button"
                      onClick={() => onRetry(job.id)}
                      className="inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-medium rounded-lg bg-amber-500/15 hover:bg-amber-500/25 text-amber-200 border border-amber-500/35 transition cursor-pointer"
                    >
                      <RotateCcw className="w-3.5 h-3.5" />
                      Retry Failed ({job.failed_social_items.length})
                    </button>
                  )}

                {job.status === "completed" &&
                  job.delivery === "send_to_device" && (
                    <a
                      href={getJobDownloadUrl(job.id)}
                      download={job.download_file_name || undefined}
                      className="inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-medium rounded-lg bg-emerald-600 hover:bg-emerald-500 text-white transition"
                    >
                      <Download className="w-3.5 h-3.5" />
                      Save File {totalSize > 0 ? `(${formatBytes(totalSize)})` : ""}
                    </a>
                  )}
              </div>
            </div>

            {/* Progress bar */}
            <div className="space-y-1.5">
              <div className="h-2 w-full rounded-full bg-zinc-900 overflow-hidden border border-white/10">
                <div
                  className={`h-full transition-all duration-200 ${
                    job.status === "failed"
                      ? "bg-rose-500"
                      : job.status === "completed"
                      ? "bg-emerald-500"
                      : "bg-gradient-to-r from-lilac-400 via-indigo-400 to-fuchsia-400"
                  }`}
                  style={{ width: `${Math.min(100, Math.max(0, job.progress_percent))}%` }}
                />
              </div>

              <div className="flex flex-wrap items-center justify-between gap-2 text-xs text-zinc-400">
                <span className="truncate">
                  {(() => {
                    const phase = job.stream_phase?.trim() || "";
                    const msg = job.message?.trim() || "";
                    if (phase && msg && !msg.startsWith(phase)) {
                      return `${phase} · ${msg}`;
                    }
                    return msg || phase;
                  })()}
                </span>
                <span className="font-mono shrink-0 text-zinc-300">
                  {job.status === "muxing" || job.status === "packaging" ? "Processing…" : `${Math.min(job.status === "completed" ? 100 : 99.9, job.progress_percent).toFixed(1)}%`}
                  {job.speed ? ` · ${job.speed}` : ""}
                  {job.eta ? ` · ETA ${job.eta}` : ""}
                </span>
              </div>

              {(dlText || remText || totText) && (
                <div className="flex flex-wrap gap-x-4 gap-y-1 text-[11px] font-mono text-zinc-400">
                  {dlText && <span>Done: <strong className="text-zinc-200">{dlText}</strong></span>}
                  {remText && <span>Remaining: <strong className="text-lilac-300">{remText}</strong></span>}
                  {totText && <span>Total: <strong className="text-zinc-200">{totText}</strong></span>}
                </div>
              )}
            </div>

            {job.status === "completed" &&
              job.delivery === "save_to_pc" &&
              job.files.length > 0 && (
                <p className="text-xs text-zinc-500 truncate">
                  Saved to: {displayPath(job.files[0].path)}
                  {job.files.length > 1 ? ` (+${job.files.length - 1} more)` : ""}
                </p>
              )}

            {job.error && (
              <p className="text-xs text-rose-400 break-words">{job.error}</p>
            )}

            {job.failed_social_items && job.failed_social_items.length > 0 && (
              <p className="text-[11px] text-amber-300/90 break-words">
                Failed items: {job.failed_social_items.map((it) => it.filename).join(", ")}
              </p>
            )}
          </div>
        );
      })}
    </div>
  );
}
