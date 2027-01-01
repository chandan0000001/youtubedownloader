import { Trash2 } from "lucide-react";
import { HistoryEntry } from "../types";

interface HistoryPanelProps {
  history: HistoryEntry[];
  sourceLabel: (source: HistoryEntry["source"]) => string;
  formatBytes: (bytes?: number) => string;
  onClearHistory: () => void;
}

export function HistoryPanel({
  history,
  sourceLabel,
  formatBytes,
  onClearHistory,
}: HistoryPanelProps) {
  return (
    <div className="studio-panel p-4 space-y-3">
      <div className="flex items-center justify-between">
        <h2 className="text-sm font-semibold text-white">
          {history.length} completed
        </h2>
        {history.length > 0 && (
          <button
            type="button"
            onClick={onClearHistory}
            className="inline-flex items-center gap-1 text-xs text-rose-400 hover:text-rose-300 cursor-pointer"
          >
            <Trash2 className="w-3.5 h-3.5" /> Clear History
          </button>
        )}
      </div>

      {history.length === 0 ? (
        <p className="text-sm text-zinc-400 py-8 text-center">
          No completed downloads recorded yet.
        </p>
      ) : (
        <div className="divide-y divide-white/10">
          {history.map((h) => (
            <div
              key={h.id}
              className="py-2.5 flex items-center justify-between gap-3"
            >
              <div className="min-w-0">
                <p className="text-sm text-zinc-200 truncate">{h.title}</p>
                <p className="text-xs text-zinc-500 truncate">
                  {sourceLabel(h.source)} · {h.format.toUpperCase()} ·{" "}
                  {formatBytes(h.total_size_bytes) || "saved"}
                </p>
              </div>
              <span className="text-[11px] text-zinc-500 shrink-0">
                {new Date(h.created_at).toLocaleDateString()}
              </span>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
