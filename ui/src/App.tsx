import { useEffect, useMemo, useState } from "react";
import {
  AlertTriangle,
  ClipboardPaste,
  Download,
  Film,
  History,
  Laptop,
  ListChecks,
  Lock,
  LogOut,
  Music,
  Search,
  Settings as SettingsIcon,
  ShieldCheck,
  Smartphone,
  Sparkles,
  Trash2,
} from "lucide-react";
import {
  cancelJob,
  clearHistory,
  enqueueJob,
  getAuthStatus,
  getHealth,
  getHistory,
  getSettings,
  inspectInput,
  listJobs,
  logoutSession,
  pairDevice,
  saveSettings,
  subscribeJobEvents,
  UnauthorizedError,
} from "./api/transport";
import { AsciiCanvas, type AsciiScene } from "./components/AsciiCanvas";
import { PlaylistPanel } from "./components/PlaylistPanel";
import { ProTubeLogo } from "./components/ProTubeLogo";
import { QueuePanel } from "./components/QueuePanel";
import { SettingsPanel } from "./components/SettingsPanel";
import type {
  AppSettings,
  AuthStatus,
  DeliveryMode,
  HealthInfo,
  HistoryEntry,
  InspectResult,
  JobRecord,
} from "./types";
import { formatBytes, sourceLabel } from "./utils/format";

type TabKey = "download" | "queue" | "history" | "settings";

const SCENES: { id: AsciiScene; label: string }[] = [
  { id: "medusa", label: "Medusa" },
  { id: "protube", label: "ProTube" },
  { id: "butterfly", label: "Butterfly" },
  { id: "rocket", label: "Rocket" },
];

