import { useMemo, useState } from "react";
import { CheckSquare, Download, Film, ListVideo, Music, Square } from "lucide-react";
import type {
  AudioFormatOption,
  DeliveryMode,
  DownloadMediaType,
  PlaylistItem,
} from "../types";

interface Props {
  title: string;
  channel?: string | null;
  thumbnail?: string | null;
  url: string;
  items: PlaylistItem[];
  defaultVideoQualities: string[];
  audioFormats: AudioFormatOption[];
  delivery: DeliveryMode;
  onEnqueue: (params: {
    mediaType: DownloadMediaType;
    format: string;
    quality?: string;
    indices: number[];
    items: PlaylistItem[];
  }) => void;
}

export function PlaylistPanel({
  title,
  channel,
  thumbnail,
  items,
  defaultVideoQualities,
  audioFormats,
  delivery,
  onEnqueue,
}: Props) {
  const [selected, setSelected] = useState<Set<number>>(
    () => new Set(items.map((i) => i.index))
  );
  const [rangeText, setRangeText] = useState("");
  const [mode, setMode] = useState<"video" | "audio">("video");
  const [videoQuality, setVideoQuality] = useState(
    defaultVideoQualities.includes("1080p")
      ? "1080p"
      : defaultVideoQualities[0] || "720p"
  );
  const [audioKey, setAudioKey] = useState(
    audioFormats[0] ? `${audioFormats[0].format}:${audioFormats[0].bitrate}` : "mp3:320"
  );

  const selectedList = useMemo(
    () => items.filter((i) => selected.has(i.index)),
    [items, selected]
  );

  const toggleIndex = (idx: number) => {
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(idx)) next.delete(idx);
      else next.add(idx);
      return next;
    });
  };

  const applyRange = () => {
    const raw = rangeText.trim().toLowerCase();
    if (!raw || raw === "all") {
      setSelected(new Set(items.map((i) => i.index)));
      return;
    }
    const next = new Set<number>();
    const validSet = new Set(items.map((i) => i.index));
    for (const part of raw.split(",")) {
      const p = part.trim();
      if (!p) continue;
      if (p.includes("-")) {
        const [a, b] = p.split("-").map((x) => parseInt(x.trim(), 10));
        if (!Number.isNaN(a) && !Number.isNaN(b) && a <= b) {
          for (let i = a; i <= b; i++) {
            if (validSet.has(i)) next.add(i);
          }
        }
      } else {
        const n = parseInt(p, 10);
        if (!Number.isNaN(n) && validSet.has(n)) next.add(n);
      }
    }
    if (next.size > 0) setSelected(next);
  };

  const handleStart = () => {
    if (selectedList.length === 0) return;
    if (mode === "video") {
      onEnqueue({
        mediaType: "video",
        format: videoQuality,
        indices: selectedList.map((i) => i.index),
        items,
      });
    } else {
      const [fmt, bitrate] = audioKey.split(":");
      onEnqueue({
        mediaType: "audio",
        format: fmt || "mp3",
        quality: bitrate || "320",
        indices: selectedList.map((i) => i.index),
        items,
      });
    }
  };

  return (
    <div className="rounded-2xl border border-white/10 bg-black/80 backdrop-blur-md p-4 sm:p-5 space-y-4">
      <div className="flex flex-col sm:flex-row gap-4">
        {thumbnail && (
          <img
            src={thumbnail}
            alt={title}
            className="w-full sm:w-44 h-28 object-cover rounded-xl border border-slate-800 shrink-0"
          />
        )}
        <div className="flex-1 min-w-0 space-y-1.5">
          <div className="inline-flex items-center gap-1.5 px-2.5 py-0.5 rounded-full text-xs font-medium bg-indigo-500/15 text-indigo-300 border border-indigo-500/30">
            <ListVideo className="w-3.5 h-3.5" />
            Playlist · {items.length} videos
          </div>
          <h2 className="text-lg font-semibold text-white truncate">{title}</h2>
          {channel && <p className="text-sm text-slate-400">{channel}</p>}
          <p className="text-xs text-slate-400">
            {delivery === "save_to_pc"
              ? "Saves numbered files into Downloads/<Playlist Name>/"
              : "Packages selected items into a single ZIP for this device"}
          </p>
        </div>
      </div>

      {/* Controls Bar */}
      <div className="flex flex-wrap items-center justify-between gap-3 pt-2 border-t border-slate-800">
        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            onClick={() => setSelected(new Set(items.map((i) => i.index)))}
            className="px-2.5 py-1.5 text-xs rounded-lg bg-slate-800 hover:bg-slate-700 text-slate-200 transition"
          >
            Select All
          </button>
          <button
            type="button"
            onClick={() => setSelected(new Set())}
            className="px-2.5 py-1.5 text-xs rounded-lg bg-slate-800 hover:bg-slate-700 text-slate-300 transition"
          >
            Clear
          </button>
          <div className="flex items-center gap-1">
            <input
              type="text"
              value={rangeText}
              onChange={(e) => setRangeText(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && applyRange()}
              placeholder="Range e.g. 1-5,8"
              className="w-32 px-2.5 py-1 text-xs rounded-lg bg-slate-950 border border-slate-700 text-slate-200 placeholder-slate-500 focus:outline-none focus:border-indigo-500"
            />
            <button
              type="button"
              onClick={applyRange}
              className="px-2.5 py-1 text-xs rounded-lg bg-slate-800 hover:bg-slate-700 text-indigo-300 transition"
            >
              Apply
            </button>
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <div className="inline-flex rounded-lg bg-slate-950 p-0.5 border border-slate-800">
            <button
              type="button"
              onClick={() => setMode("video")}
              className={`inline-flex items-center gap-1 px-2.5 py-1 text-xs rounded-md transition ${
                mode === "video"
                  ? "bg-indigo-600 text-white"
                  : "text-slate-400 hover:text-slate-200"
              }`}
            >
              <Film className="w-3.5 h-3.5" /> Video
            </button>
            <button
              type="button"
              onClick={() => setMode("audio")}
              className={`inline-flex items-center gap-1 px-2.5 py-1 text-xs rounded-md transition ${
                mode === "audio"
                  ? "bg-indigo-600 text-white"
                  : "text-slate-400 hover:text-slate-200"
              }`}
            >
              <Music className="w-3.5 h-3.5" /> Audio
            </button>
          </div>

          {mode === "video" ? (
            <select
              value={videoQuality}
              onChange={(e) => setVideoQuality(e.target.value)}
              className="px-2.5 py-1.5 text-xs rounded-lg bg-slate-950 border border-slate-700 text-slate-200 focus:outline-none focus:border-indigo-500"
            >
              {defaultVideoQualities.map((q) => (
                <option key={q} value={q}>
                  {q} MP4
                </option>
              ))}
            </select>
          ) : (
            <select
              value={audioKey}
              onChange={(e) => setAudioKey(e.target.value)}
              className="px-2.5 py-1.5 text-xs rounded-lg bg-slate-950 border border-slate-700 text-slate-200 focus:outline-none focus:border-indigo-500"
            >
              {audioFormats.map((a) => (
                <option key={`${a.format}:${a.bitrate}`} value={`${a.format}:${a.bitrate}`}>
                  {a.label}
                </option>
              ))}
            </select>
          )}

          <button
            type="button"
            disabled={selectedList.length === 0}
            onClick={handleStart}
            className="inline-flex items-center gap-1.5 px-3.5 py-1.5 text-xs font-medium rounded-lg bg-indigo-600 hover:bg-indigo-500 disabled:opacity-40 text-white transition cursor-pointer"
          >
            <Download className="w-3.5 h-3.5" />
            Download {selectedList.length} Selected
          </button>
        </div>
      </div>

      {/* Items List */}
      <div className="max-h-80 overflow-y-auto divide-y divide-slate-800/70 rounded-xl border border-slate-800 bg-slate-950/60">
        {items.map((item) => {
          const checked = selected.has(item.index);
          return (
            <button
              key={`${item.index}-${item.id}`}
              type="button"
              onClick={() => toggleIndex(item.index)}
              className="w-full flex items-center gap-3 px-3 py-2.5 text-left hover:bg-slate-900/70 transition"
            >
              {checked ? (
                <CheckSquare className="w-4 h-4 text-indigo-400 shrink-0" />
              ) : (
                <Square className="w-4 h-4 text-slate-600 shrink-0" />
              )}
              <span className="text-xs font-mono text-slate-500 w-7 shrink-0">
                {String(item.index).padStart(2, "0")}
              </span>
              {item.thumbnail && (
                <img
                  src={item.thumbnail}
                  alt=""
                  className="w-14 h-8 object-cover rounded border border-slate-800 shrink-0"
                />
              )}
              <div className="flex-1 min-w-0">
                <p className="text-sm text-slate-200 truncate">{item.title}</p>
                {item.channel && (
                  <p className="text-xs text-slate-500 truncate">{item.channel}</p>
                )}
              </div>
              <span className="text-xs font-mono text-slate-400 shrink-0">
                {item.duration_text}
              </span>
            </button>
          );
        })}
      </div>
    </div>
  );
}