export default function App() {
  const [tab, setTab] = useState<TabKey>("download");
  const [scene, setScene] = useState<AsciiScene>("medusa");
  const [health, setHealth] = useState<HealthInfo | null>(null);
  const [authStatus, setAuthStatus] = useState<AuthStatus | null>(null);
  const [pairingLocked, setPairingLocked] = useState(false);
  const [pairingCodeInput, setPairingCodeInput] = useState("");
  const [pairingError, setPairingError] = useState("");
  const [pairingBusy, setPairingBusy] = useState(false);

  const [query, setQuery] = useState("");
  const [forcePlaylist, setForcePlaylist] = useState(false);
  const [delivery, setDelivery] = useState<DeliveryMode>("save_to_pc");
  const [inspecting, setInspecting] = useState(false);
  const [inspectError, setInspectError] = useState("");
  const [result, setResult] = useState<InspectResult | null>(null);
  const [mediaTab, setMediaTab] = useState<"video" | "audio">("video");

  const [jobs, setJobs] = useState<JobRecord[]>([]);
  const [history, setHistory] = useState<HistoryEntry[]>([]);
  const [settings, setSettings] = useState<AppSettings | null>(null);

  const activeJobs = useMemo(
    () =>
      jobs.filter((j) =>
        ["queued", "downloading", "muxing", "packaging"].includes(j.status)
      ),
    [jobs]
  );

  const primaryActive = activeJobs[0];

  const loadProtectedData = async () => {
    try {
      const [j, s, h] = await Promise.all([
        listJobs(),
        getSettings(),
        getHistory(),
      ]);
      setJobs(j);
      setSettings(s);
      setHistory(h);
      setPairingLocked(false);
    } catch (err) {
      if (err instanceof UnauthorizedError) {
        setPairingLocked(true);
      }
    }
  };

  useEffect(() => {
    Promise.all([getHealth(), getAuthStatus()])
      .then(([h, st]) => {
        setHealth(h);
        setAuthStatus(st);
        if (st.auth_required && !st.authenticated) {
          setPairingLocked(true);
        } else {
          loadProtectedData();
        }
      })
      .catch(() => {
        loadProtectedData();
      });
  }, []);

  useEffect(() => {
    if (pairingLocked) return;
    const unsub = subscribeJobEvents(
      (job) => {
        setJobs((prev) => {
          const idx = prev.findIndex((x) => x.id === job.id);
          if (idx === -1) return [job, ...prev];
          const copy = [...prev];
          copy[idx] = job;
          return copy;
        });

        if (job.status === "completed") {
          getHistory().then(setHistory).catch(() => {});
        }
      },
      () => setPairingLocked(true)
    );
    return unsub;
  }, [pairingLocked]);

  const handlePair = async (e: React.FormEvent) => {
    e.preventDefault();
    setPairingError("");
    setPairingBusy(true);
    try {
      await pairDevice(pairingCodeInput.trim());
      const st = await getAuthStatus();
      setAuthStatus(st);
      setPairingCodeInput("");
      await loadProtectedData();
    } catch (err) {
      setPairingError(
        err instanceof Error
          ? err.message
          : "Invalid pairing code. Check the ProTube host terminal."
      );
    } finally {
      setPairingBusy(false);
    }
  };

  const handleLogout = async () => {
    await logoutSession().catch(() => {});
    const st = await getAuthStatus().catch(() => null);
    setAuthStatus(st);
    setPairingLocked(true);
  };

  const handleInspect = async (e?: React.FormEvent, overrideText?: string) => {
    e?.preventDefault();
    const text = (overrideText ?? query).trim();
    if (!text) return;
    setInspecting(true);
    setInspectError("");
    try {
      const res = await inspectInput(text, forcePlaylist);
      setResult(res);
      if (res.kind === "video") {
        setMediaTab(res.source === "youtube_music" ? "audio" : "video");
      }
    } catch (err) {
      if (err instanceof UnauthorizedError) {
        setPairingLocked(true);
      } else {
        setInspectError(err instanceof Error ? err.message : String(err));
      }
    } finally {
      setInspecting(false);
    }
  };

  const handlePaste = async () => {
    try {
      const text = await navigator.clipboard.readText();
      if (text) {
        setQuery(text);
        handleInspect(undefined, text);
      }
    } catch {
      // Clipboard API may require permission in browser
    }
  };

  const queueAndSwitch = async (req: Parameters<typeof enqueueJob>[0]) => {
    try {
      const job = await enqueueJob(req);
      setJobs((prev) => [job, ...prev.filter((x) => x.id !== job.id)]);
      setTab("queue");
    } catch (err) {
      if (err instanceof UnauthorizedError) {
        setPairingLocked(true);
      } else {
        setInspectError(err instanceof Error ? err.message : String(err));
      }
    }
  };

  if (pairingLocked) {
    return (
      <div className="min-h-screen flex items-center justify-center p-4 bg-black">
        <form
          onSubmit={handlePair}
          className="w-full max-w-sm rounded-2xl border border-white/15 bg-black p-6 space-y-4 shadow-[0_0_40px_rgba(56,189,248,0.12)]"
        >
          <div className="flex items-center gap-2.5 text-cyan-400">
            <Lock className="w-5 h-5" />
            <h1 className="text-lg font-semibold text-white">
              ProTube Device Pairing
            </h1>
          </div>
          <p className="text-xs text-zinc-400">
            Enter the short-lived pairing code printed in your ProTube host terminal to start an encrypted session.
          </p>
          <input
            type="text"
            value={pairingCodeInput}
            onChange={(e) => setPairingCodeInput(e.target.value.toUpperCase())}
            placeholder="8-character pairing code"
            autoFocus
            className="w-full px-3.5 py-2.5 rounded-xl bg-zinc-950 border border-white/15 font-mono tracking-widest text-white focus:outline-none focus:border-cyan-500"
          />
          {pairingError && (
            <p className="text-xs text-rose-400">{pairingError}</p>
          )}
          <button
            type="submit"
            disabled={pairingBusy || !pairingCodeInput.trim()}
            className="w-full py-2.5 rounded-xl bg-cyan-600 hover:bg-cyan-500 disabled:opacity-40 text-sm font-medium text-white transition cursor-pointer"
          >
            {pairingBusy ? "Pairing..." : "Pair Device"}
          </button>
        </form>
      </div>
    );
  }

  const hasListParam = query.includes("list=");

  return (
    <div className="min-h-screen bg-black text-zinc-100">
      <div className="max-w-4xl mx-auto px-3 sm:px-5 py-4 sm:py-6 space-y-4">
        {/* Header with ProTube Animated ASCII Logo + Navigation */}
        <header className="flex flex-wrap items-center justify-between gap-3">
          <ProTubeLogo />

          <div className="flex items-center gap-2">
            <nav className="flex items-center gap-1 rounded-xl bg-zinc-950 p-1 border border-white/10 overflow-x-auto">
              {(
                [
                  { id: "download", label: "Download", icon: Sparkles },
                  {
                    id: "queue",
                    label:
                      activeJobs.length > 0
                        ? `Queue (${activeJobs.length})`
                        : "Queue",
                    icon: ListChecks,
                  },
                  { id: "history", label: "History", icon: History },
                  { id: "settings", label: "Settings", icon: SettingsIcon },
                ] as const
              ).map(({ id, label, icon: Icon }) => (
                <button
                  key={id}
                  type="button"
                  onClick={() => setTab(id)}
                  className={`inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-medium transition whitespace-nowrap cursor-pointer ${
                    tab === id
                      ? "bg-gradient-to-r from-cyan-600 to-indigo-600 text-white"
                      : "text-zinc-400 hover:text-zinc-100"
                  }`}
                >
                  <Icon className="w-3.5 h-3.5" />
                  {label}
                </button>
              ))}
            </nav>

            {authStatus?.auth_required && (
              <button
                type="button"
                onClick={handleLogout}
                title="Lock / Logout this paired session"
                className="inline-flex items-center gap-1 px-2.5 py-2 rounded-xl bg-zinc-950 border border-white/10 text-xs text-zinc-400 hover:text-rose-300 hover:border-rose-500/30 transition cursor-pointer"
              >
                <LogOut className="w-3.5 h-3.5" />
              </button>
            )}
          </div>
        </header>

        {/* Security status banner in LAN mode */}
        {health?.lan_mode && (
          <div className="flex items-center justify-between gap-2 rounded-xl border border-white/10 bg-zinc-950/90 px-3.5 py-2 text-[11px] text-zinc-400">
            <span className="inline-flex items-center gap-1.5">
              <ShieldCheck
                className={`w-3.5 h-3.5 ${
                  health.tls_enabled ? "text-emerald-400" : "text-amber-400"
                }`}
              />
              {health.tls_enabled
                ? "Encrypted LAN HTTPS + Session Pairing Active"
                : "Insecure LAN HTTP Mode (explicitly enabled) + Session Pairing Active"}
            </span>
          </div>
        )}

        {/* Animated Colored ASCII Glyph Stage */}
        <div className="relative h-44 sm:h-52 rounded-2xl border border-white/10 bg-black overflow-hidden shadow-[0_0_50px_rgba(56,189,248,0.08)]">
          <AsciiCanvas
            scene={scene}
            isActive={inspecting || activeJobs.length > 0}
            progressPercent={primaryActive?.progress_percent ?? 0}
            speedText={primaryActive?.speed}
          />
          <div className="absolute top-2.5 right-2.5 flex items-center gap-1 rounded-lg bg-black/75 backdrop-blur border border-white/10 p-1">
            {SCENES.map((s) => (
              <button
                key={s.id}
                type="button"
                onClick={() => setScene(s.id)}
                className={`px-2 py-0.5 rounded text-[10px] font-mono transition cursor-pointer ${
                  scene === s.id
                    ? "bg-white/15 text-cyan-300"
                    : "text-zinc-500 hover:text-zinc-200"
                }`}
              >
                {s.label}
              </button>
            ))}
          </div>
        </div>

        {/* System warning if missing yt-dlp / ffmpeg */}
        {health && (!health.ytdlp_ok || !health.ffmpeg_ok) && (
          <div className="flex items-start gap-2.5 rounded-xl border border-amber-500/40 bg-amber-500/10 px-4 py-3 text-xs text-amber-200">
            <AlertTriangle className="w-4 h-4 shrink-0 mt-0.5 text-amber-400" />
            <div>
              {!health.ytdlp_ok && (
                <p>
                  <strong>yt-dlp</strong> was not found in PATH.
                </p>
              )}
              {!health.ffmpeg_ok && (
                <p>
                  <strong>ffmpeg</strong> was not found in PATH.
                </p>
              )}
            </div>
          </div>
        )}

        {/* DOWNLOADER TAB */}
        {tab === "download" && (
          <div className="space-y-4">
            <form
              onSubmit={(e) => handleInspect(e)}
              className="rounded-2xl border border-white/10 bg-black/80 backdrop-blur-md p-4 space-y-3"
            >
              <div className="flex flex-col sm:flex-row gap-2">
                <div className="relative flex-1">
                  <input
                    type="text"
                    value={query}
                    onChange={(e) => setQuery(e.target.value)}
                    placeholder="Paste YouTube, Playlist, YT Music, Instagram, X link — or type a song name..."
                    className="w-full pl-3.5 pr-10 py-2.5 rounded-xl bg-zinc-950 border border-white/10 text-sm text-white placeholder-zinc-500 focus:outline-none focus:border-cyan-500"
                  />
                  <button
                    type="button"
                    onClick={handlePaste}
                    title="Paste from clipboard"
                    className="absolute right-2.5 top-1/2 -translate-y-1/2 text-zinc-400 hover:text-cyan-300 p-1 cursor-pointer"
                  >
                    <ClipboardPaste className="w-4 h-4" />
                  </button>
                </div>

                <button
                  type="submit"
                  disabled={inspecting || !query.trim()}
                  className="inline-flex items-center justify-center gap-2 px-5 py-2.5 rounded-xl bg-gradient-to-r from-cyan-600 to-indigo-600 hover:from-cyan-500 hover:to-indigo-500 disabled:opacity-40 text-sm font-medium text-white transition shrink-0 cursor-pointer"
                >
                  <Search className="w-4 h-4" />
                  {inspecting ? "Inspecting..." : "Analyze"}
                </button>
              </div>

              <div className="flex flex-wrap items-center justify-between gap-3 text-xs">
                <div className="flex items-center gap-3">
                  {hasListParam && (
                    <label className="inline-flex items-center gap-1.5 text-zinc-300 cursor-pointer">
                      <input
                        type="checkbox"
                        checked={forcePlaylist}
                        onChange={(e) => setForcePlaylist(e.target.checked)}
                        className="rounded border-white/20 bg-zinc-950 text-cyan-500"
                      />
                      Inspect full playlist
                    </label>
                  )}
                  <span className="text-zinc-500">
                    Saves to:{" "}
                    <code className="text-zinc-300">
                      {delivery === "send_to_device"
                        ? "This Device (Browser)"
                        : settings
                        ? settings.organize_by_platform
                          ? `${settings.output_dir}/<Platform>`
                          : settings.output_dir
                        : "~/Downloads/ProDownloader/<Platform>"}
                    </code>
                  </span>
                </div>

                <div className="inline-flex items-center rounded-lg bg-zinc-950 p-0.5 border border-white/10">
                  <button
                    type="button"
                    onClick={() => setDelivery("save_to_pc")}
                    className={`inline-flex items-center gap-1.5 px-2.5 py-1 rounded-md transition cursor-pointer ${
                      delivery === "save_to_pc"
                        ? "bg-cyan-600 text-white"
                        : "text-zinc-400 hover:text-zinc-200"
                    }`}
                  >
                    <Laptop className="w-3.5 h-3.5" /> Save to Laptop
                  </button>
                  <button
                    type="button"
                    onClick={() => setDelivery("send_to_device")}
                    className={`inline-flex items-center gap-1.5 px-2.5 py-1 rounded-md transition cursor-pointer ${
                      delivery === "send_to_device"
                        ? "bg-emerald-600 text-white"
                        : "text-zinc-400 hover:text-zinc-200"
                    }`}
                  >
                    <Smartphone className="w-3.5 h-3.5" /> Download to Device
                  </button>
                </div>
              </div>

              {inspectError && (
                <p className="text-xs text-rose-400 bg-rose-500/10 border border-rose-500/20 rounded-xl px-3 py-2">
                  {inspectError}
                </p>
              )}
            </form>

            {/* VIDEO RESULT */}
            {result?.kind === "video" && (
              <div className="rounded-2xl border border-white/10 bg-black/80 backdrop-blur-md p-4 sm:p-5 space-y-4">
                <div className="flex flex-col sm:flex-row gap-4">
                  {result.thumbnail && (
                    <img
                      src={result.thumbnail}
                      alt={result.title}
                      className="w-full sm:w-48 h-28 object-cover rounded-xl border border-white/10 shrink-0"
                    />
                  )}
                  <div className="flex-1 min-w-0 space-y-1.5">
                    <span className="inline-block text-[11px] font-medium px-2.5 py-0.5 rounded-full bg-cyan-500/15 text-cyan-300 border border-cyan-500/30">
                      {sourceLabel(result.source)} · {result.duration_text}
                    </span>
                    <h2 className="text-base sm:text-lg font-semibold text-white">
                      {result.title}
                    </h2>
                    {result.channel && (
                      <p className="text-xs text-zinc-400">{result.channel}</p>
                    )}
                  </div>
                </div>

                <div className="flex items-center gap-2 border-t border-white/10 pt-3">
                  <button
                    type="button"
                    onClick={() => setMediaTab("video")}
                    className={`inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-medium rounded-lg transition cursor-pointer ${
                      mediaTab === "video"
                        ? "bg-cyan-600 text-white"
                        : "bg-zinc-900 text-zinc-300 hover:bg-zinc-800"
                    }`}
                  >
                    <Film className="w-3.5 h-3.5" /> Video (MP4)
                  </button>
                  <button
                    type="button"
                    onClick={() => setMediaTab("audio")}
                    className={`inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-medium rounded-lg transition cursor-pointer ${
                      mediaTab === "audio"
                        ? "bg-cyan-600 text-white"
                        : "bg-zinc-900 text-zinc-300 hover:bg-zinc-800"
                    }`}
                  >
                    <Music className="w-3.5 h-3.5" /> Audio (MP3 / M4A / WAV)
                  </button>
                </div>

                {mediaTab === "video" ? (
                  <div className="grid grid-cols-2 sm:grid-cols-4 gap-2.5">
                    {result.video_formats.map((vf) => (
                      <button
                        key={vf.resolution}
                        type="button"
                        onClick={() =>
                          queueAndSwitch({
                            url: result.url,
                            title: result.title,
                            source: result.source,
                            media_type: "video",
                            format: vf.resolution,
                            delivery,
                          })
                        }
                        className="flex flex-col items-start p-3 rounded-xl border border-white/10 bg-zinc-950 hover:border-cyan-500 hover:bg-zinc-900 transition text-left cursor-pointer"
                      >
                        <div className="flex items-center justify-between w-full">
                          <span className="text-sm font-semibold text-white">
                            {vf.resolution}
                          </span>
                          <span className="text-[10px] uppercase px-1.5 py-0.5 rounded bg-white/10 text-zinc-300">
                            {vf.ext}
                          </span>
                        </div>
                        <span className="text-[11px] text-zinc-400 mt-1">
                          {vf.approx_size_bytes
                            ? `~${formatBytes(vf.approx_size_bytes)}`
                            : "MP4"}
                          {vf.fps && vf.fps > 30 ? ` · ${vf.fps}fps` : ""}
                        </span>
                      </button>
                    ))}
                  </div>
                ) : (
                  <div className="grid grid-cols-2 sm:grid-cols-4 gap-2.5">
                    {result.audio_formats.map((af) => (
                      <button
                        key={`${af.format}-${af.bitrate}`}
                        type="button"
                        onClick={() =>
                          queueAndSwitch({
                            url: result.url,
                            title: result.title,
                            source: result.source,
                            media_type: "audio",
                            format: af.format,
                            quality: af.bitrate,
                            delivery,
                          })
                        }
                        className="flex flex-col items-start p-3 rounded-xl border border-white/10 bg-zinc-950 hover:border-cyan-500 hover:bg-zinc-900 transition text-left cursor-pointer"
                      >
                        <span className="text-sm font-semibold text-white">
                          {af.label}
                        </span>
                        <span className="text-[11px] text-zinc-400 mt-1">
                          {af.approx_size_bytes
                            ? `~${formatBytes(af.approx_size_bytes)}`
                            : af.format.toUpperCase()}
                        </span>
                      </button>
                    ))}
                  </div>
                )}
              </div>
            )}

            {/* PLAYLIST RESULT */}
            {result?.kind === "playlist" && (
              <PlaylistPanel
                title={result.title}
                channel={result.channel}
                thumbnail={result.thumbnail}
                url={result.url}
                items={result.items}
                defaultVideoQualities={result.default_video_qualities}
                audioFormats={result.audio_formats}
                delivery={delivery}
                onEnqueue={({ mediaType, format, quality, indices, items }) =>
                  queueAndSwitch({
                    url: result.url,
                    title: result.title,
                    source: "youtube_playlist",
                    media_type: mediaType,
                    format,
                    quality,
                    playlist_indices: indices,
                    playlist_title: result.title,
                    playlist_items: items,
                    delivery,
                  })
                }
              />
            )}

            {/* SOCIAL RESULT (INSTAGRAM / X) */}
            {result?.kind === "social" && (
              <div className="rounded-2xl border border-white/10 bg-black/80 backdrop-blur-md p-4 sm:p-5 space-y-4">
                <div className="flex flex-col sm:flex-row gap-4">
                  {result.thumbnail && (
                    <img
                      src={result.thumbnail}
                      alt={result.title}
                      className="w-full sm:w-44 h-28 object-cover rounded-xl border border-white/10 shrink-0"
                    />
                  )}
                  <div className="flex-1 min-w-0 space-y-1.5">
                    <span className="inline-block text-[11px] font-medium px-2.5 py-0.5 rounded-full bg-pink-500/15 text-pink-300 border border-pink-500/30">
                      {sourceLabel(result.source)} · {result.items.length}{" "}
                      {result.items.length === 1 ? "item" : "items"}
                    </span>
                    <h2 className="text-base font-semibold text-white">
                      {result.title}
                    </h2>
                    {result.author && (
                      <p className="text-xs text-zinc-400">@{result.author}</p>
                    )}
                  </div>
                </div>

                <div className="flex flex-wrap gap-2">
                  {result.items.map((item) => (
                    <span
                      key={item.index}
                      className="text-xs px-2.5 py-1 rounded-lg bg-zinc-950 border border-white/10 text-zinc-300"
                    >
                      #{item.index} {item.kind.toUpperCase()}
                    </span>
                  ))}
                </div>

                <button
                  type="button"
                  onClick={() =>
                    queueAndSwitch({
                      url: result.url,
                      title: result.title,
                      source: result.source,
                      media_type: "original",
                      format: "original",
                      delivery,
                    })
                  }
                  className="inline-flex items-center gap-2 px-4 py-2 rounded-xl bg-cyan-600 hover:bg-cyan-500 text-sm font-medium text-white transition cursor-pointer"
                >
                  <Download className="w-4 h-4" />
                  Download Original Quality
                </button>
              </div>
            )}

            {/* SEARCH RESULTS */}
            {result?.kind === "search" && (
              <div className="rounded-2xl border border-white/10 bg-black/80 backdrop-blur-md p-4 space-y-3">
                <h2 className="text-sm font-semibold text-zinc-200">
                  Search results for "{result.query}"
                </h2>
                <div className="divide-y divide-white/10 rounded-xl border border-white/10 bg-zinc-950/70">
                  {result.results.map((item) => (
                    <div
                      key={item.id}
                      className="flex flex-col sm:flex-row sm:items-center justify-between gap-3 p-3"
                    >
                      <div className="flex items-center gap-3 min-w-0">
                        {item.thumbnail && (
                          <img
                            src={item.thumbnail}
                            alt=""
                            className="w-16 h-10 object-cover rounded-lg border border-white/10 shrink-0"
                          />
                        )}
                        <div className="min-w-0">
                          <p className="text-sm font-medium text-white truncate">
                            {item.title}
                          </p>
                          <p className="text-xs text-zinc-400 truncate">
                            {item.channel || "YouTube"} · {item.duration_text}
                          </p>
                        </div>
                      </div>

                      <div className="flex items-center gap-1.5 shrink-0">
                        <button
                          type="button"
                          onClick={() =>
                            queueAndSwitch({
                              url: item.url,
                              title: item.title,
                              source: "youtube_music",
                              media_type: "audio",
                              format: "mp3",
                              quality: "320",
                              delivery,
                            })
                          }
                          className="px-2.5 py-1.5 text-xs font-medium rounded-lg bg-cyan-600 hover:bg-cyan-500 text-white transition cursor-pointer"
                        >
                          MP3 320k
                        </button>
                        <button
                          type="button"
                          onClick={() =>
                            queueAndSwitch({
                              url: item.url,
                              title: item.title,
                              source: "youtube_music",
                              media_type: "audio",
                              format: "m4a",
                              quality: "320",
                              delivery,
                            })
                          }
                          className="px-2.5 py-1.5 text-xs rounded-lg bg-zinc-900 hover:bg-zinc-800 text-zinc-200 transition cursor-pointer"
                        >
                          M4A
                        </button>
                        <button
                          type="button"
                          onClick={() => {
                            setQuery(item.url);
                            handleInspect(undefined, item.url);
                          }}
                          className="px-2.5 py-1.5 text-xs rounded-lg bg-zinc-900 hover:bg-zinc-800 text-zinc-300 transition cursor-pointer"
                        >
                          Video
                        </button>
                      </div>
                    </div>
                  ))}
                </div>
              </div>
            )}
          </div>
        )}

        {/* QUEUE TAB */}
        {tab === "queue" && (
          <QueuePanel
            jobs={jobs}
            onCancel={(id) => {
              cancelJob(id).catch(() => {});
            }}
          />
        )}

        {/* HISTORY TAB */}
        {tab === "history" && (
          <div className="rounded-2xl border border-white/10 bg-black/80 backdrop-blur-md p-4 space-y-3">
            <div className="flex items-center justify-between">
              <h2 className="text-sm font-semibold text-white">
                Download History ({history.length})
              </h2>
              {history.length > 0 && (
                <button
                  type="button"
                  onClick={() => clearHistory().then(() => setHistory([]))}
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
                  <div key={h.id} className="py-2.5 flex items-center justify-between gap-3">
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
        )}

        {/* SETTINGS TAB */}
        {tab === "settings" && settings && (
          <SettingsPanel
            settings={settings}
            onSave={async (updated) => {
              const saved = await saveSettings(updated);
              setSettings(saved);
            }}
          />
        )}
      </div>
    </div>
  );
}
